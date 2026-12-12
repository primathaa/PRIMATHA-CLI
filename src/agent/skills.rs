//! User-installed skills (`~/.primatha/skills/<slug>.md` + SQLite registry).
//! Supports pasting a GitHub repository URL or raw Markdown URL, parses Markdown
//! with `pulldown-cmark`, and resolves `@slug` mentions for system-prompt injection.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};

use crate::agent::provider::http_client;
use crate::config::Paths;
use crate::session::store::{SkillRecord, Store};

/// Reserved slug for the always-on builtin memory skill (never shown in skill menu).
pub const BUILTIN_SUPERMEMORY_SLUG: &str = "supermemory";

#[derive(Debug, Clone)]
pub struct LoadedSkill {
    pub record: SkillRecord,
    pub content: String,
    pub path: PathBuf,
}

pub struct SkillManager {
    store: Arc<Store>,
    paths: Paths,
}

impl SkillManager {
    pub fn new(store: Arc<Store>, paths: Paths) -> Self {
        let mgr = Self { store, paths };
        let _ = mgr.sync_from_disk();
        mgr
    }

    /// Ensure any `.md` files OR folder-based `<slug>/SKILL.md` skills in `~/.primatha/skills/`
    /// (and optional project-local `./skills/`) are registered in SQLite.
    pub fn sync_from_disk(&self) -> Result<()> {
        let mut dirs = vec![self.paths.skills_dir()];
        if let Ok(cwd) = std::env::current_dir() {
            let local = cwd.join("skills");
            if local.is_dir() && local != self.paths.skills_dir() {
                dirs.push(local);
            }
        }

        let existing: std::collections::HashSet<String> =
            self.store.list_skills()?.into_iter().map(|s| s.slug).collect();

        for dir in dirs {
            if !dir.exists() {
                continue;
            }
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();

                let (raw_slug, md_path) = if path.is_dir() {
                    let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let cand = ["SKILL.md", "skill.md", "README.md"]
                        .iter()
                        .map(|f| path.join(f))
                        .find(|p| p.is_file());
                    let Some(md_path) = cand else { continue };
                    (dir_name.to_string(), md_path)
                } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
                    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    (stem.to_string(), path)
                } else {
                    continue;
                };

                let slug = crate::util::slugify(&raw_slug);
                if slug.is_empty() || slug == BUILTIN_SUPERMEMORY_SLUG || existing.contains(&slug) {
                    continue;
                }
                if let Ok(content) = std::fs::read_to_string(&md_path) {
                    let (name, desc) = summarize_markdown(&content, &slug);
                    let _ = self.store.upsert_skill(&SkillRecord {
                        slug,
                        name,
                        description: desc,
                        source_url: format!("file://{}", md_path.display()),
                        added_at: crate::util::now_rfc3339(),
                    });
                }
            }
        }
        Ok(())
    }

    /// List all user skills (builtin `supermemory` is always hidden).
    pub fn list(&self) -> Result<Vec<SkillRecord>> {
        Ok(self
            .store
            .list_skills()?
            .into_iter()
            .filter(|s| s.slug != BUILTIN_SUPERMEMORY_SLUG)
            .collect())
    }

    pub fn skill_path(&self, slug: &str) -> PathBuf {
        self.paths.skills_dir().join(format!("{slug}.md"))
    }

    /// Resolve a skill's markdown file path across `~/.primatha/skills/` and project-local `./skills/`
    /// (supports both `<slug>.md` and `<slug>/SKILL.md`).
    pub fn find_skill_file(&self, slug: &str) -> Option<PathBuf> {
        let mut bases = vec![self.paths.skills_dir()];
        if let Ok(cwd) = std::env::current_dir() {
            let local = cwd.join("skills");
            if local.is_dir() && local != self.paths.skills_dir() {
                bases.push(local);
            }
        }
        for base in bases {
            let flat = base.join(format!("{slug}.md"));
            if flat.is_file() {
                return Some(flat);
            }
            let dir = base.join(slug);
            if dir.is_dir() {
                for cand in ["SKILL.md", "skill.md", "README.md"] {
                    let p = dir.join(cand);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    pub fn load(&self, slug: &str) -> Result<Option<LoadedSkill>> {
        let slug = crate::util::slugify(slug);
        if slug == BUILTIN_SUPERMEMORY_SLUG {
            return Ok(None);
        }
        let Some(path) = self.find_skill_file(&slug) else {
            return Ok(None);
        };
        let content = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let record = self
            .store
            .list_skills()?
            .into_iter()
            .find(|r| r.slug == slug)
            .unwrap_or_else(|| {
                let (name, description) = summarize_markdown(&content, &slug);
                SkillRecord {
                    slug: slug.clone(),
                    name,
                    description,
                    source_url: format!("file://{}", path.display()),
                    added_at: crate::util::now_rfc3339(),
                }
            });
        Ok(Some(LoadedSkill { record, content, path }))
    }

    pub fn save_manual(&self, slug: &str, content: &str) -> Result<SkillRecord> {
        let slug = crate::util::slugify(slug);
        if slug.is_empty() {
            bail!("skill name cannot be empty");
        }
        if slug == BUILTIN_SUPERMEMORY_SLUG {
            bail!("'supermemory' is built-in and always active");
        }
        let path = self.find_skill_file(&slug).unwrap_or_else(|| self.skill_path(&slug));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
        let (name, description) = summarize_markdown(content, &slug);
        let existing_url = self
            .store
            .list_skills()?
            .into_iter()
            .find(|r| r.slug == slug)
            .map(|r| r.source_url)
            .unwrap_or_else(|| format!("file://{}", path.display()));
        let rec = SkillRecord { slug, name, description, source_url: existing_url, added_at: crate::util::now_rfc3339() };
        self.store.upsert_skill(&rec)?;
        Ok(rec)
    }

    pub fn delete(&self, slug: &str) -> Result<()> {
        let slug = crate::util::slugify(slug);
        if slug == BUILTIN_SUPERMEMORY_SLUG {
            bail!("cannot delete built-in supermemory");
        }
        let flat = self.skill_path(&slug);
        if flat.exists() {
            let _ = std::fs::remove_file(flat);
        }
        let folder = self.paths.skills_dir().join(&slug);
        if folder.is_dir() {
            let _ = std::fs::remove_dir_all(folder);
        }
        self.store.delete_skill(&slug)?;
        Ok(())
    }

    /// Fetch and install a skill from a GitHub repo URL or direct Markdown URL.
    /// Validates reachability and content before saving.
    pub async fn install_from_url(&self, raw_url: &str) -> Result<SkillRecord> {
        let url = raw_url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            bail!("URL must start with https:// or http://");
        }

        let client = http_client();
        let (slug, combined_md) = if let Some(gh) = parse_github_url(url) {
            fetch_github_skill(&client, &gh).await?
        } else {
            fetch_direct_markdown(&client, url).await?
        };

        let slug = crate::util::slugify(&slug);
        if slug.is_empty() {
            bail!("could not derive a valid skill name from URL");
        }
        if slug == BUILTIN_SUPERMEMORY_SLUG {
            bail!("'supermemory' is built-in and always active (no need to add it as a skill)");
        }

        let (name, description) = summarize_markdown(&combined_md, &slug);
        let doc = format!(
            "<!-- source: {url} -->\n<!-- installed: {} -->\n\n{combined_md}\n",
            crate::util::now_rfc3339()
        );
        std::fs::create_dir_all(self.paths.skills_dir())?;
        std::fs::write(self.skill_path(&slug), &doc)?;

        let rec = SkillRecord {
            slug,
            name,
            description,
            source_url: url.to_string(),
            added_at: crate::util::now_rfc3339(),
        };
        self.store.upsert_skill(&rec)?;
        Ok(rec)
    }

    /// Resolve `@slug` tokens in a user message. Returns `(loaded_skills, missing_slugs)`.
    pub fn resolve_mentions(&self, text: &str) -> (Vec<LoadedSkill>, Vec<String>) {
        let mut loaded = Vec::new();
        let mut missing = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for slug in extract_mentions(text) {
            if !seen.insert(slug.clone()) {
                continue;
            }
            if slug == BUILTIN_SUPERMEMORY_SLUG {
                continue;
            }
            match self.load(&slug) {
                Ok(Some(skill)) => loaded.push(skill),
                _ => missing.push(slug),
            }
        }
        (loaded, missing)
    }

    /// Format resolved skills for injection into the system prompt.
    pub fn render_for_prompt(skills: &[LoadedSkill]) -> String {
        if skills.is_empty() {
            return String::new();
        }
        let mut out = String::from("\n# Active Skills\nFollow the instructions of the invoked skills below.\n");
        for s in skills {
            let base_dir = s
                .path
                .parent()
                .map(|p| format!(" (base dir: {} — read companion references/assets/scripts from here if needed)", p.display()))
                .unwrap_or_default();
            out.push_str(&format!(
                "\n## Skill: @{} ({}){base_dir}\n{}\n",
                s.record.slug,
                s.record.name,
                crate::util::truncate(&s.content, 48_000)
            ));
        }
        out
    }
}

#[derive(Debug, PartialEq)]
struct GitHubTarget {
    owner: String,
    repo: String,
    branch: Option<String>,
    subpath: Option<String>,
}

fn parse_github_url(url: &str) -> Option<GitHubTarget> {
    let stripped = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))
        .or_else(|| url.strip_prefix("https://www.github.com/"))?;
    let stripped = stripped.split(['?', '#']).next().unwrap_or(stripped).trim_end_matches('/');
    let parts: Vec<&str> = stripped.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let owner = parts[0].to_string();
    let repo = parts[1].trim_end_matches(".git").to_string();
    let (branch, subpath) = if parts.len() >= 4 && (parts[2] == "tree" || parts[2] == "blob") {
        let b = Some(parts[3].to_string());
        let sub = if parts.len() > 4 { Some(parts[4..].join("/")) } else { None };
        (b, sub)
    } else {
        (None, None)
    };
    Some(GitHubTarget { owner, repo, branch, subpath })
}

