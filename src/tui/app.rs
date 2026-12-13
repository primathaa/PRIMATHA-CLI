//! TUI Application state machine: manages transcript, streaming, overlays, skills, memory,
//! sessions, git actions, toasts, and async channels.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::agent::r#loop::{AgentEvent, TurnContext, run_agent_turn};
use crate::agent::memory::MemoryStore;
use crate::agent::provider::{Message, ModelChoice, Role, Usage, build_provider};
use crate::agent::providers::openai::{ApiTestResult, test_custom_api};
use crate::agent::skills::SkillManager;
use crate::agent::thinking::ThinkingState;
use crate::agent::tools::ActionBadgeKind;
use crate::cli::args::Args;
use crate::config::{Config, Paths, ProviderConfig, ProviderKind, ThinkingLevel};
use crate::git::ops as git_ops;
use crate::integrations::connectors::{self, IntegrationKind};
use crate::session::{SessionManager, SessionMeta, SkillRecord, Store};
use crate::tui::theme::Theme;
use crate::tui::ui::palette::{PaletteAction, PaletteState};
use crate::tui::ui::settings::{SettingsEditMode, SettingsState, SettingsTab};
use crate::tui::ui::widgets::{Toast, ToastKind};
use crate::updater::{self, UpdateInfo};

/// Display items in the transcript pane.
#[derive(Debug, Clone)]
pub enum TranscriptItem {
    User { text: String, skills: Vec<String> },
    Assistant { text: String, thinking: Option<String> },
    Badge { kind: ActionBadgeKind, summary: String, output_preview: Option<String>, is_error: bool },
    Notice { text: String, is_error: bool },
}

/// Pending confirmation prompt from the agent loop (e.g. `[SHELL] $ npm install`).
pub struct PendingConfirm {
    pub badge_kind: ActionBadgeKind,
    pub summary: String,
    pub detail: String,
    pub reply: oneshot::Sender<bool>,
}

/// Async results from non-agent background tasks (skill install, OAuth, AI commit, memory).
pub enum BgEvent {
    SkillInstalled(Result<SkillRecord, String>),
    CustomApiTested(ApiTestResult),
    IntegrationVerified { kind: IntegrationKind, token: String, result: Result<String, String> },
    IntegrationOAuth { kind: IntegrationKind, result: Result<(String, String), String> },
    CommitMessageGenerated(Result<String, String>),
    MemoryExtracted { count: usize, summarized: bool },
    SessionSummarized(String),
    UpdateChecked(Option<UpdateInfo>),
    UpdateFinished(Result<String, String>),
}

/// Mouse line-range selection strictly inside the Chat pane (never touches Sidebar).
#[derive(Debug, Clone, Copy)]
pub struct ChatSelection {
    pub anchor_line: usize,
    pub head_line: usize,
    pub dragging: bool,
}

