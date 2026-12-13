//! Settings overlay with 5 tabs: API Keys, Memory (Supermemory), Integrations, Tampilan, Panduan.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState, Tabs, Wrap,
};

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
    Guide,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 5] = [
        SettingsTab::ApiKeys,
        SettingsTab::Memory,
        SettingsTab::Integrations,
        SettingsTab::Theme,
        SettingsTab::Guide,
    ];
    pub fn index(self) -> usize {
        match self {
            SettingsTab::ApiKeys => 0,
            SettingsTab::Memory => 1,
            SettingsTab::Integrations => 2,
            SettingsTab::Theme => 3,
            SettingsTab::Guide => 4,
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
    pub guide_scroll: u16,
    pub memory_filter: String,
    pub edit_mode: SettingsEditMode,
    pub edit_buffer: String,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            tab: SettingsTab::ApiKeys,
            selected: 0,
            guide_scroll: 0,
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
    let modal = centered_rect(84, 82, area);
    frame.render_widget(Clear, modal);

    let outer = Block::default()
        .title(Span::styled(" ◆ Pengaturan ", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(
            Line::from(Span::styled(" Tab/←→ pindah menu · Esc tutup ", Style::default().fg(theme.muted))).right_aligned(),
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

    let titles = vec!["1 API Keys", "2 Memory", "3 Integrations", "4 Tampilan", "5 Panduan"];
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
        SettingsTab::Guide => render_guide(frame, chunks[1], state.guide_scroll, theme),
    }

    let footer = match &state.edit_mode {
        SettingsEditMode::None => {
            let hint = match state.tab {
                SettingsTab::ApiKeys => "a: tambah Custom API · Enter: edit key · u: edit URL · d: hapus key · x: hapus custom",
                SettingsTab::Memory => "a: tambah · e: ubah · d: hapus · /: filter  (Supermemory aktif otomatis)",
                SettingsTab::Integrations => "Enter: isi API token · o: browser OAuth2 · d: putuskan",
                SettingsTab::Theme => "Enter/Space: ubah pengaturan tampilan yang dipilih",
                SettingsTab::Guide => "↑↓ / PgUp / PgDn: gulir panduan penggunaan Primatha",
            };
            Paragraph::new(Line::from(Span::styled(format!(" {hint}"), Style::default().fg(theme.muted))))
                .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(theme.border)))
        }
        mode => {
            let (prompt, masked) = match mode {
                SettingsEditMode::ProviderKey(p) => (format!("API key untuk {p}: "), true),
                SettingsEditMode::ProviderUrl(p) => (format!("Base URL untuk {p}: "), false),
                SettingsEditMode::MemoryFilter => ("Filter memory: ".into(), false),
                SettingsEditMode::MemoryAdd => ("Entri memory baru: ".into(), false),
                SettingsEditMode::MemoryEdit(_) => ("Ubah memory: ".into(), false),
                SettingsEditMode::IntegrationToken(k) => (format!("Token {} ({}): ", k.label(), k.token_hint()), true),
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
                Span::styled("  (Enter simpan · Esc batal)", Style::default().fg(theme.muted)),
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
                _ if !pc.kind.needs_key() => Span::styled("lokal / opsional", Style::default().fg(theme.muted)),
                _ => Span::styled("✕ belum diisi", Style::default().fg(theme.warning)),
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
        Row::new(["Provider", "Tipe", "Status Key", "Endpoint"])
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
            format!(" Supermemory: {} catatan ", memories.len()),
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ),
        if !state.memory_filter.is_empty() {
            Span::styled(format!("· filter: \"{}\"", state.memory_filter), Style::default().fg(theme.warning))
        } else {
            Span::styled("· ~/.primatha/memory.json", Style::default().fg(theme.muted))
        },
    ]);
    frame.render_widget(Paragraph::new(header_line), chunks[0]);

    if filtered.is_empty() {
        let msg = if memories.is_empty() {
            "  Belum ada catatan memori. Primatha otomatis mencatat poin penting dari percakapan, atau tekan 'a' untuk menambah."
        } else {
            "  Tidak ada catatan yang cocok dengan filter."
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
            Row::new(["Waktu", "Catatan", "Sumber"])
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
                Span::styled(format!("✓ terhubung ({acct})"), Style::default().fg(theme.success))
            } else {
                Span::styled("○ belum terhubung", Style::default().fg(theme.muted))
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
            Row::new(["Layanan", "Status", "Metode"])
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
        .constraints([Constraint::Length(8), Constraint::Min(5)])
        .split(area);

    let items = vec![
        ListItem::new(Line::from(vec![
            Span::styled(" Tema Warna               : ", Style::default().fg(theme.muted)),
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
            Span::styled("   (proses berpikir AI di ruang chat)", Style::default().fg(theme.muted)),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Panel Sesi Kiri          : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.ui.sidebar_visible { "TAMPIL" } else { "SEMBUNYI" },
                Style::default()
                    .fg(if config.ui.sidebar_visible { theme.success } else { theme.muted })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("   (lebar {}% / chat {}%)", config.ui.sidebar_percent, 100 - config.ui.sidebar_percent), Style::default().fg(theme.muted)),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Konfirmasi Perintah Shell: ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.agent.confirm_shell { "ON" } else { "OFF" },
                Style::default().fg(if config.agent.confirm_shell { theme.success } else { theme.warning }).add_modifier(Modifier::BOLD),
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Supermemory Auto-Catat   : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.memory.auto_extract { "ON" } else { "OFF" },
                Style::default().fg(if config.memory.auto_extract { theme.success } else { theme.muted }).add_modifier(Modifier::BOLD),
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::styled(" Interaksi Mouse          : ", Style::default().fg(theme.muted)),
            Span::styled(
                if config.ui.mouse { "ON" } else { "OFF" },
                Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   (drag copy chat, scroll & geser batas panel)", Style::default().fg(theme.muted)),
        ])),
    ];
    let mut ls = ListState::default();
    ls.select(Some(state.selected.min(5)));
    let list = List::new(items)
        .highlight_style(Style::default().bg(theme.selection_bg))
        .highlight_symbol("▸ ");
    frame.render_stateful_widget(list, chunks[0], &mut ls);

    let pw = chunks[1].width.saturating_sub(2).max(1) as usize;
    let mut preview_lines = Vec::new();
    preview_lines.extend(wrap_and_pad_line(
        Line::from(vec![
            Span::styled(" ▎ ", Style::default().fg(theme.accent).bg(theme.user_bg).add_modifier(Modifier::BOLD)),
            Span::styled("You: ", Style::default().fg(theme.accent).bg(theme.user_bg).add_modifier(Modifier::BOLD)),
            Span::styled("Contoh pesan User dengan warna latar penuh", Style::default().fg(theme.user_fg).bg(theme.user_bg)),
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
                "▸ Thinking: Merancang arsitektur komponen…",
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
            Span::styled("Contoh balasan AI dengan warna latar tersendiri", Style::default().fg(theme.text).bg(theme.ai_bg)),
        ]),
        pw,
        theme.ai_bg,
        None,
    ));

    let preview = Paragraph::new(preview_lines).block(
        Block::default()
            .title(Span::styled(" Pratinjau Ruang Chat ", Style::default().fg(theme.muted)))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.border))
            .style(Style::default().bg(theme.bg)),
    );
    frame.render_widget(preview, chunks[1]);
}

fn render_guide(frame: &mut Frame, area: Rect, scroll: u16, theme: &Theme) {
    let section = |title: &'static str| -> Line<'static> {
        Line::from(Span::styled(
            format!("  {title}"),
            Style::default().fg(theme.accent).add_modifier(Modifier::BOLD),
        ))
    };
    let item = |cmd: &'static str, desc: &'static str| -> Line<'static> {
        Line::from(vec![
            Span::styled(format!("    {:<22}", cmd), Style::default().fg(theme.text).add_modifier(Modifier::BOLD)),
            Span::styled(desc, Style::default().fg(theme.muted)),
        ])
    };

    let lines = vec![
        Line::from(""),
        section("1. Percakapan & Navigasi Utama"),
        item("Enter", "Kirim pesan ke Primatha"),
        item("Shift+Enter / Ctrl-J", "Buat baris baru di kotak pesan"),
        item("Ctrl-P", "Buka Command Palette (semua fitur dalam satu menu pencarian)"),
        item("/settings", "Buka Pengaturan (API Keys, Memory, Integrations, Tampilan, Panduan)"),
        item("Esc", "Hentikan streaming AI yang sedang berjalan / tutup jendela menu"),
        item("PgUp / PgDn", "Gulir riwayat chat ke atas atau bawah"),
        item("Ctrl-C (2x)", "Bersihkan input atau tekan dua kali untuk keluar (/quit)"),
        Line::from(""),
        section("2. Menyalin (Copy) Teks Chat Tanpa Ikut Panel Sesi"),
        item("Drag Mouse di Chat", "Tahan & tarik mouse di area chat kanan → otomatis salin teks chat saja"),
        item("/copy  (atau Ctrl-Y)", "Salin balasan AI terakhir ke clipboard secara utuh"),
        item("/copy all", "Salin seluruh percakapan sesi ini ke clipboard (tanpa teks panel kiri)"),
        item("/sidebar  (Alt-B)", "Sembunyikan/tampilkan panel sesi kiri agar ruang chat 100% layar penuh"),
        Line::from(""),
        section("3. Manajemen Sesi & Ukuran Layar"),
        item("Klik Kiri / Ctrl-B", "Pindahkan fokus ke panel Sesi di sebelah kiri"),
        item("Enter (di Sesi)", "Pindah ke sesi yang dipilih"),
        item("n  (atau /new)", "Buat sesi percakapan baru"),
        item("r  (atau /rename)", "Ubah nama sesi aktif (/rename Nama Baru)"),
        item("d", "Hapus sesi yang dipilih"),
        item("Drag Garis Tengah", "Tarik batas antara panel kiri & kanan dengan mouse untuk ubah lebar"),
        item("Alt-[ / Alt-]", "Kecilkan / besarkan lebar panel kiri (Alt-0 untuk reset ke 30% / 70%)"),
        Line::from(""),
        section("4. Model, Custom API & Thinking"),
        item("/model", "Ganti provider, model AI, dan tingkat berpikir (low / medium / high)"),
        item("/add-api", "Buka form lengkap Tambah Custom API (Nama, URL, Key, Test API, Simpan)"),
        item("Ctrl-T", "Ubah cepat tingkat thinking: low (8k) → medium (32k) → high (64k)"),
        item("Ctrl-O", "Ringkas atau bentangkan detail proses berpikir AI di riwayat chat"),
        item("Tab 4 Tampilan", "Aktifkan atau nonaktifkan tampilan Thinking AI secara permanen"),
        Line::from(""),
        section("5. Skill, Git & Pembaruan Sistem (/update)"),
        item("@nama_skill + Tab", "Gunakan skill spesifik (desain & arsitektur inti sudah aktif otomatis)"),
        item("/skills & /add-skill", "Lihat daftar skill terpasang atau tambah skill baru dari URL GitHub"),
        item("/git", "Cek status, diff, riwayat log, atau buat commit dengan pesan AI (Ctrl-G)"),
        item("/update", "Unduh & pasang pembaruan terbaru prmth langsung dari GitHub"),
        Line::from(""),
    ];

    let para = Paragraph::new(lines)
        .scroll((scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(para, area);
}
