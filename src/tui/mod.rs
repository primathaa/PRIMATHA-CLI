pub mod app;
pub mod events;
pub mod theme;
pub mod ui;

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, EventStream};
use crossterm::execute;
use crossterm::terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode};
use futures::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::cli::args::Args;
use crate::config::Paths;
use crate::tui::app::App;

/// Launch the full-screen interactive TUI and restore the terminal cleanly on exit or panic.
pub async fn run(paths: Paths, workdir: PathBuf, args: &Args) -> Result<()> {
    let mut app = App::new(paths, workdir, args)?;
    let mouse = app.config.ui.mouse;

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
    if mouse {
        execute!(stdout, EnableMouseCapture)?;
    }

    // Ensure raw mode is restored even on panic.
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableBracketedPaste, DisableMouseCapture);
        prev_hook(info);
    }));

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let res = run_loop(&mut terminal, &mut app).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, DisableBracketedPaste, DisableMouseCapture)?;
    terminal.show_cursor()?;

    res
}

async fn run_loop(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, app: &mut App) -> Result<()> {
    let mut reader = EventStream::new();
    let mut ticker = tokio::time::interval(Duration::from_millis(80));

    loop {
        app.poll_async_events();
        terminal.draw(|f| ui::layout::draw(f, app))?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            _ = ticker.tick() => {
                app.tick = app.tick.wrapping_add(1);
            }
            maybe_ev = reader.next() => {
                match maybe_ev {
                    Some(Ok(ev)) => events::handle_event(app, ev),
                    Some(Err(_)) | None => break,
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;

    use crate::tui::app::Overlay;
    use crate::tui::ui::palette::PaletteAction;

    fn test_app() -> (App, PathBuf) {
        let root = std::env::temp_dir().join(format!("primatha_tui_{}", crate::util::short_id()));
        let paths = Paths { root: root.clone() };
        let args = Args::parse_from(["primatha"]);
        let app = App::new(paths, root.clone(), &args).unwrap();
        (app, root)
    }

    #[test]
    fn renders_main_palette_settings_and_thinking_without_panic() {
        let (mut app, root) = test_app();
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();

        // 1. Main welcome screen: clean UI (NO Ctrl-P / Shift+Enter shortcut clutter!), 30/70 split & 200k token display
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let screen: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("primatha"));
        assert!(screen.contains("thinking:medium"));
        assert!(screen.contains("memory:ON"));
        assert!(screen.contains("200k"));
        assert!(screen.contains("30%"));
        assert!(screen.contains("70%"));
        assert!(screen.contains("Dibuat"));
        assert!(screen.contains("Diperbarui"));
        assert!(!screen.contains("Ctrl-P"), "main UI must not show Ctrl-P shortcut clutter");
        assert!(!screen.contains("Shift+Enter"), "main UI must not show Shift+Enter clutter");

        // Update notification badge appears cleanly when GitHub reports a newer version
        app.update_available = Some(crate::updater::UpdateInfo {
            latest_version: "0.2.0".into(),
            tag_name: "v0.2.0".into(),
            html_url: "https://github.com/primathaa/PRIMATHA-CLI/releases/tag/v0.2.0".into(),
            headline: None,
        });
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let upd_screen: String = terminal.backend().buffer().content.iter().map(|c| c.symbol()).collect();
        assert!(upd_screen.contains("v0.2.0 tersedia (/update)"));
        app.update_available = None;

        // Resize split live with Alt+] → 35% / 65%
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT)));
        assert_eq!(app.sidebar_percent, 35);

        // Focus left sidebar (Ctrl-B), create new session (n), rename (r), and switch
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL)));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE)));
        assert_eq!(app.sidebar_sessions.len(), 2);
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)));
        // Clear default title & set a custom name
        for _ in 0..20 {
            events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)));
        }
        events::handle_event(&mut app, Event::Paste("Sprint Rust".into()));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert_eq!(app.session.meta.title, "Sprint Rust");
        // Return focus to chat
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));

        // 2. Open Ctrl-P palette and fuzzy filter
        events::handle_event(
            &mut app,
            Event::Key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)),
        );
        assert!(matches!(app.overlay, Overlay::Palette(_)));
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();

        // 3. Open Settings (all 5 tabs, including Tab 5 Panduan)
        app.execute_palette_action(PaletteAction::OpenSettings);
        assert!(matches!(app.overlay, Overlay::Settings(_)));
        for _ in 0..5 {
            terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
            events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
        }
        // Directly open Panduan tab via ShowHelp action & verify scrolling to section 5 (/update)
        app.execute_palette_action(PaletteAction::ShowHelp);
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let guide_screen: String = terminal.backend().buffer().content.iter().map(|c| c.symbol()).collect();
        assert!(guide_screen.contains("5 Panduan"));
        assert!(guide_screen.contains("Menyalin (Copy) Teks Chat"));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)));
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let guide_screen_bottom: String = terminal.backend().buffer().content.iter().map(|c| c.symbol()).collect();
        assert!(guide_screen_bottom.contains("/update"));

        // 4. Close overlay & render User + AI chat with distinct backgrounds + Thinking ON by default
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(matches!(app.overlay, Overlay::None));
        app.transcript.push(crate::tui::app::TranscriptItem::User {
            text: "Halo Primatha".into(),
            skills: vec![],
        });
        app.transcript.push(crate::tui::app::TranscriptItem::Assistant {
            text: "Halo! Ada yang bisa dibantu?".into(),
            thinking: Some("Menyapa balik user dengan ramah".into()),
        });
        app.streaming = true;
        app.stream_thinking = "Step 1: inspect src/main.rs".into();
        app.stream_text = "Here is the fix.".into();
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let screen: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("Thinking"));
        assert!(screen.contains("Here is the fix."));
        // Verify distinct FULL-WIDTH User vs AI background colors across the right chat pane
        let user_bg_cells = buf.content.iter().filter(|c| c.bg == app.theme.user_bg).count();
        let ai_bg_cells = buf.content.iter().filter(|c| c.bg == app.theme.ai_bg).count();
        // Right pane is ~65% of 120 cols = ~76 inner cols; 2+ rows should easily fill >120 cells each!
        assert!(user_bg_cells > 120, "expected full-width user_bg, got only {user_bg_cells} cells");
        assert!(ai_bg_cells > 120, "expected full-width ai_bg, got only {ai_bg_cells} cells");
        assert_ne!(app.theme.user_bg, app.theme.ai_bg);

        // 5. Disable "Tampilkan AI Thinking" in Settings → Theme tab (index 1)
        app.execute_palette_action(PaletteAction::OpenSettings);
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE)));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert!(!app.thinking.visible);
        assert!(!app.config.defaults.show_thinking);
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let buf2 = terminal.backend().buffer().clone();
        let screen2: String = buf2.content.iter().map(|c| c.symbol()).collect();
        assert!(!screen2.contains("Step 1: inspect src/main.rs"));
        assert!(!screen2.contains("Menyapa balik user dengan ramah"));

        // Verify chat_plain_lines holds ONLY chat text (never sidebar info like "Dibuat" / "Sprint Rust")
        let joined_chat = app.chat_plain_lines.join("\n");
        assert!(joined_chat.contains("Halo Primatha"));
        assert!(joined_chat.contains("Halo! Ada yang bisa dibantu?"));
        assert!(!joined_chat.contains("Dibuat"));
        assert!(!joined_chat.contains("Sprint Rust"));

        // Verify Unix folder paths starting with `/` are NOT hijacked as slash commands!
        assert!(!App::is_slash_command("/home/primatha/youragen"));
        assert!(!App::is_slash_command("/home/primatha/youragen tolong cek foldernya"));
        assert!(!App::is_slash_command("/tmp"));
        assert!(!App::is_slash_command("/etc/nginx/nginx.conf"));
        assert!(App::is_slash_command("/settings"));
        assert!(App::is_slash_command("/update"));
        assert!(App::is_slash_command("/copy all"));
        assert!(App::is_slash_command("/rename Projek Baru"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn first_run_creates_directory_structure() {
        let root = std::env::temp_dir().join(format!("primatha_init_{}", crate::util::short_id()));
        let paths = Paths { root: root.clone() };
        assert!(paths.ensure().unwrap());
        assert!(paths.config_file().exists());
        assert!(paths.skills_dir().is_dir());
        assert!(paths.sessions_dir().is_dir());
        assert!(paths.memory_file().exists());
        assert!(!paths.ensure().unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn custom_api_full_form_renders_and_saves() {
        let (mut app, root) = test_app();
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();

        // Open full Custom API form (all fields visible at once)
        app.open_add_custom_api(false);
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        let buf = terminal.backend().buffer().clone();
        let screen: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("1. Nama"));
        assert!(screen.contains("2. URL"));
        assert!(screen.contains("3. API Key"));
        assert!(screen.contains("Test API"));
        assert!(screen.contains("Konfirmasi & Simpan"));

        // Fill Nama → Tab → URL → Tab → API Key
        events::handle_event(&mut app, Event::Paste("My DeepSeek".into()));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
        events::handle_event(&mut app, Event::Paste("https://api.deepseek.com/v1".into()));
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
        events::handle_event(&mut app, Event::Paste("sk-secret-123456".into()));

        // Simulate Test API result arriving
        if let Overlay::AddCustomApi(st) = &mut app.overlay {
            st.testing = false;
            st.default_model = "deepseek-chat".into();
            st.test_result = Some(crate::agent::providers::openai::ApiTestResult {
                ok: true,
                status: Some(200),
                latency_ms: 85,
                message: "HTTP 200 OK (85ms) — ditemukan 2 model".into(),
                discovered_models: vec!["deepseek-chat".into(), "deepseek-reasoner".into()],
            });
        }
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();

        // Confirm & Save via Ctrl-S
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)));
        assert!(matches!(app.overlay, Overlay::None));
        assert_eq!(app.provider_name, "my-deepseek");
        assert_eq!(app.model_name, "deepseek-chat");
        let saved = app.config.providers.get("my-deepseek").expect("provider saved");
        assert_eq!(saved.base_url(), "https://api.deepseek.com/v1");
        assert_eq!(saved.api_key.as_deref(), Some("sk-secret-123456"));
        assert_eq!(saved.models, vec!["deepseek-chat", "deepseek-reasoner"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Run with `cargo test dump_tui_screenshots -- --ignored` to export real TUI buffers as JSON.
    #[test]
    #[ignore]
    fn dump_tui_screenshots() {
        use ratatui::style::{Color, Modifier};

        fn color_hex(c: Color, default_hex: &str) -> String {
            match c {
                Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => default_hex.to_string(),
            }
        }

        fn dump_buf(buf: &ratatui::buffer::Buffer, out_path: &str) {
            let mut rows = Vec::with_capacity(buf.area.height as usize);
            for y in 0..buf.area.height {
                let mut cells = Vec::with_capacity(buf.area.width as usize);
                for x in 0..buf.area.width {
                    let cell = &buf[(x, y)];
                    cells.push(serde_json::json!({
                        "s": cell.symbol(),
                        "fg": color_hex(cell.fg, "#ececee"),
                        "bg": color_hex(cell.bg, "#2d2d2d"),
                        "b": cell.modifier.contains(Modifier::BOLD),
                        "i": cell.modifier.contains(Modifier::ITALIC),
                    }));
                }
                rows.push(cells);
            }
            let payload = serde_json::json!({
                "width": buf.area.width,
                "height": buf.area.height,
                "rows": rows,
            });
            std::fs::write(out_path, serde_json::to_string(&payload).unwrap()).unwrap();
        }

        let out_dir = PathBuf::from("/tmp/prmth_screens");
        std::fs::create_dir_all(&out_dir).unwrap();

        let (mut app, root) = test_app();
        app.provider_name = "anthropic".into();
        app.model_name = "claude-sonnet-4-5".into();
        app.session.rename_session(&app.session.meta.id.clone(), "Landing Page Redesign").unwrap();
        app.session.record_usage("anthropic", "claude-sonnet-4-5", 18400, 4200).unwrap();

        // Add a second session in history so sidebar looks realistic
        let s2 = app.store.create_session("openai", "gpt-5").unwrap();
        app.store.set_title(&s2.id, "Fix Auth Middleware").unwrap();
        app.store.record_usage(&s2.id, "openai", "gpt-5", 9200, 1800).unwrap();
        app.refresh_sidebar_sessions();

        app.transcript.push(crate::tui::app::TranscriptItem::User {
            text: "Buatin landing page SaaS analitik yang clean, jangan kayak template AI generik.".into(),
            skills: vec!["ui-ux-pro-max".into(), "design-system".into()],
        });
        app.transcript.push(crate::tui::app::TranscriptItem::Badge {
            kind: crate::agent::tools::ActionBadgeKind::File,
            summary: "read package.json".into(),
            output_preview: Some("Next.js 15 + Tailwind CSS v4 + lucide-react terdeteksi".into()),
            is_error: false,
        });
        app.transcript.push(crate::tui::app::TranscriptItem::Badge {
            kind: crate::agent::tools::ActionBadgeKind::Patch,
            summary: "src/app/globals.css +28 -4".into(),
            output_preview: None,
            is_error: false,
        });
        app.transcript.push(crate::tui::app::TranscriptItem::Assistant {
            text: "## Design System & Layout Selesai\n\nToken warna **3-layer** (`#F8F7F4` warm paper, `#141413` ink, `#B45309` amber accent) dan tipografi *Instrument Serif + Plus Jakarta Sans* sudah diterapkan di `src/app/globals.css`.\n\n```css\n:root {\n  --bg: #F8F7F4;\n  --fg: #141413;\n  --accent: #B45309;\n}\n```\n\n- Ikon SVG konsisten memakai `lucide-react` (tanpa emoji)\n- Kontras teks >= 4.5:1 di light & dark mode".into(),
            thinking: Some("Cek package.json dulu untuk stack, lalu definisikan token warna 3-layer sebelum menyusun komponen hero asimetris.".into()),
        });

        let mut terminal = Terminal::new(TestBackend::new(124, 36)).unwrap();

        // 1. Main 30/70 TUI screen
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        dump_buf(terminal.backend().buffer(), &out_dir.join("tui-main.json").to_string_lossy());

        // 2. Ctrl-P Command Palette
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)));
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        dump_buf(terminal.backend().buffer(), &out_dir.join("command-palette.json").to_string_lossy());

        // 3. Full Custom API Form (/add-api)
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        app.open_add_custom_api(false);
        if let Overlay::AddCustomApi(st) = &mut app.overlay {
            st.name = "deepseek".into();
            st.base_url = "https://api.deepseek.com/v1".into();
            st.api_key = "sk-deepseek-prod-98a7f1c2".into();
            st.default_model = "deepseek-chat".into();
            st.test_result = Some(crate::agent::providers::openai::ApiTestResult {
                ok: true,
                status: Some(200),
                latency_ms: 92,
                message: "HTTP 200 OK (92ms) — ditemukan 2 model".into(),
                discovered_models: vec!["deepseek-chat".into(), "deepseek-reasoner".into()],
            });
        }
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        dump_buf(terminal.backend().buffer(), &out_dir.join("custom-api.json").to_string_lossy());

        // 4. Settings → Tab 5 Panduan
        events::handle_event(&mut app, Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        app.execute_palette_action(PaletteAction::ShowHelp);
        terminal.draw(|f| ui::layout::draw(f, &mut app)).unwrap();
        dump_buf(terminal.backend().buffer(), &out_dir.join("settings-guide.json").to_string_lossy());

        let _ = std::fs::remove_dir_all(&root);
    }
}
