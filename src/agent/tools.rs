//! Agentic tool definitions and execution (`read_file`, `write_file`, `apply_patch`,
//! `list_files`, `run_shell`, `git_status`, `git_diff`, `git_commit`, `query_integration`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::agent::provider::{ToolCall, ToolSpec};
use crate::config::Config;
use crate::git::ops as git_ops;
use crate::integrations::connectors;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionBadgeKind {
    File,
    Shell,
    Patch,
    Git,
    Api,
}

impl ActionBadgeKind {
    pub fn label(self) -> &'static str {
        match self {
            ActionBadgeKind::File => "FILE",
            ActionBadgeKind::Shell => "SHELL",
            ActionBadgeKind::Patch => "PATCH",
            ActionBadgeKind::Git => "GIT",
            ActionBadgeKind::Api => "API",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolExecution {
    #[allow(dead_code)]
    pub badge_kind: ActionBadgeKind,
    pub badge_summary: String,
    pub output: String,
    pub is_error: bool,
    pub file_read: Option<String>,
}

/// All tool schemas exposed to the LLM.
pub fn tool_specs(config: &Config) -> Vec<ToolSpec> {
    let mut specs = vec![
        ToolSpec {
            name: "read_file".into(),
            description: "Read the contents of a file in the workspace (optionally a line range, 1-indexed).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative or absolute path to the file" },
                    "start_line": { "type": "integer", "description": "Optional 1-indexed first line to read" },
                    "end_line": { "type": "integer", "description": "Optional 1-indexed last line to read (inclusive)" }
                },
                "required": ["path"]
            }),
        },
        ToolSpec {
            name: "write_file".into(),
            description: "Create or overwrite a file with the provided contents (creates parent dirs automatically).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to write" },
                    "content": { "type": "string", "description": "Full text contents to write" }
                },
                "required": ["path", "content"]
            }),
        },
        ToolSpec {
            name: "apply_patch".into(),
            description: "Replace an exact text snippet inside an existing file with new text.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Target file path" },
                    "old_text": { "type": "string", "description": "Exact existing text to replace" },
                    "new_text": { "type": "string", "description": "Replacement text" }
                },
                "required": ["path", "old_text", "new_text"]
            }),
        },
        ToolSpec {
            name: "list_files".into(),
            description: "List files and directories in the workspace tree (skips .git, target, node_modules).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Subdirectory to list (defaults to '.')" },
                    "max_depth": { "type": "integer", "description": "Maximum depth (defaults to 3, max 6)" }
                }
            }),
        },
        ToolSpec {
            name: "search_files".into(),
            description: "Search for a text or pattern across files in the workspace (case-insensitive substring match with file:line numbers).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Text or symbol to search for" },
                    "path": { "type": "string", "description": "Optional subdirectory or file to search in (defaults to '.')" }
                },
                "required": ["query"]
            }),
        },
        ToolSpec {
            name: "run_shell".into(),
            description: "Execute a shell command in the workspace directory. Requires user confirmation.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Shell command to run via bash/sh" },
                    "cwd": { "type": "string", "description": "Optional working directory relative to workspace" }
                },
                "required": ["command"]
            }),
        },
        ToolSpec {
            name: "git_status".into(),
            description: "Show current Git branch and modified/staged/untracked files.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        },
        ToolSpec {
            name: "git_diff".into(),
            description: "Show unified Git diff of working tree or staged changes.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "staged": { "type": "boolean", "description": "If true, show only staged changes" }
                }
            }),
        },
        ToolSpec {
            name: "git_commit".into(),
            description: "Commit changes to the Git repository. Requires user confirmation.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "message": { "type": "string", "description": "Commit message" },
                    "stage_all": { "type": "boolean", "description": "Stage all modified/untracked files before committing" }
                },
                "required": ["message"]
            }),
        },
    ];

    if !connectors::connected_summary(config).is_empty() {
        specs.push(ToolSpec {
            name: "query_integration".into(),
            description: "Query a connected external integration (github, linear, or notion).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "integration": { "type": "string", "description": "github | linear | notion" },
                    "action": { "type": "string", "description": "Optional action (for github: repos | issues | pulls | search)" },
                    "query": { "type": "string", "description": "Search query or owner/repo for github issues/pulls" }
                },
                "required": ["integration"]
            }),
        });
    }

    specs
}

