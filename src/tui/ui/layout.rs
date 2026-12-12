//! Main 3-pane TUI layout (Status Bar / Output + Thinking / Input) and all secondary modals.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use crate::tui::app::{
    AddCustomApiState, AddSkillState, App, CustomApiField, FocusPane, GitCommitState, GitMenuState, GitOutputState,
    ModelPickerState, Overlay, SessionPickerState, SkillsManagerState, TranscriptItem,
};
use crate::tui::theme::Theme;
use crate::tui::ui::palette::render_palette;
use crate::tui::ui::settings::render_settings;
use crate::tui::ui::widgets::{badge_line, centered_rect, render_markdown_lines, spinner_frame, wrap_and_pad_line};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let theme = app.theme;
    app.last_area_width = area.width;

    // Paint full background in theme.bg (#2D2D2D).
    frame.render_widget(Block::default().style(Style::default().bg(theme.bg)), area);

    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(5)])
        .split(area);

    render_status_bar(frame, root[0], app, &theme);

    // 2-pane split: Left (default 30% info + sessions) │ Right (default 70% chat + input)
    let left_pct = app.sidebar_percent.clamp(15, 55);
    let right_pct = 100u16.saturating_sub(left_pct);
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(left_pct), Constraint::Percentage(right_pct)])
        .split(root[1]);

    render_sidebar(frame, body[0], app, &theme);

    let input_lines = app.input.lines().count().max(1).min(4) as u16;
    let confirm_height = if app.pending_confirm.is_some() { 4 } else { 0 };
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(5),                  // Chat Output (+ Thinking sub-pane)
            Constraint::Length(confirm_height),  // Confirmation bar (when active)
            Constraint::Length(input_lines + 2), // Input pane (1-4 lines + borders)
        ])
        .split(body[1]);

    render_middle(frame, right[0], app, &theme);
    if confirm_height > 0 {
        render_confirm_bar(frame, right[1], app, &theme);
    }
    render_input_pane(frame, right[2], app, &theme);

    // Floating autocomplete above input pane when no modal is open & Chat is focused.
    if matches!(app.overlay, Overlay::None) && app.focus == FocusPane::Chat {
        let completions = app.completions();
        if !completions.is_empty() {
            render_completions(frame, right[2], &completions, app.completion_selected, &theme);
        }
    }

    // Active modal overlay.
    match &app.overlay {
        Overlay::None => {}
        Overlay::Palette(st) => {
            render_palette(frame, area, st, app.thinking.visible, app.thinking.level.as_str(), &theme);
        }
        Overlay::Settings(st) => {
            render_settings(frame, area, st, &app.config, app.memory.entries(), &theme);
        }
        Overlay::ModelPicker(st) => render_model_picker(frame, area, st, &theme),
        Overlay::AddCustomApi(st) => render_add_custom_api(frame, area, st, app.tick, &theme),
        Overlay::SessionPicker(st) => render_session_picker(frame, area, st, &app.session.meta.id, &theme),
        Overlay::AddSkill(st) => render_add_skill(frame, area, st, app.tick, &theme),
        Overlay::SkillsManager(st) => render_skills_manager(frame, area, st, &theme),
        Overlay::GitMenu(st) => render_git_menu(frame, area, st, &theme),
        Overlay::GitCommit(st) => render_git_commit(frame, area, st, app.tick, &theme),
        Overlay::GitOutput(st) => render_git_output(frame, area, st, &theme),
        Overlay::Help => render_help_modal(frame, area, &theme),
    }
}

