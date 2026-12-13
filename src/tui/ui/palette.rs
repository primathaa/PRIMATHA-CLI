//! Ctrl-P Command Palette overlay with fuzzy search (`fuzzy-matcher`).

use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph};

use crate::tui::theme::Theme;
use crate::tui::ui::widgets::centered_rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteAction {
    SwitchModel,
    AddCustomApi,
    SwitchSession,
    NewSession,
    RenameSession,
    CopyLastResponse,
    CopyAllChat,
    ToggleSidebar,
    OpenSettings,
    ConnectIntegration,
    ToggleThinkingVisibility,
    CycleThinkingLevel,
    AddSkill,
    ManageSkills,
    GitMenu,
    CheckUpdate,
    ClearContext,
    ShowHelp,
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub action: PaletteAction,
    pub label: String,
    pub hint: String,
    pub shortcut: &'static str,
}

#[derive(Debug, Clone, Default)]
pub struct PaletteState {
    pub query: String,
    pub selected: usize,
}

impl PaletteState {
    pub fn items(show_thinking: bool, thinking_level: &str) -> Vec<PaletteEntry> {
        vec![
            PaletteEntry {
                action: PaletteAction::SwitchModel,
                label: "Switch Model".into(),
                hint: "Choose provider, model & thinking level".into(),
                shortcut: "/model",
            },
            PaletteEntry {
                action: PaletteAction::AddCustomApi,
                label: "Add Custom API".into(),
                hint: "Form lengkap: Nama, URL, API Key, Test & Konfirmasi".into(),
                shortcut: "/add-api",
            },
            PaletteEntry {
                action: PaletteAction::SwitchSession,
                label: "Switch Session".into(),
                hint: "Ganti, tambah, ubah nama, atau hapus sesi".into(),
                shortcut: "/session",
            },
            PaletteEntry {
                action: PaletteAction::NewSession,
                label: "New Session".into(),
                hint: "Buat sesi baru (bawa ringkasan + memory)".into(),
                shortcut: "/new",
            },
            PaletteEntry {
                action: PaletteAction::RenameSession,
                label: "Rename Session".into(),
                hint: "Ubah nama sesi aktif".into(),
                shortcut: "/rename",
            },
            PaletteEntry {
                action: PaletteAction::CopyLastResponse,
                label: "Copy Last AI Response".into(),
                hint: "Salin balasan AI terakhir ke clipboard".into(),
                shortcut: "/copy",
            },
            PaletteEntry {
                action: PaletteAction::CopyAllChat,
                label: "Copy Entire Chat".into(),
                hint: "Salin seluruh chat sesi ini (tanpa sidebar)".into(),
                shortcut: "/copy all",
            },
            PaletteEntry {
                action: PaletteAction::ToggleSidebar,
                label: "Toggle Session Sidebar".into(),
                hint: "Tampilkan atau sembunyikan panel sesi kiri".into(),
                shortcut: "/sidebar",
            },
            PaletteEntry {
                action: PaletteAction::OpenSettings,
                label: "Open Settings & Panduan".into(),
                hint: "API Keys, Memory, Integrations, Tampilan, Panduan".into(),
                shortcut: "/settings",
            },
            PaletteEntry {
                action: PaletteAction::ConnectIntegration,
                label: "Connect Integration".into(),
                hint: "GitHub, Linear, Notion (OAuth or API key)".into(),
                shortcut: "/connect",
            },
            PaletteEntry {
                action: PaletteAction::ToggleThinkingVisibility,
                label: if show_thinking { "Hide Thinking".into() } else { "Show Thinking".into() },
                hint: "Toggle AI reasoning visibility".into(),
                shortcut: "/thinking",
            },
            PaletteEntry {
                action: PaletteAction::CycleThinkingLevel,
                label: format!("Cycle Thinking Level (now: {thinking_level})"),
                hint: "low (8k) → medium (32k) → high (64k + reasoning)".into(),
                shortcut: "Ctrl-T",
            },
            PaletteEntry {
                action: PaletteAction::AddSkill,
                label: "Add Skill".into(),
                hint: "Install skill from GitHub repo or Markdown URL".into(),
                shortcut: "/add-skill",
            },
            PaletteEntry {
                action: PaletteAction::ManageSkills,
                label: "Skills".into(),
                hint: "View, edit, or delete installed @skills".into(),
                shortcut: "/skills",
            },
            PaletteEntry {
                action: PaletteAction::GitMenu,
                label: "Git".into(),
                hint: "Status, diff, AI-generated commit, log".into(),
                shortcut: "/git",
            },
            PaletteEntry {
                action: PaletteAction::CheckUpdate,
                label: "Update Primatha".into(),
                hint: "Cek & install versi terbaru dari GitHub".into(),
                shortcut: "/update",
            },
            PaletteEntry {
                action: PaletteAction::ClearContext,
                label: "Clear Context".into(),
                hint: "Bersihkan pesan di sesi aktif".into(),
                shortcut: "/clear",
            },
            PaletteEntry {
                action: PaletteAction::ShowHelp,
                label: "Panduan Penggunaan".into(),
                hint: "Buka tab Panduan lengkap di Pengaturan".into(),
                shortcut: "/guide",
            },
        ]
    }

