//! Git operations via `git2` (libgit2 — no external `git` binary required).

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use git2::{DiffFormat, DiffOptions, IndexAddOption, Repository, Signature, Status, StatusOptions};

use crate::agent::provider::{CompletionRequest, LlmProvider, Message, complete_text};
use crate::config::{GitConfig, ThinkingLevel};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct GitStatusEntry {
    pub path: String,
    pub code: String,
    pub staged: bool,
    pub unstaged: bool,
}

#[derive(Debug, Clone)]
pub struct GitStatusSummary {
    pub branch: String,
    pub entries: Vec<GitStatusEntry>,
}

#[derive(Debug, Clone)]
pub struct GitLogEntry {
    pub short_id: String,
    pub author: String,
    pub time: String,
    pub summary: String,
}

fn open_repo(workdir: &Path) -> Result<Repository> {
    Repository::discover(workdir).with_context(|| format!("not inside a Git repository ({})", workdir.display()))
}

pub fn current_branch(workdir: &Path) -> Option<String> {
    let repo = Repository::discover(workdir).ok()?;
    let head = repo.head().ok()?;
    head.shorthand().ok().map(|s| s.to_string())
}

pub fn status(workdir: &Path) -> Result<GitStatusSummary> {
    let repo = open_repo(workdir)?;
    let branch = repo
        .head()
        .ok()
        .and_then(|h| h.shorthand().ok().map(|s| s.to_string()))
        .unwrap_or_else(|| "HEAD (unborn)".to_string());

    let mut opts = StatusOptions::new();
    opts.include_untracked(true).recurse_untracked_dirs(true);
    let statuses = repo.statuses(Some(&mut opts))?;

    let mut entries = Vec::new();
    for entry in statuses.iter() {
        let s = entry.status();
        let Ok(path) = entry.path() else { continue };
        let idx = match () {
            _ if s.contains(Status::INDEX_NEW) => 'A',
            _ if s.contains(Status::INDEX_MODIFIED) => 'M',
            _ if s.contains(Status::INDEX_DELETED) => 'D',
            _ if s.contains(Status::INDEX_RENAMED) => 'R',
            _ if s.contains(Status::INDEX_TYPECHANGE) => 'T',
            _ => ' ',
        };
        let wt = match () {
            _ if s.contains(Status::WT_NEW) => '?',
            _ if s.contains(Status::WT_MODIFIED) => 'M',
            _ if s.contains(Status::WT_DELETED) => 'D',
            _ if s.contains(Status::WT_RENAMED) => 'R',
            _ if s.contains(Status::WT_TYPECHANGE) => 'T',
            _ => ' ',
        };
        if idx == ' ' && wt == ' ' {
            continue;
        }
        entries.push(GitStatusEntry {
            path: path.to_string(),
            code: format!("{idx}{wt}"),
            staged: idx != ' ',
            unstaged: wt != ' ',
        });
    }
    Ok(GitStatusSummary { branch, entries })
}

pub fn format_status(workdir: &Path) -> Result<String> {
    let st = status(workdir)?;
    let mut out = format!("On branch {}\n", st.branch);
    if st.entries.is_empty() {
        out.push_str("Working tree clean.\n");
    } else {
        for e in &st.entries {
            out.push_str(&format!("  {} {}\n", e.code, e.path));
        }
    }
    Ok(out)
}

/// Produce a unified diff. If `staged_only` is true, diffs HEAD vs index; otherwise index vs workdir
/// (plus staged changes if workdir is clean).
pub fn diff(workdir: &Path, staged_only: bool) -> Result<String> {
    let repo = open_repo(workdir)?;
    let mut opts = DiffOptions::new();
    opts.include_untracked(true).show_untracked_content(true);

    let head_tree = repo.head().ok().and_then(|h| h.peel_to_tree().ok());
    let index = repo.index()?;

    let mut out = String::new();
    let collect = |d: git2::Diff<'_>, buf: &mut String| -> Result<()> {
        d.print(DiffFormat::Patch, |_delta, _hunk, line| {
            let origin = line.origin();
            if matches!(origin, '+' | '-' | ' ') {
                buf.push(origin);
            }
            buf.push_str(&String::from_utf8_lossy(line.content()));
            true
        })?;
        Ok(())
    };

    if staged_only {
        let d = repo.diff_tree_to_index(head_tree.as_ref(), Some(&index), Some(&mut opts))?;
        collect(d, &mut out)?;
    } else {
        let d_staged = repo.diff_tree_to_index(head_tree.as_ref(), Some(&index), Some(&mut opts))?;
        let d_wt = repo.diff_index_to_workdir(Some(&index), Some(&mut opts))?;
        let mut s_buf = String::new();
        let mut w_buf = String::new();
        collect(d_staged, &mut s_buf)?;
        collect(d_wt, &mut w_buf)?;
        if !s_buf.is_empty() {
            out.push_str("# Staged changes\n");
            out.push_str(&s_buf);
        }
        if !w_buf.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str("# Unstaged changes\n");
            out.push_str(&w_buf);
        }
    }

    if out.trim().is_empty() {
        return Ok("(no changes)".into());
    }
    Ok(crate::util::truncate_middle(&out, 30_000))
}