fn render_status_bar(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let used = crate::util::human_tokens(app.session.estimated_context_tokens());
    let ctx_limit = crate::util::human_tokens(app.config.agent.context_limit);
    let mem_status = if app.config.memory.enabled { "ON" } else { "OFF" };

    let mut left_spans = vec![
        Span::styled(" ◆ primatha ", Style::default().fg(theme.panel).bg(theme.accent).add_modifier(Modifier::BOLD)),
        Span::styled(
            format!(" {}/{} ", app.provider_name, app.model_name),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
        Span::styled("· ", Style::default().fg(theme.muted)),
        Span::styled(format!("thinking:{}", app.thinking.level), Style::default().fg(theme.accent)),
        Span::styled(if app.thinking.visible { "" } else { " (hidden)" }, Style::default().fg(theme.muted)),
        Span::styled(format!(" · tokens: {used}/{ctx_limit} "), Style::default().fg(theme.muted)),
        Span::styled(
            format!("· memory:{mem_status}"),
            Style::default().fg(if app.config.memory.enabled { theme.success } else { theme.muted }),
        ),
    ];

    if app.streaming {
        left_spans.push(Span::styled(
            format!("  {} ", spinner_frame(app.tick)),
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
    }

    let left_line = Line::from(left_spans);
    let left_width = left_line.width() as u16;
    let right_span = if let Some(toast) = app.active_toast() {
        toast.span(theme)
    } else {
        Span::styled(" Ctrl-P menu · Ctrl-B sesi · Alt+[/] split ", Style::default().fg(theme.muted))
    };
    let max_right = area.width.saturating_sub(left_width + 1);
    let right_width = (right_span.width() as u16).min(max_right);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(20), Constraint::Length(right_width)])
        .split(area);

    frame.render_widget(Paragraph::new(left_line).style(Style::default().bg(theme.panel)), cols[0]);
    frame.render_widget(
        Paragraph::new(Line::from(right_span).right_aligned()).style(Style::default().bg(theme.panel)),
        cols[1],
    );
}

fn render_sidebar(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let focused = matches!(app.overlay, Overlay::None) && app.focus == FocusPane::Sidebar;
    let border_col = if focused { theme.border_focus } else { theme.border };
    let ratio_label = format!(" {}% │ {}% ", app.sidebar_percent, 100u16.saturating_sub(app.sidebar_percent));

    let outer = Block::default()
        .title(Span::styled(
            if focused { " ◆ Sesi & Info [FOKUS] " } else { " ◆ Sesi & Info " },
            Style::default().fg(if focused { theme.accent } else { theme.muted }).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::from(Span::styled(ratio_label, Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border_col))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let info_height = 10u16.min(inner.height.saturating_sub(4)).max(5);
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(info_height), Constraint::Min(3), Constraint::Length(2)])
        .split(inner);

    // 1. Active Session Metadata Card (Nama, Token, Tanggal Dibuat, Terakhir Diperbarui)
    let meta = &app.session.meta;
    let used_ctx = app.session.estimated_context_tokens();
    let ctx_limit = app.config.agent.context_limit.max(1);
    let bar_w = sections[0].width.saturating_sub(4).clamp(8, 24) as usize;
    let filled = (((used_ctx.min(ctx_limit) as f64) / (ctx_limit as f64)) * bar_w as f64).round() as usize;
    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(bar_w.saturating_sub(filled)));

    let info_lines = vec![
        Line::from(vec![
            Span::styled(" Sesi: ", Style::default().fg(theme.muted)),
            Span::styled(
                crate::util::truncate(&meta.title, sections[0].width.saturating_sub(8) as usize),
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Token: ", Style::default().fg(theme.muted)),
            Span::styled(
                format!("{} / {}", crate::util::human_tokens(used_ctx), crate::util::human_tokens(ctx_limit)),
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(Span::styled(format!(" {bar}"), Style::default().fg(theme.accent))),
        Line::from(Span::styled(
            format!(
                " In {} · Out {} · Max {}",
                crate::util::human_tokens(meta.input_tokens),
                crate::util::human_tokens(meta.output_tokens),
                crate::util::human_tokens(app.thinking.max_tokens() as u64),
            ),
            Style::default().fg(theme.muted),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(" Dibuat    : ", Style::default().fg(theme.muted)),
            Span::styled(crate::util::pretty_datetime(&meta.created_at), Style::default().fg(theme.text)),
        ]),
        Line::from(vec![
            Span::styled(" Diperbarui: ", Style::default().fg(theme.muted)),
            Span::styled(crate::util::pretty_datetime(&meta.updated_at), Style::default().fg(theme.text)),
        ]),
    ];

    frame.render_widget(
        Paragraph::new(info_lines)
            .block(Block::default().borders(Borders::BOTTOM).border_style(Style::default().fg(theme.border)))
            .wrap(Wrap { trim: false }),
        sections[0],
    );

    // 2. Session List (switch / add / rename / delete)
    let list_title = format!(" Daftar Sesi ({}) ", app.sidebar_sessions.len());
    let max_title = sections[1].width.saturating_sub(10).max(8) as usize;
    let items: Vec<ListItem> = app
        .sidebar_sessions
        .iter()
        .map(|s| {
            let is_active = s.id == meta.id;
            let dot = if is_active { "● " } else { "  " };
            let title_str = crate::util::truncate(&s.title, max_title);
            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(dot, Style::default().fg(if is_active { theme.accent } else { theme.muted })),
                    Span::styled(
                        title_str,
                        Style::default()
                            .fg(if is_active { theme.text } else { theme.muted })
                            .add_modifier(if is_active { Modifier::BOLD } else { Modifier::empty() }),
                    ),
                ]),
                Line::from(Span::styled(
                    format!(
                        "   {} msg · {} tok · {}",
                        s.message_count,
                        crate::util::human_tokens(s.input_tokens + s.output_tokens),
                        crate::util::pretty_time(&s.updated_at),
                    ),
                    Style::default().fg(theme.muted),
                )),
            ])
        })
        .collect();

    let mut ls = ListState::default();
    if !items.is_empty() {
        ls.select(Some(app.sidebar_selected.min(items.len() - 1)));
    }
    let list = List::new(items)
        .block(Block::default().title(Span::styled(list_title, Style::default().fg(theme.accent_dim))))
        .highlight_style(if focused {
            Style::default().bg(theme.selection_bg).fg(theme.accent)
        } else {
            Style::default().bg(theme.surface)
        });
    frame.render_stateful_widget(list, sections[1], &mut ls);

    // 3. Bottom area: inline rename input OR sidebar action hints
    if let Some((_, buf)) = &app.sidebar_renaming {
        let p = Paragraph::new(Line::from(vec![
            Span::styled(" Nama: ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(buf.clone(), Style::default().fg(theme.text)),
            Span::styled("▏", Style::default().fg(theme.accent)),
        ]))
        .style(Style::default().bg(theme.surface))
        .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(theme.accent)));
        frame.render_widget(p, sections[2]);
    } else {
        let hint = if focused {
            " Enter ganti · n baru · r rename · d hapus · Esc chat"
        } else {
            " Ctrl-B sesi · Alt+[/] lebar"
        };
        let p = Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(theme.muted))))
            .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(theme.border)));
        frame.render_widget(p, sections[2]);
    }
}