/// Describe a tool call for badge preview & confirmation prompts.
pub fn describe_call(call: &ToolCall) -> (ActionBadgeKind, String, String) {
    let arg = |k: &str| call.arguments.get(k).and_then(Value::as_str).unwrap_or("");
    match call.name.as_str() {
        "read_file" => (ActionBadgeKind::File, format!("read {}", arg("path")), arg("path").to_string()),
        "write_file" => (
            ActionBadgeKind::File,
            format!("write {}", arg("path")),
            format!("Write {} bytes to {}", arg("content").len(), arg("path")),
        ),
        "apply_patch" => {
            let (add, rem) = crate::util::diff_stats(arg("old_text"), arg("new_text"));
            (
                ActionBadgeKind::Patch,
                format!("{} +{add} -{rem}", arg("path")),
                format!("Patch {} (+{add} -{rem})", arg("path")),
            )
        }
        "list_files" => {
            let p = arg("path");
            let p = if p.is_empty() { "." } else { p };
            (ActionBadgeKind::File, format!("ls {p}"), p.to_string())
        }
        "search_files" => {
            let q = arg("query");
            (ActionBadgeKind::File, format!("grep \"{}\"", crate::util::truncate(q, 50)), q.to_string())
        }
        "run_shell" => {
            let cmd = arg("command");
            (ActionBadgeKind::Shell, format!("$ {}", crate::util::truncate(cmd, 80)), cmd.to_string())
        }
        "git_status" => (ActionBadgeKind::Git, "status".into(), "git status".into()),
        "git_diff" => (ActionBadgeKind::Git, "diff".into(), "git diff".into()),
        "git_commit" => {
            let m = crate::util::first_line(arg("message"));
            (ActionBadgeKind::Git, format!("commit \"{}\"", crate::util::truncate(m, 60)), arg("message").to_string())
        }
        "query_integration" => {
            let integ = arg("integration");
            let q = arg("query");
            (ActionBadgeKind::Api, format!("{integ} {}", crate::util::truncate(q, 50)), format!("{integ}: {q}"))
        }
        other => (ActionBadgeKind::Api, other.to_string(), call.arguments.to_string()),
    }
}

pub fn needs_confirmation(call: &ToolCall, config: &Config) -> bool {
    match call.name.as_str() {
        "run_shell" | "git_commit" => config.agent.confirm_shell,
        "write_file" | "apply_patch" => config.agent.confirm_writes,
        _ => false,
    }
}

fn resolve_path(workdir: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() { p.to_path_buf() } else { workdir.join(p) }
}

/// Execute a single tool call and return its structured result.
pub async fn execute_tool(
    call: &ToolCall,
    workdir: &Path,
    config: &Config,
    cancel: &CancellationToken,
) -> ToolExecution {
    let (badge_kind, default_summary, _) = describe_call(call);
    match run_inner(call, workdir, config, cancel).await {
        Ok((summary, output, file_read)) => ToolExecution {
            badge_kind,
            badge_summary: summary.unwrap_or(default_summary),
            output,
            is_error: false,
            file_read,
        },
        Err(e) => ToolExecution {
            badge_kind,
            badge_summary: default_summary,
            output: format!("Error: {e}"),
            is_error: true,
            file_read: None,
        },
    }
}

