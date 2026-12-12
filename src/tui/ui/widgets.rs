//! Reusable TUI widgets: purple spinner, action badges, toasts, modal rect, markdown renderer.

use std::time::{Duration, Instant};

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::agent::tools::ActionBadgeKind;
use crate::tui::theme::Theme;

const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn spinner_frame(tick: u64) -> &'static str {
    SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub kind: ToastKind,
    pub message: String,
    pub created_at: Instant,
    pub ttl: Duration,
}

impl Toast {
    pub fn new(kind: ToastKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            created_at: Instant::now(),
            ttl: Duration::from_secs(4),
        }
    }

    pub fn is_expired(&self) -> bool {
        self.created_at.elapsed() >= self.ttl
    }

    pub fn span(&self, theme: &Theme) -> Span<'static> {
        let (icon, color) = match self.kind {
            ToastKind::Info => ("●", theme.accent),
            ToastKind::Success => ("✓", theme.success),
            ToastKind::Warning => ("▲", theme.warning),
            ToastKind::Error => ("✕", theme.error),
        };
        Span::styled(
            format!(" {icon} {} ", crate::util::truncate(&self.message, 64)),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        )
    }
}

/// Styled `[FILE]` / `[SHELL]` / `[PATCH]` / `[GIT]` / `[API]` badge line.
pub fn badge_line(kind: ActionBadgeKind, summary: &str, is_error: bool, theme: &Theme) -> Line<'static> {
    let color = if is_error {
        theme.error
    } else {
        match kind {
            ActionBadgeKind::File => theme.badge_file,
            ActionBadgeKind::Shell => theme.badge_shell,
            ActionBadgeKind::Patch => theme.badge_patch,
            ActionBadgeKind::Git => theme.badge_git,
            ActionBadgeKind::Api => theme.badge_api,
        }
    };
    Line::from(vec![
        Span::styled(
            format!(" [{}] ", kind.label()),
            Style::default().fg(theme.panel).bg(color).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(summary.to_string(), Style::default().fg(if is_error { theme.error } else { theme.text })),
    ])
}

/// Compute a centered modal rectangle (percentage width/height, clamped to minimum cells).
pub fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}

/// Lightweight terminal Markdown styling for assistant messages (headings, code blocks, bullets, inline code/bold).
/// Every line carries `theme.ai_bg` (or `theme.ai_code_bg` for code blocks) and a subtle left accent bar.
pub fn render_markdown_lines(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut in_code = false;
    let bar = Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_bg));
    let ai_line_style = Style::default().bg(theme.ai_bg);

    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            let lang = trimmed.trim_start_matches('`').trim();
            let label = if in_code {
                if lang.is_empty() { "── code ──".to_string() } else { format!("── {lang} ──") }
            } else {
                "──────────".to_string()
            };
            lines.push(
                Line::from(vec![
                    bar.clone(),
                    Span::styled(label, Style::default().fg(theme.muted).bg(theme.ai_bg)),
                ])
                .style(ai_line_style),
            );
            continue;
        }
        if in_code {
            lines.push(
                Line::from(vec![
                    Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_code_bg)),
                    Span::styled(raw.to_string(), Style::default().fg(theme.accent).bg(theme.ai_code_bg)),
                ])
                .style(Style::default().bg(theme.ai_code_bg)),
            );
            continue;
        }
        if let Some(h) = trimmed.strip_prefix("### ") {
            lines.push(
                Line::from(vec![
                    bar.clone(),
                    Span::styled(h.to_string(), Style::default().fg(theme.accent).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
                ])
                .style(ai_line_style),
            );
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            lines.push(
                Line::from(vec![
                    bar.clone(),
                    Span::styled(h.to_string(), Style::default().fg(theme.accent).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
                ])
                .style(ai_line_style),
            );
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            lines.push(
                Line::from(vec![
                    bar.clone(),
                    Span::styled(
                        h.to_string(),
                        Style::default()
                            .fg(theme.accent)
                            .bg(theme.ai_bg)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    ),
                ])
                .style(ai_line_style),
            );
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let mut spans = vec![bar.clone(), Span::styled("• ", Style::default().fg(theme.accent).bg(theme.ai_bg))];
            spans.extend(style_inline(rest, theme));
            lines.push(Line::from(spans).style(ai_line_style));
        } else {
            let mut spans = vec![bar.clone()];
            spans.extend(style_inline(raw, theme));
            lines.push(Line::from(spans).style(ai_line_style));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(vec![bar]).style(ai_line_style));
    }
    lines
}