fn render_middle(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let show_live_thinking = app.thinking.visible && !app.stream_thinking.is_empty();
    let output_area = if show_live_thinking && area.height >= 10 {
        let thinking_h = (area.height / 4).clamp(4, 10);
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(thinking_h), Constraint::Min(4)])
            .split(area);
        render_thinking_pane(frame, split[0], &app.stream_thinking, app.streaming, app.tick, theme);
        split[1]
    } else {
        area
    };

    if app.transcript.is_empty() && !app.streaming {
        render_welcome(frame, output_area, app, theme);
        return;
    }

    let inner_height = output_area.height.saturating_sub(2) as usize;
    let inner_width = output_area.width.saturating_sub(2).max(1) as usize;

    let mut lines: Vec<Line<'static>> = Vec::new();
    let user_line_style = Style::default().bg(theme.user_bg);
    let ai_line_style = Style::default().bg(theme.ai_bg);
    let think_line_style = Style::default().bg(theme.thinking_bg);
    let user_bar = Span::styled(" ▎ ", Style::default().fg(theme.accent).bg(theme.user_bg));
    let ai_bar = Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_bg));
    let code_bar = Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_code_bg));
    let think_bar = Span::styled(" ▎   ", Style::default().fg(theme.accent_dim).bg(theme.thinking_bg));

    let push_padded = |out: &mut Vec<Line<'static>>,
                       line: Line<'static>,
                       bg: ratatui::style::Color,
                       cont: Option<Span<'static>>| {
        out.extend(wrap_and_pad_line(line, inner_width, bg, cont));
    };

    for item in &app.transcript {
        match item {
            TranscriptItem::User { text, skills } => {
                lines.push(Line::from(""));
                // Full-width User bubble header
                push_padded(
                    &mut lines,
                    Line::from(vec![
                        Span::styled(" ▎ ", Style::default().fg(theme.accent).bg(theme.user_bg).add_modifier(Modifier::BOLD)),
                        Span::styled("You", Style::default().fg(theme.accent).bg(theme.user_bg).add_modifier(Modifier::BOLD)),
                    ]),
                    theme.user_bg,
                    Some(user_bar.clone()),
                );
                for l in text.lines() {
                    push_padded(
                        &mut lines,
                        Line::from(vec![
                            user_bar.clone(),
                            Span::styled(l.to_string(), Style::default().fg(theme.user_fg).bg(theme.user_bg)),
                        ]),
                        theme.user_bg,
                        Some(user_bar.clone()),
                    );
                }
                if !skills.is_empty() {
                    let mut row = vec![user_bar.clone()];
                    for s in skills {
                        row.push(Span::styled(
                            format!(" @{s} "),
                            Style::default().fg(theme.panel).bg(theme.accent_dim),
                        ));
                        row.push(Span::styled(" ", user_line_style));
                    }
                    push_padded(&mut lines, Line::from(row), theme.user_bg, Some(user_bar.clone()));
                }
            }
            TranscriptItem::Assistant { text, thinking } => {
                lines.push(Line::from(""));
                // Full-width AI bubble header
                push_padded(
                    &mut lines,
                    Line::from(vec![
                        Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
                        Span::styled("◆ Primatha", Style::default().fg(theme.accent).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
                    ]),
                    theme.ai_bg,
                    Some(ai_bar.clone()),
                );
                if app.thinking.visible
                    && let Some(t) = thinking
                    && !t.trim().is_empty()
                {
                    if app.thinking.expanded_history {
                        push_padded(
                            &mut lines,
                            Line::from(vec![
                                Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.thinking_bg)),
                                Span::styled(
                                    "▾ Thinking (Ctrl-O ringkas)",
                                    Style::default().fg(theme.accent).bg(theme.thinking_bg).add_modifier(Modifier::ITALIC),
                                ),
                            ]),
                            theme.thinking_bg,
                            Some(think_bar.clone()),
                        );
                        for tl in t.lines().take(40) {
                            push_padded(
                                &mut lines,
                                Line::from(vec![
                                    think_bar.clone(),
                                    Span::styled(
                                        tl.to_string(),
                                        Style::default().fg(theme.thinking_fg).bg(theme.thinking_bg).add_modifier(Modifier::ITALIC),
                                    ),
                                ]),
                                theme.thinking_bg,
                                Some(think_bar.clone()),
                            );
                        }
                    } else {
                        let preview = crate::util::truncate(crate::util::first_line(t.trim()), 68);
                        push_padded(
                            &mut lines,
                            Line::from(vec![
                                Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.thinking_bg)),
                                Span::styled(
                                    "▸ Thinking: ",
                                    Style::default().fg(theme.accent).bg(theme.thinking_bg).add_modifier(Modifier::ITALIC),
                                ),
                                Span::styled(
                                    preview,
                                    Style::default().fg(theme.thinking_fg).bg(theme.thinking_bg).add_modifier(Modifier::ITALIC),
                                ),
                                Span::styled("  (Ctrl-O buka)", Style::default().fg(theme.muted).bg(theme.thinking_bg)),
                            ]),
                            theme.thinking_bg,
                            Some(think_bar.clone()),
                        );
                    }
                }
                if !text.is_empty() {
                    for md_line in render_markdown_lines(text, theme) {
                        let is_code = md_line.style.bg == Some(theme.ai_code_bg);
                        let (bg, cont) = if is_code {
                            (theme.ai_code_bg, code_bar.clone())
                        } else {
                            (theme.ai_bg, ai_bar.clone())
                        };
                        push_padded(&mut lines, md_line, bg, Some(cont));
                    }
                }
            }
            TranscriptItem::Badge { kind, summary, output_preview, is_error } => {
                push_padded(&mut lines, badge_line(*kind, summary, *is_error, theme), theme.bg, None);
                if let Some(prev) = output_preview {
                    for pl in prev.lines().take(3) {
                        push_padded(
                            &mut lines,
                            Line::from(Span::styled(
                                format!("   ╰ {}", crate::util::truncate(pl, 96)),
                                Style::default().fg(theme.muted),
                            )),
                            theme.bg,
                            None,
                        );
                    }
                }
            }
            TranscriptItem::Notice { text, is_error } => {
                lines.push(Line::from(""));
                let color = if *is_error { theme.error } else { theme.accent };
                for l in text.lines() {
                    push_padded(
                        &mut lines,
                        Line::from(Span::styled(format!("  • {l}"), Style::default().fg(color))),
                        theme.bg,
                        None,
                    );
                }
            }
        }
    }

    if app.streaming {
        lines.push(Line::from(""));
        if !app.stream_text.is_empty() {
            push_padded(
                &mut lines,
                Line::from(vec![
                    Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
                    Span::styled("◆ Primatha", Style::default().fg(theme.accent).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
                ]),
                theme.ai_bg,
                Some(ai_bar.clone()),
            );
            for md_line in render_markdown_lines(&app.stream_text, theme) {
                let is_code = md_line.style.bg == Some(theme.ai_code_bg);
                let (bg, cont) = if is_code {
                    (theme.ai_code_bg, code_bar.clone())
                } else {
                    (theme.ai_bg, ai_bar.clone())
                };
                push_padded(&mut lines, md_line, bg, Some(cont));
            }
        }
        // Spinner on a separate line (purple #C9A8E0).
        let label = if app.thinking.visible && !app.stream_thinking.is_empty() && app.stream_text.is_empty() {
            "Thinking…"
        } else if app.stream_text.is_empty() {
            "Waiting for model…"
        } else {
            "Streaming…"
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {} ", spinner_frame(app.tick)),
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(label, Style::default().fg(theme.accent)),
            Span::styled("  (Esc interrupt)", Style::default().fg(theme.muted)),
        ]));
    }

    let _ = (ai_line_style, think_line_style);
    // Exact visual line count since every line is already wrapped to `inner_width`.
    let max_scroll = lines.len().saturating_sub(inner_height) as u16;
    if app.auto_scroll {
        app.scroll = max_scroll;
    } else {
        app.scroll = app.scroll.min(max_scroll);
    }

    let session_title = format!(" {} ", crate::util::truncate(&app.session.meta.title, 42));
    let block = Block::default()
        .title(Span::styled(session_title, Style::default().fg(theme.muted)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.bg));

    let para = Paragraph::new(lines).block(block).scroll((app.scroll, 0));
    frame.render_widget(para, output_area);
}