async fn run_inner(
    call: &ToolCall,
    workdir: &Path,
    config: &Config,
    cancel: &CancellationToken,
) -> Result<(Option<String>, String, Option<String>)> {
    let get_str = |k: &str| call.arguments.get(k).and_then(Value::as_str);

    match call.name.as_str() {
        "read_file" => {
            let raw = get_str("path").ok_or_else(|| anyhow!("missing 'path'"))?;
            let path = resolve_path(workdir, raw);
            let content = tokio::fs::read_to_string(&path)
                .await
                .with_context(|| format!("reading {}", path.display()))?;
            let lines: Vec<&str> = content.lines().collect();
            let total = lines.len();
            let start = call.arguments.get("start_line").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
            let end = call
                .arguments
                .get("end_line")
                .and_then(Value::as_u64)
                .map(|e| (e as usize).min(total))
                .unwrap_or(total);
            let mut out = String::new();
            for (i, line) in lines.iter().enumerate().skip(start.saturating_sub(1)).take(end.saturating_sub(start.saturating_sub(1))) {
                out.push_str(&format!("{:>4} | {line}\n", i + 1));
            }
            if out.is_empty() {
                out = format!("(empty file or range out of bounds; total lines: {total})");
            }
            Ok((Some(raw.to_string()), crate::util::truncate_middle(&out, 24_000), Some(raw.to_string())))
        }
        "write_file" => {
            let raw = get_str("path").ok_or_else(|| anyhow!("missing 'path'"))?;
            let content = get_str("content").ok_or_else(|| anyhow!("missing 'content'"))?;
            let path = resolve_path(workdir, raw);
            let prev = tokio::fs::read_to_string(&path).await.unwrap_or_default();
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(&path, content).await?;
            let (add, rem) = crate::util::diff_stats(&prev, content);
            Ok((
                Some(format!("{raw} +{add} -{rem}")),
                format!("Wrote {} bytes to {raw} (+{add} -{rem} lines)", content.len()),
                None,
            ))
        }
        "apply_patch" => {
            let raw = get_str("path").ok_or_else(|| anyhow!("missing 'path'"))?;
            let old_text = get_str("old_text").ok_or_else(|| anyhow!("missing 'old_text'"))?;
            let new_text = get_str("new_text").ok_or_else(|| anyhow!("missing 'new_text'"))?;
            if old_text.is_empty() {
                bail!("'old_text' cannot be empty");
            }
            let path = resolve_path(workdir, raw);
            let current = tokio::fs::read_to_string(&path)
                .await
                .with_context(|| format!("reading {}", path.display()))?;
            let matches = current.matches(old_text).count();
            if matches == 0 {
                bail!("'old_text' not found in {raw}");
            }
            if matches > 1 {
                bail!("'old_text' matched {matches} times in {raw}; provide more surrounding context so it is unique");
            }
            let updated = current.replacen(old_text, new_text, 1);
            tokio::fs::write(&path, &updated).await?;
            let (add, rem) = crate::util::diff_stats(old_text, new_text);
            Ok((
                Some(format!("{raw} +{add} -{rem}")),
                format!("Patched {raw} (+{add} -{rem} lines)"),
                None,
            ))
        }
        "list_files" => {
            let raw = get_str("path").filter(|s| !s.is_empty()).unwrap_or(".");
            let max_depth = call.arguments.get("max_depth").and_then(Value::as_u64).unwrap_or(3).min(6) as usize;
            let root = resolve_path(workdir, raw);
            let mut entries = Vec::new();
            walk_tree(&root, &root, 0, max_depth, &mut entries)?;
            entries.sort();
            let text = if entries.is_empty() { "(empty directory)".into() } else { entries.join("\n") };
            Ok((Some(format!("ls {raw} ({} items)", entries.len())), crate::util::truncate(&text, 18_000), None))
        }
        "search_files" => {
            let query = get_str("query").ok_or_else(|| anyhow!("missing 'query'"))?;
            if query.trim().is_empty() {
                bail!("'query' cannot be empty");
            }
            let raw = get_str("path").filter(|s| !s.is_empty()).unwrap_or(".");
            let root = resolve_path(workdir, raw);
            let mut matches = Vec::new();
            search_tree(&root, &root, &query.to_ascii_lowercase(), &mut matches)?;
            let count = matches.len();
            let text = if matches.is_empty() {
                format!("No matches for '{query}' in {raw}")
            } else {
                matches.join("\n")
            };
            Ok((Some(format!("grep \"{}\" ({count} hits)", crate::util::truncate(query, 40))), crate::util::truncate(&text, 20_000), None))
        }
        "run_shell" => {
            let cmd = get_str("command").ok_or_else(|| anyhow!("missing 'command'"))?;
            let cwd = get_str("cwd").map(|c| resolve_path(workdir, c)).unwrap_or_else(|| workdir.to_path_buf());
            let timeout = Duration::from_secs(config.agent.shell_timeout_secs.max(5));
            let output = run_shell_cmd(cmd, &cwd, timeout, cancel).await?;
            Ok((Some(format!("$ {}", crate::util::truncate(cmd, 80))), output, None))
        }
        "git_status" => Ok((Some("status".into()), git_ops::format_status(workdir)?, None)),
        "git_diff" => {
            let staged = call.arguments.get("staged").and_then(Value::as_bool).unwrap_or(false);
            Ok((Some(if staged { "diff --staged" } else { "diff" }.into()), git_ops::diff(workdir, staged)?, None))
        }
        "git_commit" => {
            let msg = get_str("message").ok_or_else(|| anyhow!("missing 'message'"))?;
            let stage_all = call.arguments.get("stage_all").and_then(Value::as_bool).unwrap_or(true);
            let hash = git_ops::commit(workdir, msg, stage_all, &config.git)?;
            Ok((
                Some(format!("commit {hash}")),
                format!("Created commit {hash}: {}", crate::util::first_line(msg)),
                None,
            ))
        }
        "query_integration" => {
            let integ = get_str("integration").ok_or_else(|| anyhow!("missing 'integration'"))?;
            let action = get_str("action").unwrap_or("search");
            let query = get_str("query").unwrap_or("");
            let res = connectors::query_integration(config, integ, action, query).await?;
            Ok((Some(format!("{integ}/{action}")), res, None))
        }
        other => bail!("unknown tool '{other}'"),
    }
}

