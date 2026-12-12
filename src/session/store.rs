//! SQLite persistence: sessions, messages, token usage, skill registry.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::agent::provider::Message;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionMeta {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    pub provider: String,
    pub model: String,
    pub summary: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Size of the context (input tokens) on the latest request.
    pub last_context: u64,
    pub message_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkillRecord {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub source_url: String,
    pub added_at: String,
}

pub struct Store {
    conn: Mutex<Connection>,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sessions (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL DEFAULT 'New session',
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    provider      TEXT NOT NULL DEFAULT '',
    model         TEXT NOT NULL DEFAULT '',
    summary       TEXT,
    input_tokens  INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    last_context  INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS messages (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id  TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    role        TEXT NOT NULL,
    data        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id, id);
CREATE TABLE IF NOT EXISTS token_usage (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id    TEXT NOT NULL,
    provider      TEXT NOT NULL,
    model         TEXT NOT NULL,
    input_tokens  INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    created_at    TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS skills (
    slug        TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    source_url  TEXT NOT NULL DEFAULT '',
    added_at    TEXT NOT NULL
);
"#;

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Store> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=3000;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Store { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn create_session(&self, provider: &str, model: &str) -> Result<SessionMeta> {
        let id = uuid::Uuid::new_v4().to_string();
        let now = crate::util::now_rfc3339();
        self.conn().execute(
            "INSERT INTO sessions (id, title, created_at, updated_at, provider, model) VALUES (?1, 'New session', ?2, ?2, ?3, ?4)",
            params![id, now, provider, model],
        )?;
        self.get_session(&id)?.context("session vanished after insert")
    }

    fn row_to_meta(row: &rusqlite::Row) -> rusqlite::Result<SessionMeta> {
        Ok(SessionMeta {
            id: row.get(0)?,
            title: row.get(1)?,
            created_at: row.get(2)?,
            updated_at: row.get(3)?,
            provider: row.get(4)?,
            model: row.get(5)?,
            summary: row.get(6)?,
            input_tokens: row.get::<_, i64>(7)? as u64,
            output_tokens: row.get::<_, i64>(8)? as u64,
            last_context: row.get::<_, i64>(9)? as u64,
            message_count: row.get::<_, i64>(10)? as u64,
        })
    }

    const META_SELECT: &'static str = "SELECT s.id, s.title, s.created_at, s.updated_at, s.provider, s.model, s.summary, \
         s.input_tokens, s.output_tokens, s.last_context, \
         (SELECT COUNT(*) FROM messages m WHERE m.session_id = s.id) FROM sessions s";

    pub fn get_session(&self, id: &str) -> Result<Option<SessionMeta>> {
        let sql = format!("{} WHERE s.id = ?1", Self::META_SELECT);
        Ok(self.conn().query_row(&sql, params![id], Self::row_to_meta).optional()?)
    }

    pub fn list_sessions(&self) -> Result<Vec<SessionMeta>> {
        let sql = format!("{} ORDER BY s.updated_at DESC, s.rowid DESC", Self::META_SELECT);
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], Self::row_to_meta)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Find by exact id, unique id prefix, or exact title (most recent wins).
    pub fn find_session(&self, query: &str) -> Result<Option<SessionMeta>> {
        let all = self.list_sessions()?;
        if let Some(s) = all.iter().find(|s| s.id == query) {
            return Ok(Some(s.clone()));
        }
        let prefixed: Vec<_> = all.iter().filter(|s| s.id.starts_with(query)).collect();
        if prefixed.len() == 1 {
            return Ok(Some(prefixed[0].clone()));
        }
        Ok(all.into_iter().find(|s| s.title.eq_ignore_ascii_case(query)))
    }

    pub fn latest_session(&self) -> Result<Option<SessionMeta>> {
        Ok(self.list_sessions()?.into_iter().next())
    }

    pub fn load_messages(&self, session_id: &str) -> Result<Vec<Message>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT data FROM messages WHERE session_id = ?1 ORDER BY id")?;
        let rows = stmt.query_map(params![session_id], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            if let Ok(m) = serde_json::from_str::<Message>(&r?) {
                out.push(m);
            }
        }
        Ok(out)
    }

    pub fn append_message(&self, session_id: &str, msg: &Message) -> Result<()> {
        let now = crate::util::now_rfc3339();
        let data = serde_json::to_string(msg)?;
        let role = serde_json::to_value(msg.role)?.as_str().unwrap_or("user").to_string();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO messages (session_id, role, data, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![session_id, role, data, now],
        )?;
        conn.execute("UPDATE sessions SET updated_at = ?2 WHERE id = ?1", params![session_id, now])?;
        Ok(())
    }

    /// Replace the whole message list (used by clear-context and summarization).
    pub fn replace_messages(&self, session_id: &str, msgs: &[Message]) -> Result<()> {
        let now = crate::util::now_rfc3339();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM messages WHERE session_id = ?1", params![session_id])?;
        for m in msgs {
            let role = serde_json::to_value(m.role)?.as_str().unwrap_or("user").to_string();
            tx.execute(
                "INSERT INTO messages (session_id, role, data, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![session_id, role, serde_json::to_string(m)?, now],
            )?;
        }
        tx.execute("UPDATE sessions SET updated_at = ?2, last_context = 0 WHERE id = ?1", params![session_id, now])?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_title(&self, session_id: &str, title: &str) -> Result<()> {
        self.conn().execute("UPDATE sessions SET title = ?2 WHERE id = ?1", params![session_id, title])?;
        Ok(())
    }

    pub fn set_summary(&self, session_id: &str, summary: Option<&str>) -> Result<()> {
        self.conn().execute("UPDATE sessions SET summary = ?2 WHERE id = ?1", params![session_id, summary])?;
        Ok(())
    }

    pub fn set_model(&self, session_id: &str, provider: &str, model: &str) -> Result<()> {
        self.conn()
            .execute("UPDATE sessions SET provider = ?2, model = ?3 WHERE id = ?1", params![session_id, provider, model])?;
        Ok(())
    }

    pub fn record_usage(&self, session_id: &str, provider: &str, model: &str, input: u64, output: u64) -> Result<()> {
        let now = crate::util::now_rfc3339();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO token_usage (session_id, provider, model, input_tokens, output_tokens, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![session_id, provider, model, input as i64, output as i64, now],
        )?;
        conn.execute(
            "UPDATE sessions SET input_tokens = input_tokens + ?2, output_tokens = output_tokens + ?3, last_context = ?4 WHERE id = ?1",
            params![session_id, input as i64, output as i64, (input + output) as i64],
        )?;
        Ok(())
    }

    pub fn delete_session(&self, session_id: &str) -> Result<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM messages WHERE session_id = ?1", params![session_id])?;
        conn.execute("DELETE FROM token_usage WHERE session_id = ?1", params![session_id])?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", params![session_id])?;
        Ok(())
    }

    // ---- skill registry ----

    pub fn upsert_skill(&self, rec: &SkillRecord) -> Result<()> {
        self.conn().execute(
            "INSERT INTO skills (slug, name, description, source_url, added_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(slug) DO UPDATE SET name = excluded.name, description = excluded.description,
             source_url = excluded.source_url, added_at = excluded.added_at",
            params![rec.slug, rec.name, rec.description, rec.source_url, rec.added_at],
        )?;
        Ok(())
    }

    pub fn list_skills(&self) -> Result<Vec<SkillRecord>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT slug, name, description, source_url, added_at FROM skills ORDER BY slug")?;
        let rows = stmt.query_map([], |r| {
            Ok(SkillRecord { slug: r.get(0)?, name: r.get(1)?, description: r.get(2)?, source_url: r.get(3)?, added_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_skill(&self, slug: &str) -> Result<()> {
        self.conn().execute("DELETE FROM skills WHERE slug = ?1", params![slug])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_lifecycle() {
        let st = Store::open_in_memory().unwrap();
        let s = st.create_session("anthropic", "claude").unwrap();
        st.append_message(&s.id, &Message::user("hello")).unwrap();
        st.append_message(&s.id, &Message::assistant("hi")).unwrap();
        st.record_usage(&s.id, "anthropic", "claude", 100, 20).unwrap();
        st.set_title(&s.id, "Greeting").unwrap();
        let meta = st.get_session(&s.id).unwrap().unwrap();
        assert_eq!(meta.message_count, 2);
        assert_eq!(meta.input_tokens, 100);
        assert_eq!(meta.last_context, 120);
        assert_eq!(st.find_session(&s.id[..6]).unwrap().unwrap().id, s.id);
        assert_eq!(st.find_session("greeting").unwrap().unwrap().id, s.id);
        st.replace_messages(&s.id, &[Message::user("x")]).unwrap();
        assert_eq!(st.load_messages(&s.id).unwrap().len(), 1);
        st.delete_session(&s.id).unwrap();
        assert!(st.latest_session().unwrap().is_none());
    }

    #[test]
    fn skill_registry() {
        let st = Store::open_in_memory().unwrap();
        let rec = SkillRecord {
            slug: "a".into(),
            name: "A".into(),
            description: "d".into(),
            source_url: "u".into(),
            added_at: "t".into(),
        };
        st.upsert_skill(&rec).unwrap();
        st.upsert_skill(&rec).unwrap();
        assert_eq!(st.list_skills().unwrap().len(), 1);
        st.delete_skill("a").unwrap();
        assert!(st.list_skills().unwrap().is_empty());
    }
}
