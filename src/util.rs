//! Small shared helpers.

/// Truncate to at most `max` chars (on a char boundary), appending an ellipsis.
pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Keep the head and tail of a long output, eliding the middle.
pub fn truncate_middle(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let half = max / 2;
    let head: String = s.chars().take(half).collect();
    let tail: String = s.chars().skip(n - half).collect();
    format!("{head}\n… [{} characters omitted] …\n{tail}", n - 2 * half)
}

pub fn short_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// 3200 → "3.2k", 16384 → "16k".
pub fn human_tokens(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else if n < 10_000 {
        let v = n as f64 / 1000.0;
        let s = format!("{v:.1}");
        format!("{}k", s.trim_end_matches(".0"))
    } else if n < 1_000_000 {
        format!("{}k", (n as f64 / 1000.0).round() as u64)
    } else {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    }
}

/// Rough token estimate (~4 chars per token).
pub fn estimate_tokens(s: &str) -> u64 {
    (s.len() as u64).div_ceil(4)
}

/// Lowercase slug: letters, digits and dashes.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

pub fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("")
}

pub fn now_rfc3339() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

/// "2026-12-12T19:54:29+07:00" → "Dec 12 19:54".
pub fn pretty_time(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|d| d.with_timezone(&chrono::Local).format("%b %d %H:%M").to_string())
        .unwrap_or_else(|_| ts.to_string())
}

/// "2026-12-12T19:54:29+07:00" → "12 Dec 2026, 19:54".
pub fn pretty_datetime(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|d| d.with_timezone(&chrono::Local).format("%d %b %Y, %H:%M").to_string())
        .unwrap_or_else(|_| ts.to_string())
}

/// Open a URL in the user's browser (best effort).
pub fn open_browser(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    let cmd = ("open", vec![url]);
    #[cfg(target_os = "windows")]
    let cmd = ("cmd", vec!["/C", "start", "", url]);
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let cmd = ("xdg-open", vec![url]);
    std::process::Command::new(cmd.0)
        .args(cmd.1)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// Count (added, removed) lines between two texts using common prefix/suffix trimming + LCS on the middle.
pub fn diff_stats(old: &str, new: &str) -> (usize, usize) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let (mut ea, mut eb) = (a.len(), b.len());
    while ea > start && eb > start && a[ea - 1] == b[eb - 1] {
        ea -= 1;
        eb -= 1;
    }
    let (ma, mb) = (&a[start..ea], &b[start..eb]);
    if ma.len() * mb.len() > 4_000_000 {
        return (mb.len(), ma.len());
    }
    // LCS length via DP (rolling rows)
    let mut prev = vec![0usize; mb.len() + 1];
    for x in ma {
        let mut cur = vec![0usize; mb.len() + 1];
        for (j, y) in mb.iter().enumerate() {
            cur[j + 1] = if x == y { prev[j] + 1 } else { cur[j].max(prev[j + 1]) };
        }
        prev = cur;
    }
    let lcs = prev[mb.len()];
    (mb.len() - lcs, ma.len() - lcs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_format() {
        assert_eq!(human_tokens(950), "950");
        assert_eq!(human_tokens(3200), "3.2k");
        assert_eq!(human_tokens(8000), "8k");
        assert_eq!(human_tokens(16384), "16k");
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Super Memory AI!"), "super-memory-ai");
        assert_eq!(slugify("  --x__y "), "x-y");
    }

    #[test]
    fn diffs() {
        assert_eq!(diff_stats("a\nb\nc", "a\nB\nc\nd"), (2, 1));
        assert_eq!(diff_stats("", "x\ny"), (2, 0));
    }

    #[test]
    fn truncation() {
        assert_eq!(truncate("hello", 3), "he…");
        assert!(truncate_middle(&"x".repeat(100), 20).contains("omitted"));
    }
}