fn walk_tree(base: &Path, dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<String>) -> Result<()> {
    if depth > max_depth || out.len() >= 400 {
        return Ok(());
    }
    let read = std::fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))?;
    for entry in read.flatten() {
        if out.len() >= 400 {
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), ".git" | "target" | "node_modules" | ".venv" | "__pycache__") {
            continue;
        }
        let path = entry.path();
        let rel = path.strip_prefix(base).unwrap_or(&path).to_string_lossy().to_string();
        if path.is_dir() {
            out.push(format!("{rel}/"));
            if depth < max_depth {
                let _ = walk_tree(base, &path, depth + 1, max_depth, out);
            }
        } else {
            out.push(rel);
        }
    }
    Ok(())
}

fn search_tree(base: &Path, target: &Path, q_lower: &str, out: &mut Vec<String>) -> Result<()> {
    if out.len() >= 120 {
        return Ok(());
    }
    if target.is_file() {
        search_file(base, target, q_lower, out);
        return Ok(());
    }
    let read = std::fs::read_dir(target).with_context(|| format!("searching {}", target.display()))?;
    for entry in read.flatten() {
        if out.len() >= 120 {
            break;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), ".git" | "target" | "node_modules" | ".venv" | "__pycache__" | "dist" | "build") {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let _ = search_tree(base, &path, q_lower, out);
        } else if path.is_file() {
            search_file(base, &path, q_lower, out);
        }
    }
    Ok(())
}

fn search_file(base: &Path, file: &Path, q_lower: &str, out: &mut Vec<String>) {
    let Ok(meta) = std::fs::metadata(file) else { return };
    if meta.len() > 512 * 1024 {
        return;
    }
    let Ok(text) = std::fs::read_to_string(file) else { return };
    let rel = file.strip_prefix(base).unwrap_or(file).to_string_lossy();
    for (idx, line) in text.lines().enumerate() {
        if out.len() >= 120 {
            break;
        }
        if line.to_ascii_lowercase().contains(q_lower) {
            out.push(format!("{rel}:{}: {}", idx + 1, crate::util::truncate(line.trim(), 160)));
        }
    }
}

async fn run_shell_cmd(cmd: &str, cwd: &Path, timeout: Duration, cancel: &CancellationToken) -> Result<String> {
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new("cmd");
        c.args(["/C", cmd]);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = Command::new("bash");
        c.args(["-lc", cmd]);
        c
    };
    c.current_dir(cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let child = c.spawn().with_context(|| format!("spawning shell command: {cmd}"))?;
    let res = tokio::select! {
        _ = cancel.cancelled() => bail!("command interrupted by user"),
        r = tokio::time::timeout(timeout, child.wait_with_output()) => r,
    };

    let output = res.map_err(|_| anyhow!("command timed out after {}s", timeout.as_secs()))??;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut text = format!("exit_code: {code}\n");
    if !stdout.is_empty() {
        text.push_str(&stdout);
        if !stdout.ends_with('\n') {
            text.push('\n');
        }
    }
    if !stderr.is_empty() {
        text.push_str("[stderr]\n");
        text.push_str(&stderr);
    }
    Ok(crate::util::truncate_middle(&text, 20_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_write_patch_roundtrip() {
        let dir = std::env::temp_dir().join(format!("primatha_tools_{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = Config::default();
        let cancel = CancellationToken::new();

        let w = ToolCall {
            id: "1".into(),
            name: "write_file".into(),
            arguments: json!({"path": "a.txt", "content": "one\ntwo\nthree\n"}),
            signature: None,
        };
        let res = execute_tool(&w, &dir, &cfg, &cancel).await;
        assert!(!res.is_error);

        let p = ToolCall {
            id: "2".into(),
            name: "apply_patch".into(),
            arguments: json!({"path": "a.txt", "old_text": "two", "new_text": "TWO"}),
            signature: None,
        };
        let res = execute_tool(&p, &dir, &cfg, &cancel).await;
        assert!(!res.is_error);
        assert!(res.badge_summary.contains("+1 -1"));

        let r = ToolCall {
            id: "3".into(),
            name: "read_file".into(),
            arguments: json!({"path": "a.txt"}),
            signature: None,
        };
        let res = execute_tool(&r, &dir, &cfg, &cancel).await;
        assert!(res.output.contains("TWO"));
        assert_eq!(res.file_read.as_deref(), Some("a.txt"));

        let s = ToolCall {
            id: "4".into(),
            name: "search_files".into(),
            arguments: json!({"query": "two"}),
            signature: None,
        };
        let res = execute_tool(&s, &dir, &cfg, &cancel).await;
        assert!(!res.is_error);
        assert!(res.output.contains("a.txt:2: TWO"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