impl ChatSelection {
    pub fn range(self) -> (usize, usize) {
        if self.anchor_line <= self.head_line {
            (self.anchor_line, self.head_line)
        } else {
            (self.head_line, self.anchor_line)
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModelPickerState {
    pub entries: Vec<(String, String)>, // (provider, model)
    pub selected: usize,
    pub custom_input: Option<String>,
    pub thinking: ThinkingLevel,
}

#[derive(Debug, Clone)]
pub struct SessionPickerState {
    pub sessions: Vec<SessionMeta>,
    pub selected: usize,
    /// Inline rename: `(session_id, buffer)`
    pub renaming: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct AddSkillState {
    pub url: String,
    pub busy: bool,
    pub feedback: Option<(String, bool)>, // (message, is_error)
}

#[derive(Debug, Clone)]
pub struct SkillsManagerState {
    pub skills: Vec<SkillRecord>,
    pub selected: usize,
    /// When editing a skill inline: (slug, content_lines, cursor_line)
    pub preview_content: Option<String>,
    pub editing: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct GitMenuState {
    pub selected: usize,
}

#[derive(Debug, Clone)]
pub struct GitCommitState {
    pub message: String,
    pub generating: bool,
    pub stage_all: bool,
}

#[derive(Debug, Clone)]
pub struct GitOutputState {
    pub title: String,
    pub body: String,
    pub scroll: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Chat,
    Sidebar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomApiField {
    Name,
    BaseUrl,
    ApiKey,
    DefaultModel,
    SetActive,
    TestButton,
    SaveButton,
}

impl CustomApiField {
    pub const ALL: [CustomApiField; 7] = [
        CustomApiField::Name,
        CustomApiField::BaseUrl,
        CustomApiField::ApiKey,
        CustomApiField::DefaultModel,
        CustomApiField::SetActive,
        CustomApiField::TestButton,
        CustomApiField::SaveButton,
    ];

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let i = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone)]
pub struct AddCustomApiState {
    pub focus: CustomApiField,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub default_model: String,
    pub set_active: bool,
    pub testing: bool,
    pub test_result: Option<ApiTestResult>,
    pub validation_error: Option<String>,
    /// Return to Settings API Keys tab after closing if opened from there.
    pub return_to_settings: bool,
}

impl AddCustomApiState {
    pub fn new(return_to_settings: bool) -> Self {
        Self {
            focus: CustomApiField::Name,
            name: String::new(),
            base_url: String::new(),
            api_key: String::new(),
            default_model: String::new(),
            set_active: true,
            testing: false,
            test_result: None,
            validation_error: None,
            return_to_settings,
        }
    }

    pub fn slug(&self) -> String {
        crate::util::slugify(&self.name)
    }
}

pub enum Overlay {
    None,
    Palette(PaletteState),
    ModelPicker(ModelPickerState),
    AddCustomApi(AddCustomApiState),
    SessionPicker(SessionPickerState),
    Settings(SettingsState),
    AddSkill(AddSkillState),
    SkillsManager(SkillsManagerState),
    GitMenu(GitMenuState),
    GitCommit(GitCommitState),
    GitOutput(GitOutputState),
}

/// Active autocomplete candidate for `@skill` or `/command`.
#[derive(Debug, Clone)]
pub struct CompletionItem {
    pub trigger: char,
    pub insert: String,
    pub description: String,
}

pub struct App {
    pub paths: Paths,
    pub workdir: PathBuf,
    pub config: Config,
    pub theme: Theme,
    pub store: Arc<Store>,
    pub session: SessionManager,
    pub skills: SkillManager,
    pub memory: MemoryStore,

    pub provider_name: String,
    pub model_name: String,
    pub thinking: ThinkingState,

    pub transcript: Vec<TranscriptItem>,
    pub scroll: u16,
    pub auto_scroll: bool,

    // Split layout (default 30% left sidebar / 70% right chat) & sidebar session controls
    pub focus: FocusPane,
    pub sidebar_percent: u16,
    pub sidebar_visible: bool,
    pub sidebar_sessions: Vec<SessionMeta>,
    pub sidebar_selected: usize,
    pub sidebar_renaming: Option<(String, String)>,
    pub last_area_width: u16,
    pub dragging_divider: bool,

    // In-pane chat selection (copies strictly chat lines, never sidebar!)
    pub chat_inner_rect: ratatui::layout::Rect,
    pub chat_plain_lines: Vec<String>,
    pub chat_selection: Option<ChatSelection>,

    // GitHub update notifier & `/update` state
    pub update_available: Option<UpdateInfo>,
    pub updating: bool,

    // Input editor state
    pub input: String,
    pub cursor: usize, // byte offset in `input` (always on a char boundary)
    pub completion_selected: usize,

    // Active streaming turn
    pub streaming: bool,
    pub stream_thinking: String,
    pub stream_text: String,
    pub last_user_prompt: String,
    pub cancel_token: Option<CancellationToken>,
    pub pending_confirm: Option<PendingConfirm>,

    // Channels
    pub agent_tx: mpsc::UnboundedSender<AgentEvent>,
    pub agent_rx: mpsc::UnboundedReceiver<AgentEvent>,
    pub bg_tx: mpsc::UnboundedSender<BgEvent>,
    pub bg_rx: mpsc::UnboundedReceiver<BgEvent>,

    // Overlays, toast, animation, quit
    pub overlay: Overlay,
    pub toast: Option<Toast>,
    pub tick: u64,
    pub should_quit: bool,
    pub last_ctrl_c: Option<std::time::Instant>,
}

impl App {
    pub fn new(paths: Paths, workdir: PathBuf, args: &Args) -> Result<Self> {
        let first_run = paths.ensure()?;
        let (mut config, cfg_warn) = Config::load(&paths)?;
        if let Some(t) = &args.theme {
            config.defaults.theme = t.clone();
        }
        let theme = Theme::by_name(&config.defaults.theme);

        let store = Arc::new(Store::open(&paths.db_file())?);
        let skills = SkillManager::new(store.clone(), paths.clone());
        let (memory, mem_warn) = MemoryStore::load(&paths.memory_file());

        let (arg_provider, arg_model) = args.provider_and_model();
        let provider_name = arg_provider.unwrap_or_else(|| config.defaults.provider.clone());
        let model_name = arg_model.unwrap_or_else(|| {
            if provider_name == config.defaults.provider {
                config.defaults.model.clone()
            } else {
                config
                    .providers
                    .get(&provider_name)
                    .and_then(|p| p.models.first().cloned())
                    .unwrap_or_else(|| config.defaults.model.clone())
            }
        });
        let level = args.thinking.unwrap_or_else(|| config.thinking_for(&provider_name, &model_name));
        let show_thinking = if args.hide_thinking { false } else { config.defaults.show_thinking };
        let thinking = ThinkingState::new(level, show_thinking);

        let session = SessionManager::open(
            store.clone(),
            paths.clone(),
            args.session.as_deref(),
            &provider_name,
            &model_name,
        )?;

        let (agent_tx, agent_rx) = mpsc::unbounded_channel();
        let (bg_tx, bg_rx) = mpsc::unbounded_channel();
        let sidebar_percent = config.ui.sidebar_percent.clamp(15, 55);
        let sidebar_visible = config.ui.sidebar_visible;

        let mut app = Self {
            paths,
            workdir,
            config,
            theme,
            store,
            session,
            skills,
            memory,
            provider_name,
            model_name,
            thinking,
            transcript: Vec::new(),
            scroll: 0,
            auto_scroll: true,
            focus: FocusPane::Chat,
            sidebar_percent,
            sidebar_visible,
            sidebar_sessions: Vec::new(),
            sidebar_selected: 0,
            sidebar_renaming: None,
            last_area_width: 120,
            dragging_divider: false,
            chat_inner_rect: ratatui::layout::Rect::default(),
            chat_plain_lines: Vec::new(),
            chat_selection: None,
            update_available: None,
            updating: false,
            input: String::new(),
            cursor: 0,
            completion_selected: 0,
            streaming: false,
            stream_thinking: String::new(),
            stream_text: String::new(),
            last_user_prompt: String::new(),
            cancel_token: None,
            pending_confirm: None,
            agent_tx,
            agent_rx,
            bg_tx,
            bg_rx,
            overlay: Overlay::None,
            toast: None,
            tick: 0,
            should_quit: false,
            last_ctrl_c: None,
        };

        app.rebuild_transcript_from_session();
        app.refresh_sidebar_sessions();

        if let Some(w) = mem_warn {
            app.notify(ToastKind::Warning, w);
        } else if let Some(w) = cfg_warn {
            app.notify(ToastKind::Warning, w);
        } else if first_run {
            app.notify(ToastKind::Info, "Siap digunakan — buka /settings untuk mengisi API key & membaca Panduan");
        }

        // Background GitHub version check (non-blocking; skipped during unit tests unless runtime is active)
        app.spawn_update_check();

        Ok(app)
    }

    pub fn notify(&mut self, kind: ToastKind, msg: impl Into<String>) {
        self.toast = Some(Toast::new(kind, msg));
    }

    pub fn active_toast(&mut self) -> Option<&Toast> {
        if self.toast.as_ref().is_some_and(Toast::is_expired) {
            self.toast = None;
        }
        self.toast.as_ref()
    }

    pub fn refresh_sidebar_sessions(&mut self) {
        self.sidebar_sessions = self.session.list().unwrap_or_default();
        if let Some(pos) = self.sidebar_sessions.iter().position(|s| s.id == self.session.meta.id) {
            self.sidebar_selected = pos;
        } else {
            self.sidebar_selected = self.sidebar_selected.min(self.sidebar_sessions.len().saturating_sub(1));
        }
    }

    pub fn resize_sidebar(&mut self, delta: i16) {
        let next = (self.sidebar_percent as i16 + delta).clamp(15, 55) as u16;
        self.set_sidebar_percent(next);
    }

    pub fn set_sidebar_percent(&mut self, pct: u16) {
        let clamped = pct.clamp(15, 55);
        if self.sidebar_percent != clamped {
            self.sidebar_percent = clamped;
            self.config.ui.sidebar_percent = clamped;
            let _ = self.config.save(&self.paths);
            self.notify(ToastKind::Info, format!("Layout: Kiri {}% │ Kanan {}%", clamped, 100 - clamped));
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_visible = !self.sidebar_visible;
        if !self.sidebar_visible {
            self.focus = FocusPane::Chat;
            self.sidebar_renaming = None;
        }
        self.config.ui.sidebar_visible = self.sidebar_visible;
        let _ = self.config.save(&self.paths);
        self.notify(
            ToastKind::Info,
            if self.sidebar_visible { "Panel sesi ditampilkan" } else { "Panel sesi disembunyikan (chat full layar)" },
        );
    }

    pub fn spawn_update_check(&self) {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let bg = self.bg_tx.clone();
            handle.spawn(async move {
                if let Ok(info) = updater::check_for_update().await {
                    let _ = bg.send(BgEvent::UpdateChecked(info));
                }
            });
        }
    }

    pub fn trigger_self_update(&mut self) {
        if self.updating {
            self.notify(ToastKind::Info, "Proses update sedang berjalan…");
            return;
        }
        self.updating = true;
        self.notify(ToastKind::Info, "Memeriksa & mengunduh update prmth dari GitHub…");
        let paths = self.paths.clone();
        let bg = self.bg_tx.clone();
        tokio::spawn(async move {
            let res = updater::perform_update(&paths).await.map_err(|e| e.to_string());
            let _ = bg.send(BgEvent::UpdateFinished(res));
        });
    }

    pub fn copy_last_response(&mut self) {
        let last = if !self.stream_text.trim().is_empty() {
            Some(self.stream_text.trim().to_string())
        } else {
            self.transcript.iter().rev().find_map(|item| match item {
                TranscriptItem::Assistant { text, .. } if !text.trim().is_empty() => Some(text.trim().to_string()),
                _ => None,
            })
        };
        match last {
            Some(text) => {
                crate::clipboard::copy_text(&text);
                self.notify(ToastKind::Success, "Balasan AI terakhir disalin ke clipboard");
            }
            None => self.notify(ToastKind::Warning, "Belum ada balasan AI untuk disalin"),
        }
    }

    pub fn copy_all_chat(&mut self) {
        if self.transcript.is_empty() && self.stream_text.trim().is_empty() {
            self.notify(ToastKind::Warning, "Belum ada isi percakapan untuk disalin");
            return;
        }
        let mut out = String::new();
        for item in &self.transcript {
            match item {
                TranscriptItem::User { text, .. } => {
                    if !out.is_empty() {
                        out.push_str("\n\n");
                    }
                    out.push_str("You:\n");
                    out.push_str(text.trim());
                }
                TranscriptItem::Assistant { text, .. } if !text.trim().is_empty() => {
                    if !out.is_empty() {
                        out.push_str("\n\n");
                    }
                    out.push_str("Primatha:\n");
                    out.push_str(text.trim());
                }
                TranscriptItem::Badge { kind, summary, .. } => {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&format!("[{}] {}", kind.label(), summary));
                }
                _ => {}
            }
        }
        if !self.stream_text.trim().is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str("Primatha:\n");
            out.push_str(self.stream_text.trim());
        }
        crate::clipboard::copy_text(&out);
        self.notify(ToastKind::Success, "Seluruh percakapan disalin ke clipboard (tanpa sidebar)");
    }

    pub fn finish_chat_drag_copy(&mut self) {
        let Some(sel) = self.chat_selection.take() else {
            return;
        };
        let (start, end) = sel.range();
        if self.chat_plain_lines.is_empty() || start >= self.chat_plain_lines.len() {
            return;
        }
        let end = end.min(self.chat_plain_lines.len() - 1);
        // Only copy if user actually dragged across lines (or non-empty line clicked+dragged)
        let slice = &self.chat_plain_lines[start..=end];
        let joined = slice.join("\n").trim().to_string();
        if !joined.is_empty() && start < end {
            crate::clipboard::copy_text(&joined);
            self.notify(ToastKind::Success, format!("{} baris chat disalin ke clipboard", end - start + 1));
        }
    }

    pub fn rename_session_by_id(&mut self, id: &str, new_title: &str) {
        match self.session.rename_session(id, new_title) {
            Ok(title) => {
                self.refresh_sidebar_sessions();
                self.notify(ToastKind::Success, format!("Nama sesi diubah menjadi '{title}'"));
            }
            Err(e) => self.notify(ToastKind::Error, format!("{e}")),
        }
    }

    pub fn model_choice(&self) -> ModelChoice {
        ModelChoice {
            provider: self.provider_name.clone(),
            model: self.model_name.clone(),
            thinking: self.thinking.level,
        }
    }

    pub fn rebuild_transcript_from_session(&mut self) {
        self.transcript.clear();
        for m in &self.session.messages {
            match m.role {
                Role::User => {
                    if m.summary {
                        self.transcript.push(TranscriptItem::Notice {
                            text: "Context summarized to stay within token budget.".into(),
                            is_error: false,
                        });
                    } else {
                        let mentions = crate::agent::skills::extract_mentions(&m.content);
                        self.transcript.push(TranscriptItem::User { text: m.content.clone(), skills: mentions });
                    }
                }
                Role::Assistant => {
                    if !m.content.is_empty() || m.thinking.is_some() {
                        self.transcript.push(TranscriptItem::Assistant {
                            text: m.content.clone(),
                            thinking: m.thinking.clone(),
                        });
                    }
                }
                Role::Tool => {
                    let kind = match m.name.as_deref() {
                        Some("run_shell") => ActionBadgeKind::Shell,
                        Some("apply_patch") => ActionBadgeKind::Patch,
                        Some(n) if n.starts_with("git_") => ActionBadgeKind::Git,
                        Some("query_integration") => ActionBadgeKind::Api,
                        _ => ActionBadgeKind::File,
                    };
                    self.transcript.push(TranscriptItem::Badge {
                        kind,
                        summary: m.name.clone().unwrap_or_else(|| "tool".into()),
                        output_preview: Some(crate::util::truncate(m.content.trim(), 180)),
                        is_error: m.is_error,
                    });
                }
            }
        }
        self.auto_scroll = true;
    }

    // ---- Input editing & autocomplete ----

    pub fn insert_char(&mut self, c: char) {
        self.input.insert(self.cursor, c);
        self.cursor += c.len_utf8();
        self.completion_selected = 0;
    }

    pub fn insert_str(&mut self, s: &str) {
        self.input.insert_str(self.cursor, s);
        self.cursor += s.len();
        self.completion_selected = 0;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = self.input[..self.cursor].char_indices().next_back().map(|(i, _)| i).unwrap_or(0);
        self.input.drain(prev..self.cursor);
        self.cursor = prev;
        self.completion_selected = 0;
    }

    pub fn delete_forward(&mut self) {
        if self.cursor >= self.input.len() {
            return;
        }
        let next = self.input[self.cursor..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| self.cursor + i)
            .unwrap_or(self.input.len());
        self.input.drain(self.cursor..next);
    }

    pub fn move_cursor_left(&mut self) {
        if self.cursor > 0 {
            self.cursor = self.input[..self.cursor].char_indices().next_back().map(|(i, _)| i).unwrap_or(0);
        }
    }

    pub fn move_cursor_right(&mut self) {
        if self.cursor < self.input.len() {
            self.cursor = self.input[self.cursor..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.cursor + i)
                .unwrap_or(self.input.len());
        }
    }

    /// Return current `@skill` or `/command` completion candidates for the token at cursor.
    pub fn completions(&self) -> Vec<CompletionItem> {
        let before = &self.input[..self.cursor];
        let token_start = before.rfind(|c: char| c.is_whitespace()).map(|i| i + 1).unwrap_or(0);
        let token = &before[token_start..];

        if let Some(prefix) = token.strip_prefix('@') {
            let p = prefix.to_ascii_lowercase();
            return self
                .skills
                .list()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| p.is_empty() || s.slug.contains(&p) || s.name.to_ascii_lowercase().contains(&p))
                .take(8)
                .map(|s| CompletionItem {
                    trigger: '@',
                    insert: format!("@{} ", s.slug),
                    description: if s.description.is_empty() { s.name } else { s.description },
                })
                .collect();
        }

        if token_start == 0
            && let Some(prefix) = token.strip_prefix('/')
            && !prefix.contains('/')
            && !prefix.contains('.')
        {
            let p = prefix.to_ascii_lowercase();
            let cmds = [
                ("/model", "Pilih provider, model & level thinking"),
                ("/add-api", "Tambah Custom API (form lengkap)"),
                ("/session", "Ganti / tambah / rename / hapus sesi"),
                ("/new", "Buat sesi baru"),
                ("/rename", "Ubah nama sesi aktif (/rename <nama>)"),
                ("/copy", "Salin balasan AI (/copy atau /copy all untuk semua chat)"),
                ("/sidebar", "Tampilkan / sembunyikan panel sesi kiri"),
                ("/update", "Cek & install versi terbaru prmth dari GitHub"),
                ("/settings", "Buka Pengaturan & Panduan"),
                ("/guide", "Buka menu Panduan tata cara pemakaian"),
                ("/connect", "Hubungkan GitHub, Linear, atau Notion"),
                ("/thinking", "Ubah visibilitas / level thinking (low|medium|high)"),
                ("/add-skill", "Tambah skill dari URL GitHub / Markdown"),
                ("/skills", "Kelola daftar @skills"),
                ("/git", "Menu Git (status, diff, AI commit, log)"),
                ("/clear", "Bersihkan pesan di sesi aktif"),
                ("/quit", "Keluar dari Primatha"),
            ];
            return cmds
                .into_iter()
                .filter(|(c, _)| p.is_empty() || c[1..].starts_with(&p))
                .map(|(c, d)| CompletionItem {
                    trigger: '/',
                    insert: c.to_string(),
                    description: d.to_string(),
                })
                .collect();
        }
        vec![]
    }

    pub fn apply_completion(&mut self) -> bool {
        let items = self.completions();
        if items.is_empty() {
            return false;
        }
        let chosen = &items[self.completion_selected.min(items.len() - 1)];
        let before = &self.input[..self.cursor];
        let token_start = before.rfind(|c: char| c.is_whitespace()).map(|i| i + 1).unwrap_or(0);
        self.input.replace_range(token_start..self.cursor, &chosen.insert);
        self.cursor = token_start + chosen.insert.len();
        self.completion_selected = 0;
        true
    }

    // ---- Submitting input & slash commands ----

    /// True ONLY when `text` starts with a real registered Primatha slash command
    /// (never matches filesystem paths like `/home/primatha/youragen`, `/tmp`, or URL routes `/api/v1`).
    pub fn is_slash_command(text: &str) -> bool {
        let first = text.split_whitespace().next().unwrap_or("");
        let Some(name) = first.strip_prefix('/') else {
            return false;
        };
        if name.is_empty() || name.contains('/') || name.contains('.') || name.contains('\\') {
            return false;
        }
        matches!(
            name.to_ascii_lowercase().as_str(),
            "model"
                | "add-api"
                | "session"
                | "sessions"
                | "new"
                | "rename"
                | "copy"
                | "sidebar"
                | "update"
                | "settings"
                | "guide"
                | "panduan"
                | "help"
                | "connect"
                | "integrations"
                | "thinking"
                | "add-skill"
                | "skills"
                | "git"
                | "clear"
                | "quit"
                | "exit"
        )
    }

    pub fn submit_input(&mut self) {
        if self.streaming {
            self.notify(ToastKind::Info, "Tunggu respons selesai atau tekan Esc untuk menghentikan");
            return;
        }
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();
        self.cursor = 0;
        self.completion_selected = 0;

        if Self::is_slash_command(&text) {
            self.handle_slash_command(&text);
            return;
        }

        self.start_agent_turn(text);
    }

    fn handle_slash_command(&mut self, raw: &str) {
        let mut parts = raw.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("").to_ascii_lowercase();
        let arg = parts.next().unwrap_or("").trim();

        match cmd.as_str() {
            "/model" => self.execute_palette_action(PaletteAction::SwitchModel),
            "/add-api" => self.open_add_custom_api(false),
            "/session" | "/sessions" => self.execute_palette_action(PaletteAction::SwitchSession),
            "/new" => self.execute_palette_action(PaletteAction::NewSession),
            "/rename" => {
                if arg.is_empty() {
                    self.focus = FocusPane::Sidebar;
                    self.sidebar_renaming = Some((self.session.meta.id.clone(), self.session.meta.title.clone()));
                } else {
                    let id = self.session.meta.id.clone();
                    self.rename_session_by_id(&id, arg);
                }
            }
            "/copy" => {
                if arg.eq_ignore_ascii_case("all") || arg.eq_ignore_ascii_case("semua") {
                    self.copy_all_chat();
                } else {
                    self.copy_last_response();
                }
            }
            "/sidebar" => self.toggle_sidebar(),
            "/update" => self.trigger_self_update(),
            "/settings" => self.execute_palette_action(PaletteAction::OpenSettings),
            "/guide" | "/panduan" | "/help" => self.execute_palette_action(PaletteAction::ShowHelp),
            "/connect" | "/integrations" => self.execute_palette_action(PaletteAction::ConnectIntegration),
            "/thinking" => {
                if arg.is_empty() {
                    self.execute_palette_action(PaletteAction::ToggleThinkingVisibility);
                } else if let Ok(lvl) = arg.parse::<ThinkingLevel>() {
                    self.set_thinking_level(lvl);
                } else {
                    self.notify(ToastKind::Error, "Usage: /thinking [low|medium|high]");
                }
            }
            "/add-skill" => {
                self.overlay = Overlay::AddSkill(AddSkillState {
                    url: arg.to_string(),
                    busy: false,
                    feedback: None,
                });
                if !arg.is_empty() {
                    self.trigger_add_skill_install();
                }
            }
            "/skills" => self.execute_palette_action(PaletteAction::ManageSkills),
            "/git" => match arg {
                "status" => self.run_git_view("status"),
                "diff" => self.run_git_view("diff"),
                "log" => self.run_git_view("log"),
                "commit" => self.open_git_commit(),
                _ => self.execute_palette_action(PaletteAction::GitMenu),
            },
            "/clear" => self.execute_palette_action(PaletteAction::ClearContext),
            "/quit" | "/exit" => self.should_quit = true,
            _ => self.notify(ToastKind::Warning, format!("Perintah '{cmd}' tidak dikenal — buka /guide untuk panduan")),
        }
    }

    pub fn start_agent_turn(&mut self, text: String) {
        let provider = match build_provider(&self.config, &self.provider_name) {
            Ok(p) => p,
            Err(e) => {
                self.notify(ToastKind::Error, format!("{e} — press Ctrl-P → Open Settings"));
                self.transcript.push(TranscriptItem::Notice {
                    text: format!("Cannot send message: {e}\nTip: press Ctrl-P → Open Settings → API Keys to configure your key."),
                    is_error: true,
                });
                self.auto_scroll = true;
                return;
            }
        };

        let (active_skills, missing) = self.skills.resolve_mentions(&text);
        if !missing.is_empty() {
            self.notify(
                ToastKind::Warning,
                format!("Unknown skill(s): {} (add via Ctrl-P → Add Skill)", missing.iter().map(|s| format!("@{s}")).collect::<Vec<_>>().join(", ")),
            );
        }

        let skill_slugs: Vec<String> = active_skills.iter().map(|s| s.record.slug.clone()).collect();
        let user_msg = Message::user(&text);
        if let Err(e) = self.session.push_message(user_msg) {
            self.notify(ToastKind::Error, format!("Failed to save message: {e}"));
        }
        self.transcript.push(TranscriptItem::User { text: text.clone(), skills: skill_slugs });
        self.last_user_prompt = text;

        let cancel = CancellationToken::new();
        self.cancel_token = Some(cancel.clone());
        self.streaming = true;
        self.stream_thinking.clear();
        self.stream_text.clear();
        self.auto_scroll = true;

        let ctx = TurnContext {
            provider,
            choice: self.model_choice(),
            config: self.config.clone(),
            workdir: self.workdir.clone(),
            history: self.session.messages.clone(),
            memory_prompt: self.memory.render_for_prompt(&self.config.memory),
            active_skills,
            previous_session_summary: if self.session.messages.len() <= 1 {
                self.session.previous_summary.clone()
            } else {
                None
            },
            auto_approve: false,
        };

        let tx = self.agent_tx.clone();
        tokio::spawn(async move {
            run_agent_turn(ctx, tx, cancel).await;
        });
    }

    pub fn interrupt_stream(&mut self) {
        if let Some(tok) = self.cancel_token.take() {
            tok.cancel();
        }
        if let Some(pending) = self.pending_confirm.take() {
            let _ = pending.reply.send(false);
        }
    }

    pub fn respond_confirm(&mut self, approve: bool) {
        if let Some(pending) = self.pending_confirm.take() {
            let _ = pending.reply.send(approve);
        }
    }

    // ---- Event drain (called every loop tick) ----

    pub fn poll_async_events(&mut self) {
        while let Ok(ev) = self.agent_rx.try_recv() {
            self.handle_agent_event(ev);
        }
        while let Ok(ev) = self.bg_rx.try_recv() {
            self.handle_bg_event(ev);
        }
    }

    fn handle_agent_event(&mut self, ev: AgentEvent) {
        match ev {
            AgentEvent::ThinkingDelta(t) => {
                self.stream_thinking.push_str(&t);
            }
            AgentEvent::TextDelta(t) => {
                self.stream_text.push_str(&t);
                self.auto_scroll = true;
            }
            AgentEvent::ActionBadge { kind, summary, output_preview, is_error } => {
                self.flush_live_assistant_buffers();
                self.transcript.push(TranscriptItem::Badge { kind, summary, output_preview, is_error });
                self.auto_scroll = true;
            }
            AgentEvent::ConfirmRequest { badge_kind, summary, detail, reply } => {
                self.flush_live_assistant_buffers();
                self.pending_confirm = Some(PendingConfirm { badge_kind, summary, detail, reply });
                self.auto_scroll = true;
            }
            AgentEvent::FileRead(path) => {
                self.session.note_file_read(&path);
            }
            AgentEvent::Usage(Usage { input_tokens, output_tokens }) => {
                let _ = self
                    .session
                    .record_usage(&self.provider_name, &self.model_name, input_tokens, output_tokens);
                self.refresh_sidebar_sessions();
            }
            AgentEvent::MessageCommitted(msg) => {
                if msg.role == Role::Assistant {
                    self.flush_live_assistant_buffers();
                }
                let _ = self.session.push_message(msg);
                self.refresh_sidebar_sessions();
            }
            AgentEvent::TurnFinished { final_text, interrupted } => {
                self.flush_live_assistant_buffers();
                self.streaming = false;
                self.cancel_token = None;
                self.pending_confirm = None;
                if interrupted {
                    self.notify(ToastKind::Warning, "Interrupted — partial output preserved");
                    self.transcript.push(TranscriptItem::Notice {
                        text: "Interrupted by user (Esc).".into(),
                        is_error: false,
                    });
                } else {
                    self.spawn_post_turn_housekeeping(final_text);
                }
            }
            AgentEvent::Error { message, is_auth } => {
                self.flush_live_assistant_buffers();
                self.streaming = false;
                self.cancel_token = None;
                self.pending_confirm = None;
                let toast_msg = if is_auth {
                    format!("Invalid API key — open Settings (Ctrl-P): {message}")
                } else {
                    message.clone()
                };
                self.notify(ToastKind::Error, toast_msg);
                self.transcript.push(TranscriptItem::Notice { text: message, is_error: true });
                self.auto_scroll = true;
            }
        }
    }

    fn flush_live_assistant_buffers(&mut self) {
        if !self.stream_text.is_empty() || !self.stream_thinking.is_empty() {
            let text = std::mem::take(&mut self.stream_text);
            let thinking = if self.stream_thinking.is_empty() {
                None
            } else {
                Some(std::mem::take(&mut self.stream_thinking))
            };
            self.transcript.push(TranscriptItem::Assistant { text, thinking });
        }
    }

    /// After a completed turn:
    /// 1) Builtin Supermemory extracts durable key points + checks >50KB auto-summarize.
    /// 2) Checks if session exceeded `context_limit` (200k tokens) and triggers auto-summarize.
    fn spawn_post_turn_housekeeping(&mut self, final_text: String) {
        let Ok(provider) = build_provider(&self.config, &self.provider_name) else {
            return;
        };

        // 1. Builtin Supermemory extraction & >50KB summarization
        if self.config.memory.enabled && self.config.memory.auto_extract && !final_text.trim().is_empty() {
            let mem_path = self.paths.memory_file();
            let user_msg = self.last_user_prompt.clone();
            let source = format!("session:{}", &self.session.meta.id[..8.min(self.session.meta.id.len())]);
            let model = self.model_name.clone();
            let threshold = self.config.memory.summarize_threshold_bytes;
            let prov = provider.clone();
            let bg = self.bg_tx.clone();
            tokio::spawn(async move {
                let (mut mem, _) = MemoryStore::load(&mem_path);
                let count = mem
                    .extract_from_turn(prov.as_ref(), &model, &user_msg, &final_text, &source)
                    .await
                    .unwrap_or(0);
                let summarized = mem.maybe_summarize(prov.as_ref(), &model, threshold).await.unwrap_or(false);
                if count > 0 || summarized {
                    let _ = bg.send(BgEvent::MemoryExtracted { count, summarized });
                }
            });
        }

        // 2. Session > 200k tokens auto-summarize
        let limit = self.config.agent.context_limit;
        if self.session.estimated_context_tokens() > limit && self.session.messages.len() >= 6 {
            let store = self.store.clone();
            let paths = self.paths.clone();
            let session_id = self.session.meta.id.clone();
            let prov_name = self.provider_name.clone();
            let model = self.model_name.clone();
            let bg = self.bg_tx.clone();
            tokio::spawn(async move {
                if let Ok(mut mgr) = SessionManager::open(store, paths, Some(&session_id), &prov_name, &model)
                    && let Ok(Some(summary)) = mgr.maybe_summarize(provider.as_ref(), &model, limit).await
                {
                    let _ = bg.send(BgEvent::SessionSummarized(summary));
                }
            });
        }
    }

    fn handle_bg_event(&mut self, ev: BgEvent) {
        match ev {
            BgEvent::SkillInstalled(res) => match res {
                Ok(rec) => {
                    self.notify(ToastKind::Success, format!("Installed skill @{} ({})", rec.slug, rec.name));
                    self.overlay = Overlay::None;
                }
                Err(e) => {
                    if let Overlay::AddSkill(st) = &mut self.overlay {
                        st.busy = false;
                        st.feedback = Some((e.clone(), true));
                    }
                    self.notify(ToastKind::Error, e);
                }
            },
            BgEvent::CustomApiTested(res) => {
                if let Overlay::AddCustomApi(st) = &mut self.overlay {
                    st.testing = false;
                    if st.default_model.is_empty()
                        && let Some(first) = res.discovered_models.first()
                    {
                        st.default_model = first.clone();
                    }
                    let ok = res.ok;
                    let msg = res.message.clone();
                    st.test_result = Some(res);
                    if ok {
                        self.notify(ToastKind::Success, msg);
                    } else {
                        self.notify(ToastKind::Error, msg);
                    }
                }
            }
            BgEvent::IntegrationVerified { kind, token, result } => match result {
                Ok(account) => {
                    let entry = self.config.integrations.entry(kind.id().to_string()).or_default();
                    entry.token = Some(token);
                    entry.account = Some(account.clone());
                    entry.connected_at = Some(crate::util::now_rfc3339());
                    let _ = self.config.save(&self.paths);
                    self.notify(ToastKind::Success, format!("Connected {} as {account}", kind.label()));
                }
                Err(e) => self.notify(ToastKind::Error, e),
            },
            BgEvent::IntegrationOAuth { kind, result } => match result {
                Ok((token, account)) => {
                    let entry = self.config.integrations.entry(kind.id().to_string()).or_default();
                    entry.token = Some(token);
                    entry.account = Some(account.clone());
                    entry.connected_at = Some(crate::util::now_rfc3339());
                    let _ = self.config.save(&self.paths);
                    self.notify(ToastKind::Success, format!("Connected {} via OAuth ({account})", kind.label()));
                }
                Err(e) => self.notify(ToastKind::Error, e),
            },
            BgEvent::CommitMessageGenerated(res) => {
                if let Overlay::GitCommit(st) = &mut self.overlay {
                    st.generating = false;
                    match res {
                        Ok(msg) => {
                            st.message = msg;
                            self.notify(ToastKind::Success, "Generated commit message — review and press Enter to commit");
                        }
                        Err(e) => self.notify(ToastKind::Error, format!("Commit message failed: {e}")),
                    }
                }
            }
            BgEvent::MemoryExtracted { count, summarized } => {
                // Reload memory from disk so Settings → Memory stays in sync.
                let (fresh, _) = MemoryStore::load(&self.paths.memory_file());
                self.memory = fresh;
                if summarized {
                    self.notify(ToastKind::Info, "Supermemory compacted (>50KB auto-summary)");
                } else if count > 0 {
                    self.notify(ToastKind::Info, format!("Supermemory saved {count} note(s)"));
                }
            }
            BgEvent::SessionSummarized(_summary) => {
                let id = self.session.meta.id.clone();
                if self.session.switch_to(&id).is_ok() {
                    self.rebuild_transcript_from_session();
                    self.refresh_sidebar_sessions();
                }
                self.notify(ToastKind::Info, "Session exceeded 200k tokens — context auto-summarized");
            }
            BgEvent::UpdateChecked(maybe_info) => {
                if let Some(info) = maybe_info {
                    let ver = info.latest_version.clone();
                    self.update_available = Some(info);
                    self.notify(
                        ToastKind::Info,
                        format!("Update v{ver} tersedia di GitHub! Ketik /update untuk memperbarui"),
                    );
                    self.transcript.push(TranscriptItem::Notice {
                        text: format!(
                            "Pembaruan prmth v{ver} tersedia di GitHub (versi kamu saat ini v{}). Ketik /update kapan saja untuk memperbarui.",
                            updater::CURRENT_VERSION
                        ),
                        is_error: false,
                    });
                }
            }
            BgEvent::UpdateFinished(res) => {
                self.updating = false;
                match res {
                    Ok(msg) => {
                        self.update_available = None;
                        self.notify(ToastKind::Success, msg.clone());
                        self.transcript.push(TranscriptItem::Notice { text: msg, is_error: false });
                        self.auto_scroll = true;
                    }
                    Err(e) => {
                        self.notify(ToastKind::Error, format!("Update gagal: {e}"));
                        self.transcript.push(TranscriptItem::Notice {
                            text: format!("Update gagal: {e}"),
                            is_error: true,
                        });
                        self.auto_scroll = true;
                    }
                }
            }
        }
    }

    // ---- Palette & overlay actions ----

    pub fn open_palette(&mut self) {
        self.overlay = Overlay::Palette(PaletteState::default());
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction) {
        self.overlay = Overlay::None;
        match action {
            PaletteAction::SwitchModel => {
                let mut entries = Vec::new();
                for (pname, pc) in &self.config.providers {
                    for m in &pc.models {
                        entries.push((pname.clone(), m.clone()));
                    }
                    if pc.models.is_empty() {
                        entries.push((pname.clone(), "(custom model…)".into()));
                    }
                }
                let selected = entries
                    .iter()
                    .position(|(p, m)| p == &self.provider_name && m == &self.model_name)
                    .unwrap_or(0);
                self.overlay = Overlay::ModelPicker(ModelPickerState {
                    entries,
                    selected,
                    custom_input: None,
                    thinking: self.thinking.level,
                });
            }
            PaletteAction::AddCustomApi => {
                self.open_add_custom_api(false);
            }
            PaletteAction::SwitchSession => {
                let sessions = self.session.list().unwrap_or_default();
                let selected = sessions.iter().position(|s| s.id == self.session.meta.id).unwrap_or(0);
                self.overlay = Overlay::SessionPicker(SessionPickerState { sessions, selected, renaming: None });
            }
            PaletteAction::NewSession => {
                match self.session.new_session(&self.provider_name, &self.model_name) {
                    Ok(_) => {
                        self.rebuild_transcript_from_session();
                        self.refresh_sidebar_sessions();
                        self.notify(ToastKind::Success, "Sesi baru dibuat (memory & ringkasan sebelumnya dimuat)");
                    }
                    Err(e) => self.notify(ToastKind::Error, format!("New session failed: {e}")),
                }
            }
            PaletteAction::RenameSession => {
                if !self.sidebar_visible {
                    self.sidebar_visible = true;
                }
                self.focus = FocusPane::Sidebar;
                self.sidebar_renaming = Some((self.session.meta.id.clone(), self.session.meta.title.clone()));
            }
            PaletteAction::CopyLastResponse => self.copy_last_response(),
            PaletteAction::CopyAllChat => self.copy_all_chat(),
            PaletteAction::ToggleSidebar => self.toggle_sidebar(),
            PaletteAction::OpenSettings => {
                self.overlay = Overlay::Settings(SettingsState::default());
            }
            PaletteAction::ConnectIntegration => {
                let mut st = SettingsState::default();
                st.tab = SettingsTab::Integrations;
                self.overlay = Overlay::Settings(st);
            }
            PaletteAction::ToggleThinkingVisibility => {
                let on = self.thinking.toggle_visibility();
                self.config.defaults.show_thinking = on;
                let _ = self.config.save(&self.paths);
                self.notify(ToastKind::Info, if on { "Thinking visibility: ON" } else { "Thinking visibility: OFF" });
            }
            PaletteAction::CycleThinkingLevel => {
                let lvl = self.thinking.cycle_level();
                self.set_thinking_level(lvl);
            }
            PaletteAction::AddSkill => {
                self.overlay = Overlay::AddSkill(AddSkillState { url: String::new(), busy: false, feedback: None });
            }
            PaletteAction::ManageSkills => {
                let list = self.skills.list().unwrap_or_default();
                let preview = list.first().and_then(|s| self.skills.load(&s.slug).ok().flatten()).map(|l| l.content);
                self.overlay = Overlay::SkillsManager(SkillsManagerState {
                    skills: list,
                    selected: 0,
                    preview_content: preview,
                    editing: None,
                });
            }
            PaletteAction::GitMenu => {
                self.overlay = Overlay::GitMenu(GitMenuState { selected: 0 });
            }
            PaletteAction::CheckUpdate => {
                self.trigger_self_update();
            }
            PaletteAction::ClearContext => {
                if let Err(e) = self.session.clear_context() {
                    self.notify(ToastKind::Error, format!("Clear failed: {e}"));
                } else {
                    self.transcript.clear();
                    self.refresh_sidebar_sessions();
                    self.notify(ToastKind::Success, "Session context cleared");
                }
            }
            PaletteAction::ShowHelp => {
                let mut st = SettingsState::default();
                st.tab = SettingsTab::Guide;
                self.overlay = Overlay::Settings(st);
            }
        }
    }

    pub fn set_thinking_level(&mut self, level: ThinkingLevel) {
        self.thinking.level = level;
        self.config.set_thinking_for(&self.provider_name, &self.model_name, level);
        self.config.defaults.thinking = level;
        let _ = self.config.save(&self.paths);
        self.notify(
            ToastKind::Info,
            format!("Thinking: {} (max_tokens={})", level.as_str(), level.max_tokens()),
        );
    }

    pub fn select_model(&mut self, provider: String, model: String, thinking: ThinkingLevel) {
        self.provider_name = provider.clone();
        self.model_name = model.clone();
        self.thinking.level = thinking;
        self.config.defaults.provider = provider.clone();
        self.config.defaults.model = model.clone();
        self.config.set_thinking_for(&provider, &model, thinking);
        if let Some(pc) = self.config.providers.get_mut(&provider)
            && !pc.models.iter().any(|m| m == &model)
        {
            pc.models.push(model.clone());
        }
        let _ = self.config.save(&self.paths);
        self.notify(ToastKind::Success, format!("Switched to {provider}/{model} ({thinking})"));
    }

    pub fn open_add_custom_api(&mut self, return_to_settings: bool) {
        self.overlay = Overlay::AddCustomApi(AddCustomApiState::new(return_to_settings));
    }

    pub fn trigger_custom_api_test(&mut self) {
        let (url, key) = if let Overlay::AddCustomApi(st) = &mut self.overlay {
            let u = st.base_url.trim().to_string();
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                st.validation_error = Some("URL harus diawali https:// atau http:// sebelum Test API".into());
                return;
            }
            st.testing = true;
            st.test_result = None;
            st.validation_error = None;
            let key = if st.api_key.trim().is_empty() { None } else { Some(st.api_key.trim().to_string()) };
            (u, key)
        } else {
            return;
        };

        let bg = self.bg_tx.clone();
        tokio::spawn(async move {
            let res = test_custom_api(&url, key.as_deref()).await;
            let _ = bg.send(BgEvent::CustomApiTested(res));
        });
    }

    pub fn save_custom_api(&mut self) {
        // Validate before closing the form so user can fix missing fields right away.
        if let Overlay::AddCustomApi(st) = &mut self.overlay {
            if st.slug().is_empty() {
                st.validation_error = Some("Nama tidak boleh kosong (contoh: openrouter, deepseek)".into());
                st.focus = CustomApiField::Name;
                return;
            }
            let u = st.base_url.trim();
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                st.validation_error = Some("URL harus diawali https:// atau http://".into());
                st.focus = CustomApiField::BaseUrl;
                return;
            }
        }

        let state = match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::AddCustomApi(st) => st,
            other => {
                self.overlay = other;
                return;
            }
        };

