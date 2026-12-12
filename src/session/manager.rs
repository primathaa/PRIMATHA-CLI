//! Session lifecycle: create, resume, switch, JSON snapshot, and context auto-summarization.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::agent::provider::{CompletionRequest, LlmProvider, Message, Role, complete_text};
use crate::config::{Paths, ThinkingLevel};
use crate::session::store::{SessionMeta, Store};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub meta: SessionMeta,
    #[serde(default)]
    pub files_read: Vec<String>,
    pub messages: Vec<Message>,
}

/// Active session held in memory and synced to SQLite + `~/.primatha/sessions/<uuid>.json`.
pub struct SessionManager {
    pub store: Arc<Store>,
    paths: Paths,
    pub meta: SessionMeta,
    pub messages: Vec<Message>,
    pub files_read: Vec<String>,
    /// Summary of the previous session (carried over when starting a fresh session).
    pub previous_summary: Option<String>,
}

impl SessionManager {
    /// Open or create a session based on `--session <ID|TITLE|new>` or resume latest.
    pub fn open(store: Arc<Store>, paths: Paths, selector: Option<&str>, provider: &str, model: &str) -> Result<Self> {
        let prev_summary = store
            .latest_session()?
            .and_then(|s| s.summary.filter(|t| !t.trim().is_empty()));

        let meta = match selector {
            Some(sel) if sel.eq_ignore_ascii_case("new") => store.create_session(provider, model)?,
            Some(sel) => match store.find_session(sel)? {
                Some(m) => m,
                None => {
                    let m = store.create_session(provider, model)?;
                    store.set_title(&m.id, sel)?;
                    store.get_session(&m.id)?.unwrap_or(m)
                }
            },
            None => match store.latest_session()? {
                Some(m) => m,
                None => store.create_session(provider, model)?,
            },
        };

        let messages = store.load_messages(&meta.id)?;
        let files_read = Self::load_snapshot_files(&paths, &meta.id);
        let mgr = Self {
            store,
            paths,
            meta,
            messages,
            files_read,
            previous_summary: prev_summary,
        };
        mgr.write_snapshot();
        Ok(mgr)
    }

    pub fn new_session(&mut self, provider: &str, model: &str) -> Result<SessionMeta> {
        // Carry over current session summary (or a short fallback) for the new session.
        self.previous_summary = self.meta.summary.clone().or_else(|| self.quick_recap());
        let meta = self.store.create_session(provider, model)?;
        self.meta = meta.clone();
        self.messages.clear();
        self.files_read.clear();
        self.write_snapshot();
        Ok(meta)
    }

    pub fn switch_to(&mut self, id: &str) -> Result<SessionMeta> {
        let meta = self.store.get_session(id)?.context("session not found")?;
        let messages = self.store.load_messages(&meta.id)?;
        self.files_read = Self::load_snapshot_files(&self.paths, &meta.id);
        self.meta = meta.clone();
        self.messages = messages;
        self.previous_summary = None;
        Ok(meta)
    }

