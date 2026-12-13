//! GitHub version check and `/update` self-updater for `prmth` (`primathaa/PRIMATHA-CLI`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use crate::config::Paths;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_REPO: &str = "primathaa/PRIMATHA-CLI";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub tag_name: String,
    pub html_url: String,
    pub headline: Option<String>,
}

pub fn repo_slug() -> String {
    std::env::var("PRMTH_REPO")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_REPO.to_string())
}

/// Parse `"v0.1.5"` or `"0.1.5"` into `(0, 1, 5)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(cand), Some(cur)) => cand > cur,
        _ => false,
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("prmth/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

/// Check GitHub Releases & Tags for a version newer than `CURRENT_VERSION`.
pub async fn check_for_update() -> Result<Option<UpdateInfo>> {
    let repo = repo_slug();
    let http = client();
    let mut best: Option<((u64, u64, u64), UpdateInfo)> = None;

    // 1. Check latest published GitHub Release
    let rel_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    if let Ok(resp) = http
        .get(&rel_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        && resp.status().is_success()
        && let Ok(v) = resp.json::<Value>().await
        && let Some(tag) = v.get("tag_name").and_then(Value::as_str)
        && let Some(ver) = parse_semver(tag)
    {
        let headline = v
            .get("body")
            .and_then(Value::as_str)
            .and_then(|b| b.lines().map(str::trim).find(|l| !l.is_empty()))
            .map(|l| crate::util::truncate(l.trim_start_matches('#').trim(), 80));
        let html_url = v
            .get("html_url")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("https://github.com/{repo}/releases/tag/{tag}"));
        best = Some((
            ver,
            UpdateInfo {
                latest_version: format!("{}.{}.{}", ver.0, ver.1, ver.2),
                tag_name: tag.to_string(),
                html_url,
                headline,
            },
        ));
    }

    // 2. Also check recent tags (catches newly pushed tags even before Release notes are published)
    let tags_url = format!("https://api.github.com/repos/{repo}/tags?per_page=10");
    if let Ok(resp) = http
        .get(&tags_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        && resp.status().is_success()
        && let Ok(Value::Array(tags)) = resp.json::<Value>().await
    {
        for item in tags {
            if let Some(tag) = item.get("name").and_then(Value::as_str)
                && let Some(ver) = parse_semver(tag)
                && best.as_ref().is_none_or(|(b_ver, _)| ver > *b_ver)
            {
                best = Some((
                    ver,
                    UpdateInfo {
                        latest_version: format!("{}.{}.{}", ver.0, ver.1, ver.2),
                        tag_name: tag.to_string(),
                        html_url: format!("https://github.com/{repo}/releases/tag/{tag}"),
                        headline: None,
                    },
                ));
            }
        }
    }

    if let Some((_, info)) = best
        && is_newer(&info.latest_version, CURRENT_VERSION)
    {
        return Ok(Some(info));
    }
    Ok(None)
}

fn platform_asset() -> Option<(&'static str, bool)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some(("prmth-linux-x64.tar.gz", false)),
        ("macos", "aarch64") => Some(("prmth-darwin-arm64.tar.gz", false)),
        ("macos", "x86_64") => Some(("prmth-darwin-x64.tar.gz", false)),
        ("windows", "x86_64") => Some(("prmth-win32-x64.zip", true)),
        _ => None,
    }
}

/// Download & install the latest version from GitHub Releases (with automatic `cargo install --git` fallback).
pub async fn perform_update(paths: &Paths) -> Result<String> {
    let Some(info) = check_for_update().await? else {
        return Ok(format!("prmth sudah versi terbaru (v{CURRENT_VERSION})."));
    };

    let repo = repo_slug();
    let tmp_dir = std::env::temp_dir().join(format!("prmth_upd_{}", crate::util::short_id()));
    std::fs::create_dir_all(&tmp_dir)?;

    let result = install_release_or_source(&repo, &info, &tmp_dir, paths).await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
    result
}

async fn install_release_or_source(
    repo: &str,
    info: &UpdateInfo,
    tmp_dir: &Path,
    paths: &Paths,
) -> Result<String> {
    // 1. Try prebuilt GitHub Release archive first
    if let Some((asset, is_zip)) = platform_asset() {
        let url = format!("https://github.com/{repo}/releases/download/{}/{asset}", info.tag_name);
        let dl_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(180))
            .user_agent(concat!("prmth/", env!("CARGO_PKG_VERSION")))
            .build()?;
        if let Ok(resp) = dl_client.get(&url).send().await
            && resp.status().is_success()
            && let Ok(bytes) = resp.bytes().await
        {
            let archive_path = tmp_dir.join(asset);
            std::fs::write(&archive_path, &bytes)?;
            extract_archive(&archive_path, tmp_dir, is_zip).await?;

            let bin_src = find_extracted_binary(tmp_dir)
                .ok_or_else(|| anyhow!("binary tidak ditemukan di dalam arsip {asset}"))?;
            replace_current_binary(&bin_src)?;

            let skills_src = tmp_dir.join("skills");
            if skills_src.is_dir() {
                let _ = copy_dir_all(&skills_src, &paths.skills_dir());
            }

            return Ok(format!(
                "Berhasil update ke v{}! Keluar lalu jalankan `prmth` lagi untuk memakai versi baru.",
                info.latest_version
            ));
        }
    }

    // 2. Fallback: build & install directly from GitHub tag via Cargo if available
    let git_url = format!("https://github.com/{repo}.git");
    let status = tokio::process::Command::new("cargo")
        .args(["install", "--git", &git_url, "--tag", &info.tag_name, "--force"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .status()
        .await
        .context("arsip rilis belum tersedia untuk platform ini dan `cargo` tidak ditemukan")?;

    if !status.success() {
        bail!(
            "gagal menginstall v{} — cek rilis di {}",
            info.latest_version,
            info.html_url
        );
    }

    #[cfg(unix)]
    if let Some(home) = dirs::home_dir() {
        let cargo_primatha = home.join(".cargo/bin/primatha");
        let cargo_prmth = home.join(".cargo/bin/prmth");
        if cargo_primatha.exists() {
            let _ = std::fs::remove_file(&cargo_prmth);
            let _ = std::os::unix::fs::symlink(&cargo_primatha, &cargo_prmth);
        }
    }

    Ok(format!(
        "Berhasil update ke v{} (via Cargo)! Keluar lalu jalankan `prmth` lagi untuk memakai versi baru.",
        info.latest_version
    ))
}

async fn extract_archive(archive: &Path, dst: &Path, is_zip: bool) -> Result<()> {
    let status = if is_zip {
        tokio::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                    archive.display(),
                    dst.display()
                ),
            ])
            .status()
            .await?
    } else {
        tokio::process::Command::new("tar")
            .args(["-xzf", &archive.to_string_lossy(), "-C", &dst.to_string_lossy()])
            .status()
            .await?
    };
    if !status.success() {
        bail!("gagal mengekstrak arsip update");
    }
    Ok(())
}

