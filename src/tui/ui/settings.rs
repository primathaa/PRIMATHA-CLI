//! Settings overlay with 4 tabs: API Keys, Memory (Supermemory), Integrations, Theme.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Tabs, Wrap};

use crate::agent::memory::MemoryEntry;
use crate::config::Config;
use crate::integrations::connectors::IntegrationKind;
use crate::tui::theme::Theme;
use crate::tui::ui::widgets::{centered_rect, wrap_and_pad_line};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    ApiKeys,
    Memory,
    Integrations,
    Theme,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 4] = [
        SettingsTab::ApiKeys,
        SettingsTab::Memory,
        SettingsTab::Integrations,
        SettingsTab::Theme,
    ];
    pub fn index(self) -> usize {
        match self {
            SettingsTab::ApiKeys => 0,
            SettingsTab::Memory => 1,
            SettingsTab::Integrations => 2,
            SettingsTab::Theme => 3,
        }
    }
    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }
    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsEditMode {
    None,
    /// Editing API key for provider name
    ProviderKey(String),
    /// Editing Base URL for provider name
    ProviderUrl(String),
    /// Filtering memory entries
    MemoryFilter,
    /// Adding a new memory entry
    MemoryAdd,
    /// Editing an existing memory entry by id
    MemoryEdit(String),
    /// Entering API token for an integration
    IntegrationToken(IntegrationKind),
}

#[derive(Debug, Clone)]
pub struct SettingsState {
    pub tab: SettingsTab,
    pub selected: usize,
    pub memory_filter: String,
    pub edit_mode: SettingsEditMode,
    pub edit_buffer: String,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            tab: SettingsTab::ApiKeys,
            selected: 0,
            memory_filter: String::new(),
            edit_mode: SettingsEditMode::None,
            edit_buffer: String::new(),
        }
    }
}

pub fn render_settings(
    frame: &mut Frame,
    area: Rect,
    state: &SettingsState,
    config: &Config,
    memories: &[MemoryEntry],
    theme: &Theme,
) {
    let modal = centered_rect(82, 78, area);
    frame.render_widget(Clear, modal);

    let outer = Block::default()
        .title(Span::styled(" ◆ Settings ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(
            Line::from(Span::styled(" Tab/←→ switch tab · Esc close ", Style::default().fg(theme.muted))).right_aligned(),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(4), Constraint::Length(3)])
        .split(inner);

    let titles = vec!["1 API Keys", "2 Memory", "3 Integrations", "4 Theme"];
    let tabs = Tabs::new(titles)
        .select(state.tab.index())
        .style(Style::default().fg(theme.muted).bg(theme.panel))
        .highlight_style(Style::default().fg(theme.accent).add_modifier(Modifier::BOLD | Modifier::UNDERLINED))
        .divider(" │ ");
    frame.render_widget(tabs, chunks[0]);

    match state.tab {
        SettingsTab::ApiKeys => render_api_keys(frame, chunks[1], state, config, theme),
        SettingsTab::Memory => render_memory(frame, chunks[1], state, memories, theme),
        SettingsTab::Integrations => render_integrations(frame, chunks[1], state, config, theme),
        SettingsTab::Theme => render_theme(frame, chunks[1], state, config, theme),
    }

    // Bottom bar: either active inline editor or keybinding hint.
    let footer = match &state.edit_mode {
        SettingsEditMode::None => {
            let hint = match state.tab {
                SettingsTab::ApiKeys => "a: tambah Custom API · Enter: edit key · u: edit URL · d: hapus key · x: hapus custom",
                SettingsTab::Memory => "a: add · e: edit · d: delete · /: filter  (builtin Supermemory — always active)",
                SettingsTab::Integrations => "Enter: paste API token · o: browser OAuth2 flow · d: disconnect",
                SettingsTab::Theme => "Enter/Space: ubah opsi (Theme, Tampilkan Thinking, Shell confirm, Memory, Mouse)",
            };
            Paragraph::new(Line::from(Span::styled(format!(" {hint}"), Style::default().fg(theme.muted))))
                .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(theme.border)))
        }
        mode => {
            let (prompt, masked) = match mode {
                SettingsEditMode::ProviderKey(p) => (format!("API key for {p}: "), true),
                SettingsEditMode::ProviderUrl(p) => (format!("Base URL for {p}: "), false),
                SettingsEditMode::MemoryFilter => ("Filter memory: ".into(), false),
                SettingsEditMode::MemoryAdd => ("New memory entry: ".into(), false),
                SettingsEditMode::MemoryEdit(_) => ("Edit memory entry: ".into(), false),
                SettingsEditMode::IntegrationToken(k) => (format!("{} token ({}): ", k.label(), k.token_hint()), true),
                SettingsEditMode::None => (String::new(), false),
            };
            let shown = if masked && state.edit_buffer.len() > 8 {
                let tail: String = state.edit_buffer.chars().rev().take(4).collect::<String>().chars().rev().collect();
                format!("{}{}", "•".repeat(state.edit_buffer.len().saturating_sub(4).min(24)), tail)
            } else {
                state.edit_buffer.clone()
            };
            Paragraph::new(Line::from(vec![
                Span::styled(format!(" {prompt}"), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
                Span::styled(shown, Style::default().fg(theme.text)),
                Span::styled("▏", Style::default().fg(theme.accent)),
                Span::styled("  (Enter save · Esc cancel)", Style::default().fg(theme.muted)),
            ]))
            .style(Style::default().bg(theme.surface))
            .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(theme.accent)))
        }
    };
    frame.render_widget(footer, chunks[2]);
}