fn render_thinking_pane(frame: &mut Frame, area: Rect, content: &str, streaming: bool, tick: u64, theme: &Theme) {
    let title = if streaming {
        format!(" ▸ Thinking {} ", spinner_frame(tick))
    } else {
        " ▸ Thinking ".to_string()
    };
    let block = Block::default()
        .title(Span::styled(title, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.accent_dim))
        .style(Style::default().bg(theme.thinking_bg));

    let inner_h = area.height.saturating_sub(2) as usize;
    let inner_w = area.width.saturating_sub(2).max(1) as usize;
    let mut all_lines: Vec<Line<'static>> = Vec::new();
    for l in content.lines() {
        all_lines.extend(wrap_and_pad_line(
            Line::from(Span::styled(
                format!(" {l}"),
                Style::default().fg(theme.thinking_fg).bg(theme.thinking_bg).add_modifier(Modifier::ITALIC),
            )),
            inner_w,
            theme.thinking_bg,
            None,
        ));
    }
    let scroll = all_lines.len().saturating_sub(inner_h) as u16;
    let para = Paragraph::new(all_lines).block(block).scroll((scroll, 0));
    frame.render_widget(para, area);
}

fn render_welcome(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.bg));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let skill_count = app.skills.list().map(|v| v.len()).unwrap_or(0);
    let mem_count = app.memory.entries().len();
    let lines = vec![
        Line::from(""),
        Line::from(Span::styled("   ◆  P R I M A T H A", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD))),
        Line::from(Span::styled(
            "   Minimalist agentic coding CLI · Rust + Ratatui",
            Style::default().fg(theme.muted),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("   Model     ", Style::default().fg(theme.muted)),
            Span::styled(format!("{}/{}", app.provider_name, app.model_name), Style::default().fg(theme.text).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  (thinking: {})", app.thinking.level), Style::default().fg(theme.accent)),
        ]),
        Line::from(vec![
            Span::styled("   Workspace ", Style::default().fg(theme.muted)),
            Span::styled(app.workdir.display().to_string(), Style::default().fg(theme.text)),
        ]),
        Line::from(vec![
            Span::styled("   Memory    ", Style::default().fg(theme.muted)),
            Span::styled(format!("Supermemory active ({mem_count} notes)"), Style::default().fg(theme.success)),
            Span::styled(format!(" · {skill_count} @skills installed"), Style::default().fg(theme.muted)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("   Ctrl-P ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled("Command Palette   ", Style::default().fg(theme.muted)),
            Span::styled("Ctrl-T ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled("Thinking Level   ", Style::default().fg(theme.muted)),
            Span::styled("@skill ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled("Invoke Skill   ", Style::default().fg(theme.muted)),
            Span::styled("/help ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled("Shortcuts", Style::default().fg(theme.muted)),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_confirm_bar(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(pending) = &app.pending_confirm else { return };
    let block = Block::default()
        .title(Span::styled(
            " Action Confirmation Required ",
            Style::default().fg(theme.warning).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.warning))
        .style(Style::default().bg(theme.panel));
    let lines = vec![
        badge_line(pending.badge_kind, &pending.summary, false, theme),
        Line::from(vec![
            Span::styled("  Proceed? ", Style::default().fg(theme.text).add_modifier(Modifier::BOLD)),
            Span::styled(" [Y] Allow ", Style::default().fg(theme.panel).bg(theme.success).add_modifier(Modifier::BOLD)),
            Span::raw("  "),
            Span::styled(" [N] Decline ", Style::default().fg(theme.panel).bg(theme.error).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("   {}", crate::util::truncate(crate::util::first_line(&pending.detail), 50)),
                Style::default().fg(theme.muted),
            ),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_input_pane(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let focused = matches!(app.overlay, Overlay::None) && app.pending_confirm.is_none() && app.focus == FocusPane::Chat;
    let border_color = if focused { theme.border_focus } else { theme.border };
    let title_hint = if app.streaming {
        " Esc interrupt "
    } else {
        " Enter send · Shift+Enter newline · @skill · /cmd "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border_color))
        .title_bottom(Line::from(Span::styled(title_hint, Style::default().fg(theme.muted))).right_aligned())
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines: Vec<Line<'static>> = Vec::new();
    if app.input.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("▸ ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled("Ask Primatha anything, type @skill or /command…", Style::default().fg(theme.muted)),
        ]));
    } else {
        for (i, line) in app.input.split('\n').enumerate() {
            let prefix = if i == 0 { "▸ " } else { "  " };
            lines.push(Line::from(vec![
                Span::styled(prefix, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                Span::styled(line.to_string(), Style::default().fg(theme.text)),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);

    if focused {
        let before = &app.input[..app.cursor];
        let row = before.matches('\n').count() as u16;
        let col_str = before.rsplit('\n').next().unwrap_or("");
        let col = 2 + col_str.width() as u16;
        let cx = inner.x + col.min(inner.width.saturating_sub(1));
        let cy = inner.y + row.min(inner.height.saturating_sub(1));
        frame.set_cursor_position(Position::new(cx, cy));
    }
}

fn render_completions(
    frame: &mut Frame,
    input_area: Rect,
    items: &[crate::tui::app::CompletionItem],
    selected: usize,
    theme: &Theme,
) {
    let h = (items.len() as u16 + 2).min(10);
    let w = input_area.width.min(68);
    let y = input_area.y.saturating_sub(h);
    let popup = Rect::new(input_area.x, y, w, h);
    frame.render_widget(Clear, popup);

    let title = if items.first().map(|i| i.trigger) == Some('@') {
        " @Skills (Tab to insert) "
    } else {
        " /Commands (Tab to insert) "
    };
    let list_items: Vec<ListItem> = items
        .iter()
        .map(|i| {
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {:<18}", i.insert.trim()), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                Span::styled(crate::util::truncate(&i.description, 44), Style::default().fg(theme.muted)),
            ]))
        })
        .collect();
    let mut ls = ListState::default();
    ls.select(Some(selected.min(items.len() - 1)));
    let list = List::new(list_items)
        .block(
            Block::default()
                .title(Span::styled(title, Style::default().fg(theme.accent)))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border_focus))
                .style(Style::default().bg(theme.panel)),
        )
        .highlight_style(Style::default().bg(theme.selection_bg));
    frame.render_stateful_widget(list, popup, &mut ls);
}

// ---- Secondary Modals ----

fn render_model_picker(frame: &mut Frame, area: Rect, st: &ModelPickerState, theme: &Theme) {
    let modal = centered_rect(64, 64, area);
    frame.render_widget(Clear, modal);
    let outer = Block::default()
        .title(Span::styled(" ◆ Switch Model & Thinking Level ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(
            Line::from(Span::styled(" Enter select · ←/→ thinking level · c custom model · Esc close ", Style::default().fg(theme.muted)))
                .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(4), Constraint::Length(2)])
        .split(inner);

    let lvl_bar = Line::from(vec![
        Span::styled(" Thinking level: ", Style::default().fg(theme.muted)),
        Span::styled(
            format!(" {} (max_tokens={}) ", st.thinking.as_str().to_uppercase(), st.thinking.max_tokens()),
            Style::default().fg(theme.panel).bg(theme.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled("   ←/→ to change", Style::default().fg(theme.muted)),
    ]);
    frame.render_widget(Paragraph::new(lvl_bar), chunks[0]);

    let items: Vec<ListItem> = st
        .entries
        .iter()
        .map(|(p, m)| {
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {:<13}", p), Style::default().fg(theme.accent)),
                Span::styled(m.clone(), Style::default().fg(theme.text)),
            ]))
        })
        .collect();
    let mut ls = ListState::default();
    if !items.is_empty() {
        ls.select(Some(st.selected.min(items.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(Style::default().bg(theme.selection_bg).add_modifier(Modifier::BOLD))
        .highlight_symbol("▸");
    frame.render_stateful_widget(list, chunks[1], &mut ls);

    if let Some(buf) = &st.custom_input {
        let p = Paragraph::new(Line::from(vec![
            Span::styled(" Custom model name: ", Style::default().fg(theme.accent)),
            Span::styled(buf.clone(), Style::default().fg(theme.text)),
            Span::styled("▏", Style::default().fg(theme.accent)),
        ]))
        .style(Style::default().bg(theme.surface));
        frame.render_widget(p, chunks[2]);
    }
}

fn mask_secret(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return "(kosong / lokal)".into();
    }
    let len = trimmed.chars().count();
    if len <= 6 {
        return "•".repeat(len);
    }
    let tail: String = trimmed.chars().rev().take(4).collect::<String>().chars().rev().collect();
    format!("{}{tail}", "•".repeat((len - 4).min(24)))
}

fn render_add_custom_api(frame: &mut Frame, area: Rect, st: &AddCustomApiState, tick: u64, theme: &Theme) {
    let modal = centered_rect(78, 74, area);
    frame.render_widget(Clear, modal);

    let outer = Block::default()
        .title(Span::styled(" ◆ Tambah Custom API (OpenAI-Compatible) ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(
            Line::from(Span::styled(
                " Tab/↑↓ pindah field · Ctrl-T Test API · Ctrl-S Simpan · Esc tutup ",
                Style::default().fg(theme.muted),
            ))
            .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let field_line = |label: &str, value: &str, placeholder: &str, active: bool| -> Line<'static> {
        let ptr = if active { " ▸ " } else { "   " };
        let lbl_style = if active {
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.muted)
        };
        let mut spans = vec![Span::styled(format!("{ptr}{label:<14}: "), lbl_style)];
        if value.is_empty() && !active {
            spans.push(Span::styled(placeholder.to_string(), Style::default().fg(theme.muted)));
        } else {
            spans.push(Span::styled(value.to_string(), Style::default().fg(theme.text)));
            if active {
                spans.push(Span::styled("▏", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)));
            }
        }
        Line::from(spans)
    };

    let slug_preview = if st.slug().is_empty() {
        String::new()
    } else {
        format!("  → [providers.{}]", st.slug())
    };
    let masked_key = if st.api_key.is_empty() { String::new() } else { mask_secret(&st.api_key) };

    let mut lines: Vec<Line<'static>> = vec![
        Line::from(Span::styled(
            "   Isi form di bawah sekaligus, uji koneksi, lalu klik Konfirmasi & Simpan:",
            Style::default().fg(theme.muted),
        )),
        Line::from(""),
        field_line("1. Nama", &st.name, "contoh: openrouter, groq, deepseek", st.focus == CustomApiField::Name),
        Line::from(Span::styled(format!("                    {slug_preview}"), Style::default().fg(theme.accent_dim))),
        field_line(
            "2. URL",
            &st.base_url,
            "contoh: https://openrouter.ai/api/v1",
            st.focus == CustomApiField::BaseUrl,
        ),
        Line::from(""),
        field_line(
            "3. API Key",
            &masked_key,
            "(opsional untuk endpoint lokal)",
            st.focus == CustomApiField::ApiKey,
        ),
        Line::from(""),
        field_line(
            "4. Model",
            &st.default_model,
            "(otomatis terisi saat Test API, atau ketik manual)",
            st.focus == CustomApiField::DefaultModel,
        ),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                if st.focus == CustomApiField::SetActive { " ▸ " } else { "   " },
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<14}: ", "Aktifkan Now"),
                if st.focus == CustomApiField::SetActive {
                    Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.muted)
                },
            ),
            Span::styled(
                if st.set_active { "[✓] Ya (langsung pakai sebagai provider aktif)" } else { "[ ] Tidak (simpan ke config.toml saja)" },
                Style::default().fg(if st.set_active { theme.success } else { theme.muted }),
            ),
            Span::styled(
                if st.focus == CustomApiField::SetActive { "  (Space ubah)" } else { "" },
                Style::default().fg(theme.muted),
            ),
        ]),
        Line::from(""),
    ];

    // Inline Test API status panel
    if st.testing {
        lines.push(Line::from(vec![
            Span::styled(
                format!("   {} ", spinner_frame(tick)),
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled("Menguji koneksi & autentikasi endpoint…", Style::default().fg(theme.accent)),
        ]));
    } else if let Some(res) = &st.test_result {
        let (icon, col) = if res.ok { ("✓", theme.success) } else { ("✕", theme.error) };
        lines.push(Line::from(Span::styled(
            format!("   Status Test : {icon} {}", res.message),
            Style::default().fg(col).add_modifier(Modifier::BOLD),
        )));
        if !res.discovered_models.is_empty() {
            let sample: Vec<&str> = res.discovered_models.iter().take(5).map(String::as_str).collect();
            let extra = res.discovered_models.len().saturating_sub(sample.len());
            let tail = if extra > 0 { format!(" (+{extra} lainnya)") } else { String::new() };
            lines.push(Line::from(vec![
                Span::styled("   Model       : ", Style::default().fg(theme.muted)),
                Span::styled(format!("{}{tail}", sample.join(", ")), Style::default().fg(theme.accent)),
            ]));
        }
    } else {
        lines.push(Line::from(Span::styled(
            "   Status Test : ○ Belum diuji (pilih Test API atau tekan Ctrl-T)",
            Style::default().fg(theme.muted),
        )));
    }

    if let Some(err) = &st.validation_error {
        lines.push(Line::from(Span::styled(format!("   ✕ {err}"), Style::default().fg(theme.error))));
    }

    lines.push(Line::from(""));

    // Action buttons: [ Test API ]  [ Konfirmasi & Simpan ]
    let test_style = if st.focus == CustomApiField::TestButton {
        Style::default().fg(theme.panel).bg(theme.badge_file).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.badge_file).bg(theme.surface)
    };
    let save_style = if st.focus == CustomApiField::SaveButton {
        Style::default().fg(theme.panel).bg(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.accent).bg(theme.surface)
    };

    lines.push(Line::from(vec![
        Span::raw("   "),
        Span::styled(
            if st.focus == CustomApiField::TestButton { " ▸ [ Test API ] " } else { "   [ Test API ] " },
            test_style,
        ),
        Span::raw("    "),
        Span::styled(
            if st.focus == CustomApiField::SaveButton { " ▸ [ Konfirmasi & Simpan ] " } else { "   [ Konfirmasi & Simpan ] " },
            save_style,
        ),
    ]));

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_session_picker(frame: &mut Frame, area: Rect, st: &SessionPickerState, active_id: &str, theme: &Theme) {
    let modal = centered_rect(76, 68, area);
    frame.render_widget(Clear, modal);
    let footer = if st.renaming.is_some() {
        " Ketik nama sesi baru · Enter simpan · Esc batal "
    } else {
        " Enter ganti sesi · n baru · r ubah nama · d hapus · Esc tutup "
    };
    let outer = Block::default()
        .title(Span::styled(" ◆ Kelola & Ganti Sesi ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(footer, Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(if st.renaming.is_some() { 3 } else { 0 })])
        .split(inner);

    let items: Vec<ListItem> = st
        .sessions
        .iter()
        .map(|s| {
            let active = if s.id == active_id { "● " } else { "  " };
            let tokens = crate::util::human_tokens(s.input_tokens + s.output_tokens);
            ListItem::new(Line::from(vec![
                Span::styled(active, Style::default().fg(theme.accent)),
                Span::styled(
                    format!("{:<30}", crate::util::truncate(&s.title, 30)),
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" {:>3} msg", s.message_count), Style::default().fg(theme.muted)),
                Span::styled(format!(" · {:>5} tok", tokens), Style::default().fg(theme.accent_dim)),
                Span::styled(format!(" · {}", crate::util::pretty_datetime(&s.updated_at)), Style::default().fg(theme.muted)),
            ]))
        })
        .collect();
    let mut ls = ListState::default();
    if !items.is_empty() {
        ls.select(Some(st.selected.min(items.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸");
    frame.render_stateful_widget(list, chunks[0], &mut ls);

    if let Some((_, buf)) = &st.renaming {
        let p = Paragraph::new(Line::from(vec![
            Span::styled(" Nama baru: ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(buf.clone(), Style::default().fg(theme.text)),
            Span::styled("▏", Style::default().fg(theme.accent)),
        ]))
        .style(Style::default().bg(theme.surface))
        .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(theme.accent)));
        frame.render_widget(p, chunks[1]);
    }
}

fn render_add_skill(frame: &mut Frame, area: Rect, st: &AddSkillState, tick: u64, theme: &Theme) {
    let modal = centered_rect(68, 34, area);
    frame.render_widget(Clear, modal);
    let outer = Block::default()
        .title(Span::styled(" ◆ Add Skill from URL ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(" Enter install · Esc cancel ", Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let mut lines = vec![
        Line::from(Span::styled(
            " Paste a GitHub repository URL or direct Markdown URL (e.g. https://github.com/org/skill):",
            Style::default().fg(theme.muted),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(" ▸ ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(st.url.clone(), Style::default().fg(theme.text)),
            Span::styled(if st.busy { "" } else { "▏" }, Style::default().fg(theme.accent)),
        ]),
        Line::from(""),
    ];
    if let Some((msg, is_err)) = &st.feedback {
        let prefix = if st.busy { format!(" {} ", spinner_frame(tick)) } else if *is_err { " ✕ ".into() } else { " ✓ ".into() };
        let color = if *is_err { theme.error } else { theme.accent };
        lines.push(Line::from(Span::styled(format!("{prefix}{msg}"), Style::default().fg(color))));
    } else {
        lines.push(Line::from(Span::styled(
            " Saved to ~/.primatha/skills/<name>.md — invoke anytime with @name",
            Style::default().fg(theme.muted),
        )));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_skills_manager(frame: &mut Frame, area: Rect, st: &SkillsManagerState, theme: &Theme) {
    let modal = centered_rect(82, 74, area);
    frame.render_widget(Clear, modal);
    let title = if let Some((slug, _)) = &st.editing {
        format!(" ◆ Edit Skill @{slug} (Ctrl-S save · Esc cancel) ")
    } else {
        " ◆ Installed Skills (invoke with @name) ".to_string()
    };
    let footer = if st.editing.is_some() {
        " Type to edit · Ctrl-S save · Esc cancel "
    } else {
        " a add from URL · e edit · d delete · Esc close "
    };
    let outer = Block::default()
        .title(Span::styled(title, Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(footer, Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    if let Some((_, buf)) = &st.editing {
        frame.render_widget(
            Paragraph::new(buf.as_str()).style(Style::default().fg(theme.text)).wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    if st.skills.is_empty() {
        frame.render_widget(
            Paragraph::new("\n  No custom skills installed yet.\n  Press 'a' (or Ctrl-P → Add Skill) to install one from GitHub or Markdown.\n  (Note: built-in Supermemory is always active automatically.)")
                .style(Style::default().fg(theme.muted))
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    let split = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(38), Constraint::Percentage(62)])
        .split(inner);

    let items: Vec<ListItem> = st
        .skills
        .iter()
        .map(|s| {
            ListItem::new(Line::from(vec![
                Span::styled(format!(" @{}", s.slug), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                Span::styled(format!("  {}", crate::util::truncate(&s.name, 22)), Style::default().fg(theme.muted)),
            ]))
        })
        .collect();
    let mut ls = ListState::default();
    ls.select(Some(st.selected.min(items.len() - 1)));
    let list = List::new(items)
        .block(Block::default().borders(Borders::RIGHT).border_style(Style::default().fg(theme.border)))
        .highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸");
    frame.render_stateful_widget(list, split[0], &mut ls);

    let preview = st.preview_content.as_deref().unwrap_or("(no preview)");
    frame.render_widget(
        Paragraph::new(preview).style(Style::default().fg(theme.text)).wrap(Wrap { trim: false }),
        split[1],
    );
}

fn render_git_menu(frame: &mut Frame, area: Rect, st: &GitMenuState, theme: &Theme) {
    let modal = centered_rect(50, 36, area);
    frame.render_widget(Clear, modal);
    let block = Block::default()
        .title(Span::styled(" ◆ Git Operations ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(" Enter run · Esc close ", Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));

    let items = [
        ("Status", "Show branch and working tree changes"),
        ("Diff", "Inspect staged and unstaged changes"),
        ("Commit", "Commit changes (supports AI-generated message)"),
        ("Log", "Show recent 25 commits"),
    ]
    .into_iter()
    .map(|(l, d)| {
        ListItem::new(Line::from(vec![
            Span::styled(format!(" {:<10}", l), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(d, Style::default().fg(theme.muted)),
        ]))
    })
    .collect::<Vec<_>>();
    let mut ls = ListState::default();
    ls.select(Some(st.selected.min(3)));
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸");
    frame.render_stateful_widget(list, modal, &mut ls);
}

fn render_git_commit(frame: &mut Frame, area: Rect, st: &GitCommitState, tick: u64, theme: &Theme) {
    let modal = centered_rect(66, 38, area);
    frame.render_widget(Clear, modal);
    let outer = Block::default()
        .title(Span::styled(" ◆ Git Commit ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(
            Line::from(Span::styled(" Ctrl-G AI message · Tab toggle stage-all · Enter commit · Esc cancel ", Style::default().fg(theme.muted)))
                .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let stage_lbl = if st.stage_all { "Stage all changes: ON" } else { "Stage all changes: OFF (staged only)" };
    let status_line = if st.generating {
        Line::from(Span::styled(
            format!(" {} Generating commit message from diff…", spinner_frame(tick)),
            Style::default().fg(theme.accent),
        ))
    } else {
        Line::from(Span::styled(format!(" {stage_lbl}   (press Ctrl-G to generate with AI)"), Style::default().fg(theme.muted)))
    };

    let lines = vec![
        status_line,
        Line::from(""),
        Line::from(vec![
            Span::styled(" ▸ ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(st.message.clone(), Style::default().fg(theme.text)),
            Span::styled("▏", Style::default().fg(theme.accent)),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_git_output(frame: &mut Frame, area: Rect, st: &GitOutputState, theme: &Theme) {
    let modal = centered_rect(84, 78, area);
    frame.render_widget(Clear, modal);
    let block = Block::default()
        .title(Span::styled(format!(" ◆ {} ", st.title), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(" ↑↓/PgUp/PgDn scroll · Esc close ", Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));

    let styled: Vec<Line> = st
        .body
        .lines()
        .map(|l| {
            let color = if l.starts_with('+') && !l.starts_with("+++") {
                theme.success
            } else if l.starts_with('-') && !l.starts_with("---") {
                theme.error
            } else if l.starts_with("@@") || l.starts_with("diff ") || l.starts_with('#') {
                theme.accent
            } else {
                theme.text
            };
            Line::from(Span::styled(l.to_string(), Style::default().fg(color)))
        })
        .collect();

    frame.render_widget(Paragraph::new(styled).block(block).scroll((st.scroll, 0)), modal);
}

fn render_help_modal(frame: &mut Frame, area: Rect, theme: &Theme) {
    let modal = centered_rect(70, 70, area);
    frame.render_widget(Clear, modal);
    let block = Block::default()
        .title(Span::styled(" ◆ Primatha Shortcuts & Commands ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(" Esc / Enter close ", Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));

    let rows = [
        ("Ctrl-P", "Open Command Palette (fuzzy search)"),
        ("Ctrl-B", "Fokus panel kiri (ganti/tambah/rename/hapus sesi)"),
        ("Alt+[ / Alt+]", "Ubah rasio layar kiri/kanan (default 30% / 70%)"),
        ("Enter", "Send message (or execute selected item)"),
        ("Shift+Enter / Ctrl-J", "Insert newline in input"),
        ("Tab", "Accept @skill or /command autocomplete"),
        ("Esc", "Interrupt streaming / close overlay"),
        ("Ctrl-T", "Cycle thinking level (low 8k → med 32k → high 64k)"),
        ("Ctrl-O", "Expand / collapse thinking blocks in transcript"),
        ("PgUp / PgDn", "Scroll output pane (End returns to live bottom)"),
        ("Y / N", "Confirm or decline [SHELL] / [GIT] agent actions"),
        ("Ctrl-C", "Interrupt / clear input / press twice to quit"),
        ("@<skill>", "Inject installed skill into system prompt"),
        ("/add-api /rename /git", "Slash shortcuts (/model /session /settings /clear)"),
    ];
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|(k, v)| {
            Line::from(vec![
                Span::styled(format!("  {:<22}", k), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                Span::styled(v, Style::default().fg(theme.text)),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), modal);
}