    pub fn filtered(&self, show_thinking: bool, thinking_level: &str) -> Vec<PaletteEntry> {
        let all = Self::items(show_thinking, thinking_level);
        let q = self.query.trim();
        if q.is_empty() {
            return all;
        }
        let matcher = SkimMatcherV2::default();
        let mut scored: Vec<(i64, PaletteEntry)> = all
            .into_iter()
            .filter_map(|item| {
                let hay = format!("{} {} {}", item.label, item.hint, item.shortcut);
                matcher.fuzzy_match(&hay, q).map(|s| (s, item))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        scored.into_iter().map(|(_, e)| e).collect()
    }
}

pub fn render_palette(frame: &mut Frame, area: Rect, state: &PaletteState, show_thinking: bool, thinking_level: &str, theme: &Theme) {
    let modal = centered_rect(64, 62, area);
    frame.render_widget(Clear, modal);

    let outer = Block::default()
        .title(Span::styled(" ◆ Command Palette ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(" ↑↓ select · Enter run · Esc close ", Style::default().fg(theme.muted))).right_aligned())
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border_focus))
        .style(Style::default().bg(theme.panel).fg(theme.text));
    let inner = outer.inner(modal);
    frame.render_widget(outer, modal);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(inner);

    let search = Paragraph::new(Line::from(vec![
        Span::styled(" ▸ ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
        if state.query.is_empty() {
            Span::styled("Type to filter commands…", Style::default().fg(theme.muted))
        } else {
            Span::styled(state.query.clone(), Style::default().fg(theme.text))
        },
    ]))
    .style(Style::default().bg(theme.surface));
    frame.render_widget(search, chunks[0]);

    let items = state.filtered(show_thinking, thinking_level);
    let selected = state.selected.min(items.len().saturating_sub(1));
    let list_items: Vec<ListItem> = if items.is_empty() {
        vec![ListItem::new(Line::from(Span::styled("  No matching commands", Style::default().fg(theme.muted))))]
    } else {
        items
            .iter()
            .map(|e| {
                ListItem::new(Line::from(vec![
                    Span::styled(format!(" {:<32}", e.label), Style::default().fg(theme.text).add_modifier(Modifier::BOLD)),
                    Span::styled(format!(" {:<34}", crate::util::truncate(&e.hint, 34)), Style::default().fg(theme.muted)),
                    Span::styled(format!(" {}", e.shortcut), Style::default().fg(theme.accent_dim)),
                ]))
            })
            .collect()
    };

    let mut list_state = ListState::default();
    if !items.is_empty() {
        list_state.select(Some(selected));
    }
    let list = List::new(list_items)
        .style(Style::default().bg(theme.panel))
        .highlight_style(Style::default().bg(theme.selection_bg).fg(theme.accent))
        .highlight_symbol("▸");
    frame.render_stateful_widget(list, chunks[1], &mut list_state);
}