fn render_api_keys(frame: &mut Frame, area: Rect, state: &SettingsState, config: &Config, theme: &Theme) {
    let providers: Vec<_> = config.providers.iter().collect();
    let rows: Vec<Row> = providers
        .iter()
        .map(|(name, pc)| {
            let status = match pc.key_source() {
                "config" => {
                    let k = pc.api_key.as_deref().unwrap_or("");
                    let tail: String = k.chars().rev().take(4).collect::<String>().chars().rev().collect();
                    Span::styled(format!("✓ config (•••{tail})"), Style::default().fg(theme.success))
                }
                "env" => Span::styled(
                    format!("✓ env ({})", pc.kind.key_env_var().unwrap_or("ENV")),
                    Style::default().fg(theme.success),
                ),
                _ if !pc.kind.needs_key() => Span::styled("local / optional", Style::default().fg(theme.muted)),
                _ => Span::styled("✕ not set", Style::default().fg(theme.warning)),
            };
            Row::new(vec![
                Cell::from(Span::styled((*name).clone(), Style::default().fg(theme.text).add_modifier(Modifier::BOLD))),
                Cell::from(Span::styled(pc.kind.label(), Style::default().fg(theme.muted))),
                Cell::from(status),
                Cell::from(Span::styled(crate::util::truncate(&pc.base_url(), 36), Style::default().fg(theme.muted))),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [Constraint::Length(14), Constraint::Length(18), Constraint::Length(24), Constraint::Min(20)],
    )
    .header(
        Row::new(["Provider", "Type", "Key Status", "Endpoint"])
            .style(Style::default().fg(theme.accent).add_modifier(Modifier::BOLD))
            .bottom_margin(1),
    )
    .row_highlight_style(Style::default().bg(theme.selection_bg))
    .highlight_symbol("▸ ");

    let mut ts = TableState::default();
    if !providers.is_empty() {
        ts.select(Some(state.selected.min(providers.len() - 1)));
    }
    frame.render_stateful_widget(table, area, &mut ts);
}

fn render_memory(frame: &mut Frame, area: Rect, state: &SettingsState, memories: &[MemoryEntry], theme: &Theme) {
    let q = state.memory_filter.to_ascii_lowercase();
    let filtered: Vec<&MemoryEntry> = memories
        .iter()
        .rev()
        .filter(|e| q.is_empty() || e.content.to_ascii_lowercase().contains(&q) || e.source.to_ascii_lowercase().contains(&q))
        .collect();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(area);

    let header_line = Line::from(vec![
        Span::styled(
            format!(" Supermemory: {} entries ", memories.len()),
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ),
        if !state.memory_filter.is_empty() {
            Span::styled(format!("· filter: \"{}\"", state.memory_filter), Style::default().fg(theme.warning))
        } else {
            Span::styled("· ~/.primatha/memory.json (always active)", Style::default().fg(theme.muted))
        },
    ]);
    frame.render_widget(Paragraph::new(header_line), chunks[0]);

    if filtered.is_empty() {
        let msg = if memories.is_empty() {
            "  No memory entries yet. Primatha automatically remembers key facts from your conversations, or press 'a' to add one."
        } else {
            "  No entries match your filter."
        };
        frame.render_widget(
            Paragraph::new(msg).style(Style::default().fg(theme.muted)).wrap(Wrap { trim: true }),
            chunks[1],
        );
        return;
    }

    let rows: Vec<Row> = filtered
        .iter()
        .map(|e| {
            Row::new(vec![
                Cell::from(Span::styled(crate::util::pretty_time(&e.timestamp), Style::default().fg(theme.muted))),
                Cell::from(Span::styled(crate::util::truncate(&e.content, 64), Style::default().fg(theme.text))),
                Cell::from(Span::styled(crate::util::truncate(&e.source, 18), Style::default().fg(theme.accent_dim))),
            ])
        })
        .collect();

    let table = Table::new(rows, [Constraint::Length(13), Constraint::Min(28), Constraint::Length(18)])
        .header(
            Row::new(["Timestamp", "Content", "Source"])
                .style(Style::default().fg(theme.accent).add_modifier(Modifier::BOLD))
                .bottom_margin(1),
        )
        .row_highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸ ");

    let mut ts = TableState::default();
    ts.select(Some(state.selected.min(filtered.len() - 1)));
    frame.render_stateful_widget(table, chunks[1], &mut ts);
}

fn render_integrations(frame: &mut Frame, area: Rect, state: &SettingsState, config: &Config, theme: &Theme) {
    let rows: Vec<Row> = IntegrationKind::ALL
        .iter()
        .map(|kind| {
            let ic = config.integrations.get(kind.id());
            let connected = ic.and_then(|c| c.token.as_ref()).is_some_and(|t| !t.is_empty());
            let acct = ic.and_then(|c| c.account.as_deref()).unwrap_or("");
            let status = if connected {
                Span::styled(format!("✓ connected ({acct})"), Style::default().fg(theme.success))
            } else {
                Span::styled("○ disconnected", Style::default().fg(theme.muted))
            };
            let oauth_ready = ic
                .map(|c| c.client_id.as_ref().is_some_and(|s| !s.is_empty()))
                .unwrap_or(false);
            let method = if oauth_ready { "OAuth2 / Token" } else { "API Token" };
            Row::new(vec![
                Cell::from(Span::styled(kind.label(), Style::default().fg(theme.text).add_modifier(Modifier::BOLD))),
                Cell::from(status),
                Cell::from(Span::styled(method, Style::default().fg(theme.muted))),
            ])
        })
        .collect();

    let table = Table::new(rows, [Constraint::Length(14), Constraint::Min(28), Constraint::Length(16)])
        .header(
            Row::new(["Service", "Status", "Auth"])
                .style(Style::default().fg(theme.accent).add_modifier(Modifier::BOLD))
                .bottom_margin(1),
        )
        .row_highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸ ");

    let mut ts = TableState::default();
    ts.select(Some(state.selected.min(IntegrationKind::ALL.len() - 1)));
    frame.render_stateful_widget(table, area, &mut ts);
}

fn render_theme(frame: &mut Frame, area: Rect, state: &SettingsState, config: &Config, theme: &Theme) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(7), Constraint::Min(5)])
        .split(area);

    let items = vec![
        ListItem::new(Line::from(vec![
            Span::styled(" Color Theme              : ", Style::default().fg(theme.muted)),
            Span::styled(config.defaults.theme.to_uppercase(), Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled("   (dark / light)", Style::default().fg(theme.muted)),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Tampilkan AI Thinking    : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.defaults.show_thinking { "ON" } else { "OFF" },
                Style::default()
                    .fg(if config.defaults.show_thinking { theme.success } else { theme.warning })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("   (default: ON — tampilkan proses berpikir AI)", Style::default().fg(theme.muted)),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Confirm Shell Commands   : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.agent.confirm_shell { "ON" } else { "OFF" },
                Style::default().fg(if config.agent.confirm_shell { theme.success } else { theme.warning }).add_modifier(Modifier::BOLD),
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Supermemory Auto-Extract : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.memory.auto_extract { "ON" } else { "OFF" },
                Style::default().fg(if config.memory.auto_extract { theme.success } else { theme.muted }).add_modifier(Modifier::BOLD),
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Mouse & Drag Divider     : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.ui.mouse { "ON" } else { "OFF" },
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   (berlaku setelah restart)", Style::default().fg(theme.muted)),
        ])),
    ];
    let mut ls = ListState::default();
    ls.select(Some(state.selected.min(4)));
    let list = List::new(items)
        .highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸ ");
    frame.render_stateful_widget(list, chunks[0], &mut ls);

    // Live full-width chat bubble & palette preview block
    let pw = chunks[1].width.saturating_sub(2).max(1) as usize;
    let mut preview_lines = Vec::new();
    preview_lines.extend(wrap_and_pad_line(
        Line::from(vec![
            Span::styled(" ▎ ", Style::default().fg(theme.accent).bg(theme.user_bg).add_modifier(Modifier::BOLD)),
            Span::styled("You: ", Style::default().fg(theme.accent).bg(theme.user_bg).add_modifier(Modifier::BOLD)),
            Span::styled("Contoh bubble chat User (background full lebar)", Style::default().fg(theme.user_fg).bg(theme.user_bg)),
        ]),
        pw,
        theme.user_bg,
        None,
    ));
    preview_lines.push(Line::from(""));
    preview_lines.extend(wrap_and_pad_line(
        Line::from(vec![
            Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.thinking_bg)),
            Span::styled(
                "▸ Thinking: Menganalisis permintaan user…",
                Style::default().fg(theme.thinking_fg).bg(theme.thinking_bg).add_modifier(Modifier::ITALIC),
            ),
        ]),
        pw,
        theme.thinking_bg,
        None,
    ));
    preview_lines.extend(wrap_and_pad_line(
        Line::from(vec![
            Span::styled(" ▎ ", Style::default().fg(theme.accent_dim).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
            Span::styled("◆ Primatha: ", Style::default().fg(theme.accent).bg(theme.ai_bg).add_modifier(Modifier::BOLD)),
            Span::styled("Contoh bubble chat AI (background full lebar)", Style::default().fg(theme.text).bg(theme.ai_bg)),
        ]),
        pw,
        theme.ai_bg,
        None,
    ));

    let preview = Paragraph::new(preview_lines).block(
        Block::default()
            .title(Span::styled(" Preview Chat Background (Full Width) ", Style::default().fg(theme.muted)))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.bg)),
    );
    frame.render_widget(preview, chunks[1]);
}