fn find_extracted_binary(dir: &Path) -> Option<PathBuf> {
    let candidates = if cfg!(windows) {
        ["prmth.exe", "primatha.exe"]
    } else {
        ["prmth", "primatha"]
    };
    candidates.iter().map(|c| dir.join(c)).find(|p| p.is_file())
}

fn replace_current_binary(new_bin: &Path) -> Result<()> {
    let current = std::env::current_exe().context("tidak dapat menentukan lokasi binary saat ini")?;
    let target = std::fs::canonicalize(&current).unwrap_or(current);
    let parent = target.parent().ok_or_else(|| anyhow!("lokasi binary tidak valid"))?;

    let staged = parent.join(format!(".prmth_new_{}", crate::util::short_id()));
    std::fs::copy(new_bin, &staged).with_context(|| format!("menyalin update ke {}", staged.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&staged, &target).with_context(|| format!("mengganti {}", target.display()))?;
        // Ensure both `prmth` and `primatha` aliases exist in the same bin directory
        let prmth_alias = parent.join("prmth");
        if !prmth_alias.exists() {
            let _ = std::os::unix::fs::symlink(&target, &prmth_alias);
        }
    }

    #[cfg(windows)]
    {
        let old = target.with_extension("exe.old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&target, &old)?;
        std::fs::rename(&staged, &target)?;
    }

    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dest_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dest_path)?;
        } else {
            std::fs::copy(entry.path(), dest_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_semver() {
        assert_eq!(parse_semver("v0.1.5"), Some((0, 1, 5)));
        assert_eq!(parse_semver("0.2.0-rc1"), Some((0, 2, 0)));
        assert!(is_newer("v0.1.6", "0.1.5"));
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("v0.1.5", "0.1.5"));
        assert!(!is_newer("v0.1.0", "0.1.5"));
    }
}