        let slug = state.slug();
        let base_url = state.base_url.trim().trim_end_matches('/').to_string();
        let api_key = if state.api_key.trim().is_empty() { None } else { Some(state.api_key.trim().to_string()) };

        let mut models = state
            .test_result
            .as_ref()
            .map(|r| r.discovered_models.clone())
            .unwrap_or_default();
        let def_model = state.default_model.trim().to_string();
        if !def_model.is_empty() {
            models.retain(|m| m != &def_model);
            models.insert(0, def_model.clone());
        }

        let mut pc = ProviderConfig::new(ProviderKind::OpenaiCompatible, &[]);
        pc.base_url = Some(base_url);
        pc.api_key = api_key;
        pc.models = models.clone();
        self.config.providers.insert(slug.clone(), pc);

        if state.set_active {
            self.provider_name = slug.clone();
            self.config.defaults.provider = slug.clone();
            if let Some(m) = models.first().cloned() {
                self.model_name = m.clone();
                self.config.defaults.model = m;
            }
        }

        match self.config.save(&self.paths) {
            Ok(()) => self.notify(
                ToastKind::Success,
                if state.set_active {
                    format!("Custom API '{slug}' disimpan & diaktifkan")
                } else {
                    format!("Custom API '{slug}' disimpan ke config.toml")
                },
            ),
            Err(e) => self.notify(ToastKind::Error, format!("Gagal menyimpan config: {e}")),
        }