fn style_inline(s: &str, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            if !buf.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut buf), Style::default().fg(theme.text).bg(theme.ai_bg)));
            }
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '`') {
                let code: String = chars[i + 1..i + 1 + end].iter().collect();
                spans.push(Span::styled(format!(" {code} "), Style::default().fg(theme.accent).bg(theme.ai_code_bg)));
                i += end + 2;
                continue;
            }
        } else if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if !buf.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut buf), Style::default().fg(theme.text).bg(theme.ai_bg)));
            }
            let rest = &chars[i + 2..];
            if let Some(end) = rest.windows(2).position(|w| w == ['*', '*']) {
                let bold: String = rest[..end].iter().collect();
                spans.push(Span::styled(
                    bold,
                    Style::default().fg(theme.text).bg(theme.ai_bg).add_modifier(Modifier::BOLD),
                ));
                i += end + 4;
                continue;
            }
        }
        buf.push(chars[i]);
        i += 1;
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, Style::default().fg(theme.text).bg(theme.ai_bg)));
    }
    spans
}

/// Word-wrap a styled `Line` to `width` columns and right-pad EVERY resulting row
/// with spaces carrying `bg`, so the background fills 100% of the pane width (not just behind glyphs).
pub fn wrap_and_pad_line(
    line: Line<'static>,
    width: usize,
    bg: Color,
    continuation_prefix: Option<Span<'static>>,
) -> Vec<Line<'static>> {
    if width == 0 {
        return vec![line];
    }
    let bg_style = Style::default().bg(bg);
    let prefix_w = continuation_prefix.as_ref().map(|p| p.content.width()).unwrap_or(0);

    let mut out: Vec<Line<'static>> = Vec::new();
    let mut cur_spans: Vec<Span<'static>> = Vec::new();
    let mut cur_w: usize = 0;

    let flush = |out: &mut Vec<Line<'static>>, spans: &mut Vec<Span<'static>>, w: &mut usize| {
        if *w < width {
            spans.push(Span::styled(" ".repeat(width - *w), bg_style));
        }
        out.push(Line::from(std::mem::take(spans)).style(bg_style));
        *w = 0;
    };

    let start_continuation = |spans: &mut Vec<Span<'static>>, w: &mut usize| {
        if let Some(p) = &continuation_prefix
            && prefix_w < width
        {
            spans.push(p.clone());
            *w = prefix_w;
        }
    };

    for span in line.spans {
        let style = span.style.bg(span.style.bg.unwrap_or(bg));
        // Split into alternating whitespace / non-whitespace chunks for clean word wrapping.
        let text = span.content.as_ref();
        let mut idx = 0;
        while idx < text.len() {
            let is_ws = text[idx..].chars().next().is_some_and(char::is_whitespace);
            let next_idx = text[idx..]
                .char_indices()
                .find(|(_, c)| c.is_whitespace() != is_ws)
                .map(|(off, _)| idx + off)
                .unwrap_or(text.len());
            let token = &text[idx..next_idx];
            idx = next_idx;

            let tok_w = token.width();
            if cur_w + tok_w <= width {
                cur_spans.push(Span::styled(token.to_string(), style));
                cur_w += tok_w;
            } else if !is_ws && tok_w <= width.saturating_sub(prefix_w) && cur_w > prefix_w {
                // Move whole word to next wrapped line.
                flush(&mut out, &mut cur_spans, &mut cur_w);
                start_continuation(&mut cur_spans, &mut cur_w);
                cur_spans.push(Span::styled(token.to_string(), style));
                cur_w += tok_w;
            } else {
                // Token is too long for a single row (or trailing spaces at edge): wrap char-by-char.
                let mut piece = String::new();
                for ch in token.chars() {
                    let cw = ch.width().unwrap_or(0);
                    if cur_w + cw > width && cur_w > 0 {
                        if !piece.is_empty() {
                            cur_spans.push(Span::styled(std::mem::take(&mut piece), style));
                        }
                        flush(&mut out, &mut cur_spans, &mut cur_w);
                        start_continuation(&mut cur_spans, &mut cur_w);
                        if ch.is_whitespace() {
                            continue;
                        }
                    }
                    piece.push(ch);
                    cur_w += cw;
                }
                if !piece.is_empty() {
                    cur_spans.push(Span::styled(piece, style));
                }
            }
        }
    }

    // Always emit at least one full-width padded row.
    if out.is_empty() || !cur_spans.is_empty() {
        flush(&mut out, &mut cur_spans, &mut cur_w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_and_pad_fills_full_width() {
        let bg = Color::Rgb(0x38, 0x2F, 0x42);
        let line = Line::from(vec![
            Span::styled(" ▎ ", Style::default().fg(Color::White).bg(bg)),
            Span::styled("hello world from primatha cli", Style::default().fg(Color::White).bg(bg)),
        ]);
        let prefix = Some(Span::styled(" ▎ ", Style::default().fg(Color::White).bg(bg)));
        let rows = wrap_and_pad_line(line, 18, bg, prefix);
        assert!(rows.len() >= 2);
        for r in &rows {
            assert_eq!(r.width(), 18);
            assert_eq!(r.style.bg, Some(bg));
        }
    }
}
