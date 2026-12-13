//! System clipboard + OSC 52 terminal escape helper for clean chat-only copy.

use std::io::Write;
use std::process::{Command, Stdio};

/// Copy `text` to the clipboard using BOTH OSC 52 (works over SSH & modern terminals)
/// and any available native clipboard tool (`wl-copy`, `xclip`, `xsel`, `pbcopy`, `clip.exe`).
pub fn copy_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let osc_ok = send_osc52(text);
    let native_ok = try_native_clipboard(text);
    osc_ok || native_ok
}

fn send_osc52(text: &str) -> bool {
    let encoded = base64_encode(text.as_bytes());
    let seq = if std::env::var_os("TMUX").is_some() {
        format!("\x1bPtmux;\x1b\x1b]52;c;{encoded}\x07\x1b\\")
    } else {
        format!("\x1b]52;c;{encoded}\x07")
    };
    let mut out = std::io::stdout();
    out.write_all(seq.as_bytes()).is_ok() && out.flush().is_ok()
}

fn try_native_clipboard(text: &str) -> bool {
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("pbcopy", &[]),
        ("clip.exe", &[]),
        ("clip", &[]),
    ];

    for (bin, args) in candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take()
                && stdin.write_all(text.as_bytes()).is_ok()
            {
                drop(stdin);
                if child.wait().is_ok_and(|s| s.success()) {
                    return true;
                }
            }
        }
    }
    false
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3F) as usize] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_properly() {
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(b"prmth"), "cHJtdGg=");
        assert_eq!(base64_encode(b"abc"), "YWJj");
    }
}