async fn fetch_github_skill(client: &reqwest::Client, gh: &GitHubTarget) -> Result<(String, String)> {
    // Validate repo exists via GitHub API (also discovers default branch), fall back to main/master if rate-limited.
    let mut branches: Vec<String> = Vec::new();
    if let Some(b) = &gh.branch {
        branches.push(b.clone());
    } else {
        let api_url = format!("https://api.github.com/repos/{}/{}", gh.owner, gh.repo);
        if let Ok(resp) = client
            .get(&api_url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
        {
            if resp.status().as_u16() == 404 {
                bail!("GitHub repository '{}/{}' not found (404)", gh.owner, gh.repo);
            }
            if resp.status().is_success()
                && let Ok(v) = resp.json::<serde_json::Value>().await
                && let Some(def) = v.get("default_branch").and_then(|x| x.as_str())
            {
                branches.push(def.to_string());
            }
        }
        for fallback in ["main", "master"] {
            if !branches.iter().any(|b| b == fallback) {
                branches.push(fallback.to_string());
            }
        }
    }

    // If URL pointed directly to a blob .md file, fetch it directly.
    if let Some(sub) = &gh.subpath
        && sub.to_ascii_lowercase().ends_with(".md")
    {
        for br in &branches {
            let raw = format!("https://raw.githubusercontent.com/{}/{}/{}/{}", gh.owner, gh.repo, br, sub);
            if let Some(text) = fetch_text_if_ok(client, &raw).await? {
                let stem = sub.rsplit('/').next().unwrap_or(&gh.repo).trim_end_matches(".md");
                let slug = if stem.eq_ignore_ascii_case("skill") || stem.eq_ignore_ascii_case("readme") {
                    gh.repo.clone()
                } else {
                    stem.to_string()
                };
                return Ok((slug, text));
            }
        }
        bail!("could not fetch '{}' from {}/{} (404)", sub, gh.owner, gh.repo);
    }

    let prefix = gh
        .subpath
        .as_deref()
        .map(|s| format!("{}/", s.trim_matches('/')))
        .unwrap_or_default();

    let mut skill_md = None;
    let mut readme_md = None;

    for br in &branches {
        for cand in ["SKILL.md", "skill.md"] {
            if skill_md.is_none() {
                let raw = format!("https://raw.githubusercontent.com/{}/{}/{}/{}{}", gh.owner, gh.repo, br, prefix, cand);
                skill_md = fetch_text_if_ok(client, &raw).await?;
            }
        }
        for cand in ["README.md", "readme.md", "Readme.md"] {
            if readme_md.is_none() {
                let raw = format!("https://raw.githubusercontent.com/{}/{}/{}/{}{}", gh.owner, gh.repo, br, prefix, cand);
                readme_md = fetch_text_if_ok(client, &raw).await?;
            }
        }
        if skill_md.is_some() || readme_md.is_some() {
            break;
        }
    }

    let combined = match (skill_md, readme_md) {
        (Some(s), Some(r)) => format!("{s}\n\n---\n\n# Repository README\n\n{r}"),
        (Some(s), None) => s,
        (None, Some(r)) => r,
        (None, None) => bail!(
            "no SKILL.md or README.md found in GitHub repo '{}/{}' (404 or not a public repo)",
            gh.owner,
            gh.repo
        ),
    };

    let slug = gh
        .subpath
        .as_deref()
        .and_then(|s| s.rsplit('/').next())
        .filter(|s| !s.is_empty())
        .unwrap_or(&gh.repo)
        .to_string();

    Ok((slug, combined))
}

async fn fetch_direct_markdown(client: &reqwest::Client, url: &str) -> Result<(String, String)> {
    let resp = client.get(url).send().await.map_err(|e| anyhow!("request failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("URL returned HTTP {} (expected a GitHub repo or readable Markdown document)", status.as_u16());
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let body = resp.text().await?;
    if body.trim().is_empty() {
        bail!("URL returned empty content");
    }
    // Reject obvious HTML error pages unless they explicitly look like markdown.
    if content_type.contains("text/html") && (body.contains("<!DOCTYPE html") || body.contains("<html")) {
        bail!("URL returned an HTML page instead of a GitHub repo or Markdown file");
    }
    let tail = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("skill")
        .trim_end_matches(".md")
        .trim_end_matches(".txt")
        .to_string();
    Ok((tail, body))
}

async fn fetch_text_if_ok(client: &reqwest::Client, url: &str) -> Result<Option<String>> {
    let resp = client.get(url).send().await.map_err(|e| anyhow!("network error: {e}"))?;
    if resp.status().is_success() {
        let t = resp.text().await?;
        if !t.trim().is_empty() {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

/// Extract title and description from YAML frontmatter (if present) or the first H1 & paragraph via `pulldown-cmark`.
pub fn summarize_markdown(md: &str, fallback_name: &str) -> (String, String) {
    let (fm_name, fm_desc) = parse_frontmatter_meta(md);
    // Strip YAML frontmatter if present.
    let body = strip_frontmatter(md);
    let parser = Parser::new(body);
    let mut in_h1 = false;
    let mut in_para = false;
    let mut title = String::new();
    let mut desc = String::new();

    for ev in parser {
        match ev {
            Event::Start(Tag::Heading { level: HeadingLevel::H1, .. }) if title.is_empty() => in_h1 = true,
            Event::End(TagEnd::Heading(HeadingLevel::H1)) => in_h1 = false,
            Event::Start(Tag::Paragraph) if desc.is_empty() => in_para = true,
            Event::End(TagEnd::Paragraph) => in_para = false,
            Event::Text(t) | Event::Code(t) => {
                if in_h1 {
                    title.push_str(&t);
                } else if in_para {
                    desc.push_str(&t);
                }
            }
            Event::SoftBreak | Event::HardBreak if in_para => desc.push(' '),
            _ => {}
        }
        if !title.is_empty() && !desc.is_empty() {
            break;
        }
    }

    let final_title = if !title.trim().is_empty() {
        title.trim()
    } else if let Some(n) = fm_name.as_deref().filter(|s| !s.is_empty()) {
        n
    } else {
        fallback_name
    };
    let final_desc = if let Some(d) = fm_desc.as_deref().filter(|s| !s.is_empty()) {
        d
    } else {
        desc.trim()
    };

    (crate::util::truncate(final_title, 60), crate::util::truncate(final_desc, 140))
}

fn parse_frontmatter_meta(md: &str) -> (Option<String>, Option<String>) {
    let Some(rest) = md.strip_prefix("---\n").or_else(|| md.strip_prefix("---\r\n")) else {
        return (None, None);
    };
    let Some(end) = rest.find("\n---") else {
        return (None, None);
    };
    let fm = &rest[..end];
    let mut name = None;
    let mut desc = None;
    for line in fm.lines() {
        if let Some(v) = line.strip_prefix("name:") {
            let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
            if !v.is_empty() {
                name = Some(v);
            }
        } else if let Some(v) = line.strip_prefix("description:") {
            let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
            if !v.is_empty() && v != "|" && v != ">" {
                desc = Some(v);
            }
        }
    }
    (name, desc)
}

fn strip_frontmatter(md: &str) -> &str {
    if let Some(rest) = md.strip_prefix("---\n").or_else(|| md.strip_prefix("---\r\n"))
        && let Some(end) = rest.find("\n---")
    {
        return &rest[end + 4..];
    }
    md
}

/// Extract `@slug` skill mentions (ignoring email addresses like `user@example.com`).
pub fn extract_mentions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' {
            let preceded_by_word = i > 0 && (chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_');
            if !preceded_by_word {
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '-' || chars[end] == '_') {
                    end += 1;
                }
                if end > start {
                    let slug: String = chars[start..end].iter().collect();
                    out.push(crate::util::slugify(&slug));
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_urls() {
        let t = parse_github_url("https://github.com/supermemoryai/supermemory").unwrap();
        assert_eq!(t.owner, "supermemoryai");
        assert_eq!(t.repo, "supermemory");
        assert_eq!(t.branch, None);

        let t2 = parse_github_url("https://github.com/org/repo/tree/main/skills/rust").unwrap();
        assert_eq!(t2.branch.as_deref(), Some("main"));
        assert_eq!(t2.subpath.as_deref(), Some("skills/rust"));
    }

    #[test]
    fn extracts_mentions_ignoring_emails() {
        let m = extract_mentions("Use @rust-expert and @sql_helper, mail foo@bar.com please");
        assert_eq!(m, vec!["rust-expert", "sql-helper"]);
    }

    #[test]
    fn summarizes_md_with_frontmatter() {
        let md = "---\nname: demo\ndescription: Fast Rust tuning\n---\n# Rust Performance\n\nOptimize allocations and hot loops.\n";
        let (title, desc) = summarize_markdown(md, "fallback");
        assert_eq!(title, "Rust Performance");
        assert_eq!(desc, "Fast Rust tuning");
    }

    #[test]
    fn syncs_and_loads_folder_based_skill() {
        let root = std::env::temp_dir().join(format!("primatha_fskill_{}", crate::util::short_id()));
        let paths = Paths { root: root.clone() };
        paths.ensure().unwrap();
        let skill_dir = paths.skills_dir().join("my-motion");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: my-motion\ndescription: Cinematic motion graphics\n---\n# My Motion\n\nBody text.\n",
        )
        .unwrap();

        let store = Arc::new(Store::open_in_memory().unwrap());
        let mgr = SkillManager::new(store, paths);
        let list = mgr.list().unwrap();
        let rec = list.iter().find(|s| s.slug == "my-motion").expect("my-motion synced");
        assert_eq!(rec.description, "Cinematic motion graphics");

        let loaded = mgr.load("my-motion").unwrap().expect("skill loaded");
        assert!(loaded.content.contains("Body text."));
        let rendered = SkillManager::render_for_prompt(&[loaded]);
        assert!(rendered.contains("base dir:"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
