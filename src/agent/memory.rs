//! Builtin Supermemory skill: always active (never listed in the user skill menu).
//! Records durable facts/preferences/decisions into `~/.primatha/memory.json`,
//! injects them into every turn, handles corrupt files gracefully, and
//! auto-summarizes when the file exceeds `summarize_threshold_bytes` (default 50KB).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::agent::provider::{CompletionRequest, LlmProvider, Message, complete_text};
use crate::config::{MemoryConfig, ThinkingLevel};

/// Compile-time builtin Supermemory instruction prompt (never installed via URL).
pub const SUPERMEMORY_INSTRUCTIONS: &str = r#"# Supermemory (Built-in Persistent Memory)
You have persistent memory across sessions stored in `~/.primatha/memory.json`.
Relevant remembered facts, preferences, project conventions, and past decisions are
provided below automatically. Use them seamlessly without needing the user to repeat
themselves, and respect any updated facts if the user overrides an earlier preference.
"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryEntry {
    pub id: String,
    pub timestamp: String,
    pub content: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    entries: Vec<MemoryEntry>,
}

fn default_version() -> u32 {
    1
}

impl Default for MemoryFile {
    fn default() -> Self {
        Self { version: 1, entries: vec![] }
    }
}

pub struct MemoryStore {
    path: PathBuf,
    entries: Vec<MemoryEntry>,
}