/// Stage all changes (`stage_all = true`) or commit currently staged files, and return the short commit hash.
pub fn commit(workdir: &Path, message: &str, stage_all: bool, git_cfg: &GitConfig) -> Result<String> {
    let msg = message.trim();
    if msg.is_empty() {
        bail!("commit message cannot be empty");
    }
    let repo = open_repo(workdir)?;
    let mut index = repo.index()?;
    if stage_all {
        index.add_all(["*"].iter(), IndexAddOption::DEFAULT, None)?;
        index.update_all(["*"].iter(), None)?;
        index.write()?;
    }

    // Ensure there is actually something to commit.
    let tree_id = index.write_tree()?;
    let tree = repo.find_tree(tree_id)?;
    let parent_commit = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
    if let Some(ref parent) = parent_commit
        && parent.tree_id() == tree_id
    {
        bail!("nothing to commit (index matches HEAD)");
    }

    let sig = resolve_signature(&repo, git_cfg)?;
    let parents: Vec<&git2::Commit> = parent_commit.iter().collect();
    let oid = repo.commit(Some("HEAD"), &sig, &sig, msg, &tree, &parents)?;
    Ok(oid.to_string()[..7].to_string())
}

fn resolve_signature<'a>(repo: &'a Repository, cfg: &GitConfig) -> Result<Signature<'a>> {
    if let (Some(name), Some(email)) = (&cfg.author_name, &cfg.author_email)
        && !name.is_empty()
        && !email.is_empty()
    {
        return Ok(Signature::now(name, email)?);
    }
    if let Ok(sig) = repo.signature() {
        return Ok(sig);
    }
    Ok(Signature::now("Primatha User", "primatha@localhost")?)
}

pub fn log(workdir: &Path, limit: usize) -> Result<Vec<GitLogEntry>> {
    let repo = open_repo(workdir)?;
    let mut revwalk = repo.revwalk()?;
    if revwalk.push_head().is_err() {
        return Ok(vec![]); // empty repo with no commits yet
    }
    revwalk.set_sorting(git2::Sort::TIME)?;

    let mut out = Vec::new();
    for oid in revwalk.take(limit) {
        let oid = oid?;
        let commit = repo.find_commit(oid)?;
        let secs = commit.time().seconds();
        let time = chrono::DateTime::from_timestamp(secs, 0)
            .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        out.push(GitLogEntry {
            short_id: oid.to_string()[..7].to_string(),
            author: commit.author().name().unwrap_or("unknown").to_string(),
            time,
            summary: commit.summary().ok().flatten().unwrap_or("").to_string(),
        });
    }
    Ok(out)
}

pub fn format_log(workdir: &Path, limit: usize) -> Result<String> {
    let entries = log(workdir, limit)?;
    if entries.is_empty() {
        return Ok("(no commits yet)".into());
    }
    let mut out = String::new();
    for e in entries {
        out.push_str(&format!("{}  {}  {} — {}\n", e.short_id, e.time, e.author, e.summary));
    }
    Ok(out)
}

/// Ask the active LLM to generate a concise Conventional Commit message for the current changes.
pub async fn generate_commit_message(workdir: &Path, provider: &dyn LlmProvider, model: &str) -> Result<String> {
    let patch = diff(workdir, false)?;
    if patch == "(no changes)" {
        return Err(anyhow!("working tree is clean — nothing to commit"));
    }
    let req = CompletionRequest {
        model: model.to_string(),
        system: "Write a concise, clear Git commit message (Conventional Commits style: type(scope): subject, \
                 <= 72 chars on line 1, optional short bullet body). Return ONLY the raw commit message with no fences."
            .into(),
        messages: vec![Message::user(format!("Generate a commit message for this diff:\n\n{patch}"))],
        tools: vec![],
        thinking: ThinkingLevel::Low,
        max_tokens: 256,
        reasoning: false,
    };
    let msg = complete_text(provider, req).await?;
    Ok(msg.trim().trim_matches('`').trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_commit_and_log_work() {
        let dir = std::env::temp_dir().join(format!("primatha_git_{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _repo = Repository::init(&dir).unwrap();
        std::fs::write(dir.join("hello.txt"), "hello world\n").unwrap();

        let st = status(&dir).unwrap();
        assert_eq!(st.entries.len(), 1);
        assert_eq!(st.entries[0].path, "hello.txt");

        let cfg = GitConfig { author_name: Some("Test".into()), author_email: Some("test@example.com".into()) };
        let hash = commit(&dir, "feat: add hello", true, &cfg).unwrap();
        assert_eq!(hash.len(), 7);

        let entries = log(&dir, 5).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].summary, "feat: add hello");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