        if state.return_to_settings {
            let mut st = SettingsState::default();
            st.tab = SettingsTab::ApiKeys;
            self.overlay = Overlay::Settings(st);
        }
    }

    pub fn trigger_add_skill_install(&mut self) {
        let url = if let Overlay::AddSkill(st) = &mut self.overlay {
            if st.busy || st.url.trim().is_empty() {
                return;
            }
            st.busy = true;
            st.feedback = Some(("Validating & fetching skill…".into(), false));
            st.url.trim().to_string()
        } else {
            return;
        };

        let store = self.store.clone();
        let paths = self.paths.clone();
        let bg = self.bg_tx.clone();
        tokio::spawn(async move {
            let mgr = SkillManager::new(store, paths);
            let res = mgr.install_from_url(&url).await.map_err(|e| e.to_string());
            let _ = bg.send(BgEvent::SkillInstalled(res));
        });
    }

    pub fn trigger_integration_token(&mut self, kind: IntegrationKind, token: String) {
        let bg = self.bg_tx.clone();
        self.notify(ToastKind::Info, format!("Verifying {} credentials…", kind.label()));
        tokio::spawn(async move {
            let res = connectors::verify_token(kind, &token).await.map_err(|e| e.to_string());
            let _ = bg.send(BgEvent::IntegrationVerified { kind, token, result: res });
        });
    }

    pub fn trigger_integration_oauth(&mut self, kind: IntegrationKind) {
        let ic = self.config.integrations.get(kind.id()).cloned().unwrap_or_default();
        let bg = self.bg_tx.clone();
        self.notify(ToastKind::Info, format!("Opening browser for {} OAuth…", kind.label()));
        tokio::spawn(async move {
            let res = connectors::run_oauth_flow(kind, &ic).await.map_err(|e| e.to_string());
            let _ = bg.send(BgEvent::IntegrationOAuth { kind, result: res });
        });
    }

    pub fn run_git_view(&mut self, sub: &str) {
        let (title, res) = match sub {
            "status" => ("Git Status", git_ops::format_status(&self.workdir)),
            "diff" => ("Git Diff", git_ops::diff(&self.workdir, false)),
            "log" => ("Git Log (recent 25)", git_ops::format_log(&self.workdir, 25)),
            _ => return,
        };
        match res {
            Ok(body) => {
                self.overlay = Overlay::GitOutput(GitOutputState {
                    title: title.to_string(),
                    body,
                    scroll: 0,
                });
            }
            Err(e) => self.notify(ToastKind::Error, format!("{e}")),
        }
    }

    pub fn open_git_commit(&mut self) {
        self.overlay = Overlay::GitCommit(GitCommitState {
            message: String::new(),
            generating: false,
            stage_all: true,
        });
    }

    pub fn trigger_ai_commit_message(&mut self) {
        let provider = match build_provider(&self.config, &self.provider_name) {
            Ok(p) => p,
            Err(e) => {
                self.notify(ToastKind::Error, format!("Cannot generate message: {e}"));
                return;
            }
        };
        if let Overlay::GitCommit(st) = &mut self.overlay {
            st.generating = true;
        }
        let workdir = self.workdir.clone();
        let model = self.model_name.clone();
        let bg = self.bg_tx.clone();
        tokio::spawn(async move {
            let res = git_ops::generate_commit_message(&workdir, provider.as_ref(), &model)
                .await
                .map_err(|e| e.to_string());
            let _ = bg.send(BgEvent::CommitMessageGenerated(res));
        });
    }

    pub fn apply_settings_edit(&mut self) {
        let Overlay::Settings(st) = &mut self.overlay else { return };
        let mode = std::mem::replace(&mut st.edit_mode, SettingsEditMode::None);
        let val = std::mem::take(&mut st.edit_buffer);
        let trimmed = val.trim().to_string();

        match mode {
            SettingsEditMode::ProviderKey(name) => {
                if let Some(pc) = self.config.providers.get_mut(&name) {
                    pc.api_key = if trimmed.is_empty() { None } else { Some(trimmed) };
                    let _ = self.config.save(&self.paths);
                    self.notify(ToastKind::Success, format!("Saved API key for {name}"));
                }
            }
            SettingsEditMode::ProviderUrl(name) => {
                if let Some(pc) = self.config.providers.get_mut(&name) {
                    pc.base_url = if trimmed.is_empty() { None } else { Some(trimmed) };
                    let _ = self.config.save(&self.paths);
                    self.notify(ToastKind::Success, format!("Saved base URL for {name}"));
                }
            }
            SettingsEditMode::MemoryFilter => {
                st.memory_filter = trimmed;
                st.selected = 0;
            }
            SettingsEditMode::MemoryAdd => {
                if !trimmed.is_empty() {
                    match self.memory.add(trimmed, "manual") {
                        Ok(_) => self.notify(ToastKind::Success, "Added Supermemory entry"),
                        Err(e) => self.notify(ToastKind::Error, format!("{e}")),
                    }
                }
            }
            SettingsEditMode::MemoryEdit(id) => {
                if !trimmed.is_empty() {
                    match self.memory.update(&id, trimmed) {
                        Ok(true) => self.notify(ToastKind::Success, "Updated Supermemory entry"),
                        Ok(false) => {}
                        Err(e) => self.notify(ToastKind::Error, format!("{e}")),
                    }
                }
            }
            SettingsEditMode::IntegrationToken(kind) => {
                if !trimmed.is_empty() {
                    self.trigger_integration_token(kind, trimmed);
                }
            }
            SettingsEditMode::None => {}
        }
    }
}