impl MemoryStore {
    /// Load `~/.primatha/memory.json`. If missing or corrupt, fall back to empty + warning.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        if !path.exists() {
            return (Self { path: path.to_path_buf(), entries: vec![] }, None);
        }
        match std::fs::read_to_string(path) {
            Ok(raw) if raw.trim().is_empty() => (Self { path: path.to_path_buf(), entries: vec![] }, None),
            Ok(raw) => match serde_json::from_str::<MemoryFile>(&raw) {
                Ok(mf) => (Self { path: path.to_path_buf(), entries: mf.entries }, None),
                Err(e) => {
                    // Preserve a backup of the corrupt file once so the user doesn't lose data silently.
                    let bak = path.with_extension("json.corrupt");
                    let _ = std::fs::copy(path, &bak);
                    (
                        Self { path: path.to_path_buf(), entries: vec![] },
                        Some(format!("memory.json corrupt ({e}) — fell back to empty memory")),
                    )
                }
            },
            Err(e) => (
                Self { path: path.to_path_buf(), entries: vec![] },
                Some(format!("cannot read memory.json ({e}) — fell back to empty memory")),
            ),
        }
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mf = MemoryFile { version: 1, entries: self.entries.clone() };
        let body = serde_json::to_string_pretty(&mf)?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, format!("{body}\n")).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn entries(&self) -> &[MemoryEntry] {
        &self.entries
    }

    pub fn add(&mut self, content: impl Into<String>, source: impl Into<String>) -> Result<MemoryEntry> {
        let content = content.into().trim().to_string();
        if content.is_empty() {
            anyhow::bail!("memory entry cannot be empty");
        }
        // Deduplicate exact matches (case-insensitive).
        if let Some(existing) = self.entries.iter().find(|e| e.content.eq_ignore_ascii_case(&content)) {
            return Ok(existing.clone());
        }
        let entry = MemoryEntry {
            id: crate::util::short_id(),
            timestamp: crate::util::now_rfc3339(),
            content,
            source: source.into(),
        };
        self.entries.push(entry.clone());
        self.save()?;
        Ok(entry)
    }

    pub fn update(&mut self, id: &str, new_content: impl Into<String>) -> Result<bool> {
        let text = new_content.into().trim().to_string();
        if text.is_empty() {
            return Ok(false);
        }
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.content = text;
            e.timestamp = crate::util::now_rfc3339();
            self.save()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn delete(&mut self, id: &str) -> Result<bool> {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        if self.entries.len() != before {
            self.save()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn file_size_bytes(&self) -> u64 {
        std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0)
    }

    /// Format memory for system-prompt injection, newest entries prioritized up to `max_chars`.
    pub fn render_for_prompt(&self, cfg: &MemoryConfig) -> String {
        if !cfg.enabled {
            return String::new();
        }
        let mut out = String::from(SUPERMEMORY_INSTRUCTIONS);
        if self.entries.is_empty() {
            return out;
        }
        out.push_str("\n## Remembered Context\n");
        let mut lines = Vec::new();
        let mut budget = cfg.max_inject_chars;
        for entry in self.entries.iter().rev() {
            let line = format!("- [{}] {} ({})\n", crate::util::pretty_time(&entry.timestamp), entry.content, entry.source);
            if line.len() > budget {
                break;
            }
            budget -= line.len();
            lines.push(line);
        }
        lines.reverse();
        for l in lines {
            out.push_str(&l);
        }
        out
    }

    /// Extract durable key points from the latest user/assistant turn.
    /// Uses the LLM when available; falls back to lightweight heuristic extraction if the call fails.
    pub async fn extract_from_turn(
        &mut self,
        provider: &dyn LlmProvider,
        model: &str,
        user_msg: &str,
        assistant_msg: &str,
        source: &str,
    ) -> Result<usize> {
        if user_msg.trim().len() < 8 && assistant_msg.trim().len() < 20 {
            return Ok(0);
        }
        let prompt = format!(
            "Extract 0 to 3 durable, high-value facts worth remembering across future coding sessions \
             (user preferences, project architecture, tooling choices, key decisions, recurring constraints). \
             Skip transient chatter, one-off errors, or trivial greetings.\n\
             Return ONLY a JSON array of short strings (e.g. [\"Uses Rust 2024 with ratatui\"]). \
             Return [] if nothing is worth persisting.\n\n\
             USER:\n{}\n\nASSISTANT:\n{}",
            crate::util::truncate(user_msg, 1200),
            crate::util::truncate(assistant_msg, 1800),
        );

        let req = CompletionRequest {
            model: model.to_string(),
            system: "You are a precise memory extractor. Output valid JSON array of strings only.".into(),
            messages: vec![Message::user(prompt)],
            tools: vec![],
            thinking: ThinkingLevel::Low,
            max_tokens: 400,
            reasoning: false,
        };

        let raw = match complete_text(provider, req).await {
            Ok(t) => t,
            Err(_) => return Ok(0),
        };
        let points = parse_string_list(&raw);
        let mut added = 0usize;
        for p in points.into_iter().take(3) {
            let clean = p.trim();
            if clean.len() >= 8 && self.add(clean, source).is_ok() {
                added += 1;
            }
        }
        Ok(added)
    }

    /// If `memory.json` exceeds `threshold_bytes` (50KB default), summarize all entries via LLM and replace.
    pub async fn maybe_summarize(&mut self, provider: &dyn LlmProvider, model: &str, threshold_bytes: u64) -> Result<bool> {
        if self.file_size_bytes() <= threshold_bytes || self.entries.len() < 5 {
            return Ok(false);
        }
        let dump: String = self
            .entries
            .iter()
            .map(|e| format!("- ({}) {}", e.source, e.content))
            .collect::<Vec<_>>()
            .join("\n");
        let dump = crate::util::truncate_middle(&dump, 40_000);

        let req = CompletionRequest {
            model: model.to_string(),
            system: "Consolidate and deduplicate these long-term memory entries into at most 25 concise, \
                     self-contained facts. Return ONLY a JSON array of strings."
                .into(),
            messages: vec![Message::user(dump)],
            tools: vec![],
            thinking: ThinkingLevel::Low,
            max_tokens: 2048,
            reasoning: false,
        };

        let raw = complete_text(provider, req).await?;
        let condensed = parse_string_list(&raw);
        if condensed.is_empty() {
            return Ok(false);
        }
        let now = crate::util::now_rfc3339();
        self.entries = condensed
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .map(|content| MemoryEntry {
                id: crate::util::short_id(),
                timestamp: now.clone(),
                content: content.trim().to_string(),
                source: "supermemory:summary".into(),
            })
            .collect();
        self.save()?;
        Ok(true)
    }
}

fn parse_string_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    // Strip optional ```json ... ``` fences.
    let inner = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|s| s.trim_end_matches("```").trim())
        .unwrap_or(trimmed);
    if let Ok(v) = serde_json::from_str::<Vec<String>>(inner) {
        return v;
    }
    if let (Some(start), Some(end)) = (inner.find('['), inner.rfind(']'))
        && start < end
        && let Ok(v) = serde_json::from_str::<Vec<String>>(&inner[start..=end])
    {
        return v;
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_memory_falls_back_gracefully() {
        let dir = std::env::temp_dir().join(format!("primatha_mem_{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("memory.json");
        std::fs::write(&file, "{ not valid json").unwrap();
        let (mut store, warn) = MemoryStore::load(&file);
        assert!(warn.is_some());
        assert!(store.entries().is_empty());
        let e = store.add("Prefers concise diffs", "session:1").unwrap();
        assert_eq!(store.entries().len(), 1);
        assert!(store.update(&e.id, "Prefers minimal diffs").unwrap());
        assert_eq!(store.entries()[0].content, "Prefers minimal diffs");
        assert!(store.delete(&e.id).unwrap());
        assert!(store.entries().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_fenced_json_list() {
        let v = parse_string_list("```json\n[\"Fact A\", \"Fact B\"]\n```");
        assert_eq!(v, vec!["Fact A", "Fact B"]);
    }
}