    pub fn delete_session(&mut self, id: &str, provider: &str, model: &str) -> Result<()> {
        let snap = self.snapshot_path(id);
        let _ = std::fs::remove_file(snap);
        self.store.delete_session(id)?;
        if self.meta.id == id {
            if let Some(other) = self.store.latest_session()? {
                self.switch_to(&other.id)?;
            } else {
                self.new_session(provider, model)?;
            }
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<SessionMeta>> {
        self.store.list_sessions()
    }

    pub fn rename_session(&mut self, id: &str, new_title: &str) -> Result<String> {
        let title = crate::util::truncate(new_title.trim(), 60);
        if title.is_empty() {
            anyhow::bail!("nama sesi tidak boleh kosong");
        }
        self.store.set_title(id, &title)?;
        if self.meta.id == id {
            self.meta.title = title.clone();
            self.meta.updated_at = crate::util::now_rfc3339();
            self.write_snapshot();
        }
        Ok(title)
    }

    pub fn push_message(&mut self, msg: Message) -> Result<()> {
        // Auto-title session from the first non-summary user prompt.
        if msg.role == Role::User && !msg.summary && self.meta.title == "New session" {
            let title = crate::util::truncate(crate::util::first_line(msg.content.trim()), 56);
            if !title.is_empty() {
                let _ = self.store.set_title(&self.meta.id, &title);
                self.meta.title = title;
            }
        }
        self.store.append_message(&self.meta.id, &msg)?;
        self.messages.push(msg);
        self.meta.message_count = self.messages.len() as u64;
        self.meta.updated_at = crate::util::now_rfc3339();
        self.write_snapshot();
        Ok(())
    }

    pub fn clear_context(&mut self) -> Result<()> {
        self.messages.clear();
        self.files_read.clear();
        self.store.replace_messages(&self.meta.id, &[])?;
        self.meta.message_count = 0;
        self.meta.last_context = 0;
        self.write_snapshot();
        Ok(())
    }

    pub fn note_file_read(&mut self, path: &str) {
        if !self.files_read.iter().any(|p| p == path) {
            self.files_read.push(path.to_string());
            if self.files_read.len() > 100 {
                self.files_read.remove(0);
            }
            self.write_snapshot();
        }
    }

    pub fn record_usage(&mut self, provider: &str, model: &str, input: u64, output: u64) -> Result<()> {
        self.store.record_usage(&self.meta.id, provider, model, input, output)?;
        self.store.set_model(&self.meta.id, provider, model)?;
        self.meta.provider = provider.to_string();
        self.meta.model = model.to_string();
        self.meta.input_tokens += input;
        self.meta.output_tokens += output;
        if input + output > 0 {
            self.meta.last_context = input + output;
        }
        self.write_snapshot();
        Ok(())
    }

    /// Estimated current context size in tokens (uses last reported API usage when available).
    pub fn estimated_context_tokens(&self) -> u64 {
        let raw: u64 = self
            .messages
            .iter()
            .map(|m| crate::util::estimate_tokens(&m.content) + 12)
            .sum();
        self.meta.last_context.max(raw)
    }

    /// Compact conversation history when it exceeds `context_limit` (default 200k tokens).
    /// Returns `Ok(Some(summary))` if compaction ran.
    pub async fn maybe_summarize(&mut self, provider: &dyn LlmProvider, model: &str, limit: u64) -> Result<Option<String>> {
        if self.estimated_context_tokens() <= limit || self.messages.len() < 6 {
            return Ok(None);
        }
        // Keep the last 4 messages verbatim and summarize the rest.
        let keep = 4.min(self.messages.len());
        let split = self.messages.len() - keep;
        let older = &self.messages[..split];

        let mut transcript = String::new();
        for m in older {
            let role = match m.role {
                Role::User => "USER",
                Role::Assistant => "ASSISTANT",
                Role::Tool => "TOOL",
            };
            transcript.push_str(&format!("[{role}]\n{}\n\n", crate::util::truncate(&m.content, 1500)));
        }
        let transcript = crate::util::truncate_middle(&transcript, 40_000);

        let req = CompletionRequest {
            model: model.to_string(),
            system: "You summarize coding sessions concisely so work can continue seamlessly. \
                     Include: goal, decisions made, files modified/read, commands run, and open next steps."
                .to_string(),
            messages: vec![Message::user(format!("Summarize this conversation:\n\n{transcript}"))],
            tools: vec![],
            thinking: ThinkingLevel::Low,
            max_tokens: 1500,
            reasoning: false,
        };

        let summary = match complete_text(provider, req).await {
            Ok(s) => s.trim().to_string(),
            Err(_) => {
                // Offline/fallback compaction so context still shrinks safely.
                format!(
                    "Condensed {} earlier messages (files touched: {}).",
                    older.len(),
                    self.files_read.join(", ")
                )
            }
        };

        let mut summary_msg = Message::user(format!("[Session context summary]\n{summary}"));
        summary_msg.summary = true;

        let mut compacted = Vec::with_capacity(keep + 1);
        compacted.push(summary_msg);
        compacted.extend_from_slice(&self.messages[split..]);

        self.store.set_summary(&self.meta.id, Some(&summary))?;
        self.store.replace_messages(&self.meta.id, &compacted)?;
        self.meta.summary = Some(summary.clone());
        self.meta.last_context = 0;
        self.messages = compacted;
        self.meta.message_count = self.messages.len() as u64;
        self.write_snapshot();
        Ok(Some(summary))
    }

    fn quick_recap(&self) -> Option<String> {
        if self.messages.is_empty() {
            return None;
        }
        let last_user = self
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User && !m.summary)
            .map(|m| crate::util::truncate(&m.content, 200));
        let last_asst = self
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant && !m.content.is_empty())
            .map(|m| crate::util::truncate(&m.content, 250));
        Some(format!(
            "Previous session '{}': last request: {}; last response: {}",
            self.meta.title,
            last_user.unwrap_or_default(),
            last_asst.unwrap_or_default()
        ))
    }

    fn snapshot_path(&self, id: &str) -> PathBuf {
        self.paths.sessions_dir().join(format!("{id}.json"))
    }

    fn load_snapshot_files(paths: &Paths, id: &str) -> Vec<String> {
        let path = paths.sessions_dir().join(format!("{id}.json"));
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<SessionSnapshot>(&s).ok())
            .map(|snap| snap.files_read)
            .unwrap_or_default()
    }

    fn write_snapshot(&self) {
        let snap = SessionSnapshot {
            meta: self.meta.clone(),
            files_read: self.files_read.clone(),
            messages: self.messages.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&snap) {
            let path = self.snapshot_path(&self.meta.id);
            let _ = std::fs::write(path, json);
        }
    }
}
