//! Keyboard, paste, and mouse event handling across all App states and overlays.

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};

use crate::config::ThinkingLevel;
use crate::git::ops as git_ops;
use crate::integrations::connectors::IntegrationKind;
use crate::tui::app::{AddSkillState, App, ChatSelection, CustomApiField, FocusPane, Overlay};
use crate::tui::theme::Theme;
use crate::tui::ui::settings::{SettingsEditMode, SettingsState, SettingsTab};
use crate::tui::ui::widgets::ToastKind;

pub fn handle_event(app: &mut App, ev: Event) {
    match ev {
        Event::Key(key) if key.kind != KeyEventKind::Release => handle_key(app, key),
        Event::Paste(text) => handle_paste(app, &text),
        Event::Mouse(m) => match m.kind {
            MouseEventKind::ScrollUp => {
                if let Overlay::Settings(st) = &mut app.overlay
                    && st.tab == SettingsTab::Guide
                {
                    st.guide_scroll = st.guide_scroll.saturating_sub(3);
                    return;
                }
                app.auto_scroll = false;
                app.scroll = app.scroll.saturating_sub(3);
                if let Some(sel) = &mut app.chat_selection
                    && sel.dragging
                {
                    sel.head_line = sel.head_line.saturating_sub(3);
                }
            }
            MouseEventKind::ScrollDown => {
                if let Overlay::Settings(st) = &mut app.overlay
                    && st.tab == SettingsTab::Guide
                {
                    st.guide_scroll = st.guide_scroll.saturating_add(3);
                    return;
                }
                app.scroll = app.scroll.saturating_add(3);
                if let Some(sel) = &mut app.chat_selection
                    && sel.dragging
                {
                    let max_idx = app.chat_plain_lines.len().saturating_sub(1);
                    sel.head_line = (sel.head_line + 3).min(max_idx);
                }
            }
            MouseEventKind::Down(MouseButton::Left) if matches!(app.overlay, Overlay::None) => {
                let w = app.last_area_width.max(1);
                let divider_x = if app.sidebar_visible {
                    (w as u32 * app.sidebar_percent as u32 / 100) as u16
                } else {
                    0
                };
                if app.sidebar_visible && m.column.abs_diff(divider_x) <= 1 && m.row >= 1 {
                    app.dragging_divider = true;
                    app.chat_selection = None;
                } else if app.sidebar_visible && m.row >= 1 && m.column < divider_x {
                    app.focus = FocusPane::Sidebar;
                    app.chat_selection = None;
                } else if m.row >= 1 {
                    app.focus = FocusPane::Chat;
                    app.sidebar_renaming = None;
                    let rect = app.chat_inner_rect;
                    if !app.chat_plain_lines.is_empty()
                        && m.column >= rect.x
                        && m.column < rect.x + rect.width
                        && m.row >= rect.y
                        && m.row < rect.y + rect.height
                    {
                        let rel_row = (m.row - rect.y) as usize;
                        let line_idx = (app.scroll as usize + rel_row).min(app.chat_plain_lines.len() - 1);
                        app.chat_selection = Some(ChatSelection {
                            anchor_line: line_idx,
                            head_line: line_idx,
                            dragging: true,
                        });
                    } else {
                        app.chat_selection = None;
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if app.dragging_divider => {
                let w = app.last_area_width.max(1);
                let pct = ((m.column as u32 * 100) / w as u32).clamp(15, 55) as u16;
                app.sidebar_percent = pct;
            }
            MouseEventKind::Drag(MouseButton::Left)
                if app.chat_selection.is_some_and(|s| s.dragging) && !app.chat_plain_lines.is_empty() =>
            {
                let rect = app.chat_inner_rect;
                let max_line = app.chat_plain_lines.len() - 1;
                if m.row <= rect.y {
                    app.auto_scroll = false;
                    app.scroll = app.scroll.saturating_sub(2);
                } else if m.row >= rect.y + rect.height.saturating_sub(1) {
                    app.auto_scroll = false;
                    let max_scroll = app.chat_plain_lines.len().saturating_sub(rect.height as usize) as u16;
                    app.scroll = (app.scroll + 2).min(max_scroll);
                }
                let clamped_row = m.row.clamp(rect.y, rect.y + rect.height.saturating_sub(1));
                let rel_row = (clamped_row - rect.y) as usize;
                let line_idx = (app.scroll as usize + rel_row).min(max_line);
                if let Some(sel) = &mut app.chat_selection {
                    sel.head_line = line_idx;
                }
            }
            MouseEventKind::Up(MouseButton::Left) if app.dragging_divider => {
                app.dragging_divider = false;
                let pct = app.sidebar_percent;
                app.config.ui.sidebar_percent = pct;
                let _ = app.config.save(&app.paths);
                app.notify(ToastKind::Info, format!("Layout: Kiri {}% │ Kanan {}%", pct, 100 - pct));
            }
            MouseEventKind::Up(MouseButton::Left) if app.chat_selection.is_some() => {
                app.finish_chat_drag_copy();
            }
            _ => {}
        },
        _ => {}
    }
}

fn handle_paste(app: &mut App, text: &str) {
    let clean = text.replace("\r\n", "\n").replace('\r', "\n");
    match &mut app.overlay {
        Overlay::None => {
            if let Some((_, buf)) = &mut app.sidebar_renaming {
                buf.push_str(clean.trim());
            } else {
                app.insert_str(&clean);
            }
        }
        Overlay::Palette(st) => {
            st.query.push_str(clean.trim());
            st.selected = 0;
        }
        Overlay::AddSkill(st) if !st.busy => st.url.push_str(clean.trim()),
        Overlay::AddCustomApi(st) => match st.focus {
            CustomApiField::Name => st.name.push_str(clean.trim()),
            CustomApiField::BaseUrl => st.base_url.push_str(clean.trim()),
            CustomApiField::ApiKey => st.api_key.push_str(clean.trim()),
            CustomApiField::DefaultModel => st.default_model.push_str(clean.trim()),
            _ => {}
        },
        Overlay::SessionPicker(st) => {
            if let Some((_, buf)) = &mut st.renaming {
                buf.push_str(clean.trim());
            }
        }
        Overlay::Settings(st) if st.edit_mode != SettingsEditMode::None => st.edit_buffer.push_str(clean.trim()),
        Overlay::ModelPicker(st) => {
            if let Some(buf) = &mut st.custom_input {
                buf.push_str(clean.trim());
            }
        }
        Overlay::SkillsManager(st) => {
            if let Some((_, buf)) = &mut st.editing {
                buf.push_str(&clean);
            }
        }
        Overlay::GitCommit(st) => st.message.push_str(&clean),
        _ => {}
    }
}

fn handle_key(app: &mut App, key: KeyEvent) {
    // Ctrl-C always available: interrupt streaming → close overlay → clear input → quit on second press.
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')) {
        if app.streaming {
            app.interrupt_stream();
            return;
        }
        if !matches!(app.overlay, Overlay::None) {
            app.overlay = Overlay::None;
            return;
        }
        if !app.input.is_empty() {
            app.input.clear();
            app.cursor = 0;
            return;
        }
        if let Some(prev) = app.last_ctrl_c
            && prev.elapsed() < Duration::from_secs(2)
        {
            app.should_quit = true;
            return;
        }
        app.last_ctrl_c = Some(Instant::now());
        app.notify(ToastKind::Info, "Press Ctrl-C again to quit");
        return;
    }

    // Active confirmation prompt takes priority when no overlay is open.
    if matches!(app.overlay, Overlay::None) && app.pending_confirm.is_some() {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => app.respond_confirm(true),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => app.respond_confirm(false),
            _ => {}
        }
        return;
    }

    match &app.overlay {
        Overlay::None => handle_normal_key(app, key),
        Overlay::Palette(_) => handle_palette_key(app, key),
        Overlay::Settings(_) => handle_settings_key(app, key),
        Overlay::ModelPicker(_) => handle_model_picker_key(app, key),
        Overlay::AddCustomApi(_) => handle_add_custom_api_key(app, key),
        Overlay::SessionPicker(_) => handle_session_picker_key(app, key),
        Overlay::AddSkill(_) => handle_add_skill_key(app, key),
        Overlay::SkillsManager(_) => handle_skills_manager_key(app, key),
        Overlay::GitMenu(_) => handle_git_menu_key(app, key),
        Overlay::GitCommit(_) => handle_git_commit_key(app, key),
        Overlay::GitOutput(_) => handle_git_output_key(app, key),
    }
}

fn handle_normal_key(app: &mut App, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    // Global layout resize & sidebar toggle shortcuts
    if alt && matches!(key.code, KeyCode::Char('b') | KeyCode::Char('B')) {
        app.toggle_sidebar();
        return;
    }
    if (alt && matches!(key.code, KeyCode::Char('['))) || (ctrl && key.code == KeyCode::Left) {
        app.resize_sidebar(-5);
        return;
    }
    if (alt && matches!(key.code, KeyCode::Char(']'))) || (ctrl && key.code == KeyCode::Right) {
        app.resize_sidebar(5);
        return;
    }
    if alt && matches!(key.code, KeyCode::Char('0')) {
        app.set_sidebar_percent(30);
        return;
    }

    // Ctrl-B / F2 toggles focus between left Sidebar and right Chat
    if (ctrl && matches!(key.code, KeyCode::Char('b') | KeyCode::Char('B'))) || key.code == KeyCode::F(2) {
        app.sidebar_renaming = None;
        if !app.sidebar_visible {
            app.sidebar_visible = true;
            app.config.ui.sidebar_visible = true;
            let _ = app.config.save(&app.paths);
            app.refresh_sidebar_sessions();
            app.focus = FocusPane::Sidebar;
            return;
        }
        app.focus = match app.focus {
            FocusPane::Chat => {
                app.refresh_sidebar_sessions();
                FocusPane::Sidebar
            }
            FocusPane::Sidebar => FocusPane::Chat,
        };
        return;
    }

    // Ctrl shortcuts available everywhere in Normal mode
    if ctrl {
        match key.code {
            KeyCode::Char('p') | KeyCode::Char('P') => {
                app.open_palette();
                return;
            }
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                app.copy_last_response();
                return;
            }
            KeyCode::Char('t') | KeyCode::Char('T') => {
                let lvl = app.thinking.cycle_level();
                app.set_thinking_level(lvl);
                return;
            }
            KeyCode::Char('o') | KeyCode::Char('O') => {
                let expanded = app.thinking.toggle_history();
                app.notify(
                    ToastKind::Info,
                    if expanded { "Detail thinking dibuka" } else { "Detail thinking diringkas" },
                );
                return;
            }
            _ => {}
        }
    }

    // Sidebar focused: switch, create, rename, delete sessions directly!
    if app.focus == FocusPane::Sidebar {
        handle_sidebar_key(app, key);
        return;
    }

    if ctrl {
        match key.code {
            KeyCode::Char('j') | KeyCode::Char('J') => {
                app.insert_char('\n');
                return;
            }
            KeyCode::Char('u') | KeyCode::Char('U') => {
                app.input.clear();
                app.cursor = 0;
                return;
            }
            KeyCode::Char('l') | KeyCode::Char('L') => {
                app.auto_scroll = true;
                return;
            }
            _ => {}
        }
    }

    let completions = app.completions();
    match key.code {
        KeyCode::Esc => {
            if app.streaming {
                app.interrupt_stream();
            } else if !app.input.is_empty() {
                app.input.clear();
                app.cursor = 0;
            }
        }
        KeyCode::Tab => {
            if !completions.is_empty() {
                app.apply_completion();
            }
        }
        KeyCode::Up if !completions.is_empty() => {
            app.completion_selected = app.completion_selected.saturating_sub(1);
        }
        KeyCode::Down if !completions.is_empty() => {
            app.completion_selected = (app.completion_selected + 1).min(completions.len().saturating_sub(1));
        }
        KeyCode::Enter => {
            if shift || alt {
                app.insert_char('\n');
            } else if !completions.is_empty() && app.input.trim().starts_with('/') && !app.input.contains(' ') {
                // If user typed partial slash command like `/set`, complete & submit cleanly if exact else complete.
                let exact = completions.iter().any(|c| c.insert.trim() == app.input.trim());
                if exact {
                    app.submit_input();
                } else {
                    app.apply_completion();
                }
            } else {
                app.submit_input();
            }
        }
        KeyCode::Backspace => app.backspace(),
        KeyCode::Delete => app.delete_forward(),
        KeyCode::Left => app.move_cursor_left(),
        KeyCode::Right => app.move_cursor_right(),
        KeyCode::Home => app.cursor = 0,
        KeyCode::End => {
            if app.input.is_empty() {
                app.auto_scroll = true;
            } else {
                app.cursor = app.input.len();
            }
        }
        KeyCode::PageUp => {
            app.auto_scroll = false;
            app.scroll = app.scroll.saturating_sub(10);
        }
        KeyCode::PageDown => {
            app.scroll = app.scroll.saturating_add(10);
        }
        KeyCode::Up => {
            app.auto_scroll = false;
            app.scroll = app.scroll.saturating_sub(2);
        }
        KeyCode::Down => {
            app.scroll = app.scroll.saturating_add(2);
        }
        KeyCode::Char(c) if !ctrl => app.insert_char(c),
        _ => {}
    }
}

fn handle_sidebar_key(app: &mut App, key: KeyEvent) {
    // Active inline rename inside sidebar
    if app.sidebar_renaming.is_some() {
        match key.code {
            KeyCode::Esc => app.sidebar_renaming = None,
            KeyCode::Backspace => {
                if let Some((_, buf)) = &mut app.sidebar_renaming {
                    buf.pop();
                }
            }
            KeyCode::Enter => {
                if let Some((id, new_title)) = app.sidebar_renaming.take() {
                    app.rename_session_by_id(&id, &new_title);
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some((_, buf)) = &mut app.sidebar_renaming {
                    buf.push(c);
                }
            }
            _ => {}
        }
        return;
    }

    match key.code {
        KeyCode::Esc | KeyCode::Tab => app.focus = FocusPane::Chat,
        KeyCode::Up | KeyCode::Char('k') => app.sidebar_selected = app.sidebar_selected.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => {
            app.sidebar_selected = (app.sidebar_selected + 1).min(app.sidebar_sessions.len().saturating_sub(1));
        }
        KeyCode::Char('[') | KeyCode::Left => app.resize_sidebar(-5),
        KeyCode::Char(']') | KeyCode::Right => app.resize_sidebar(5),
        KeyCode::Char('n') | KeyCode::Char('N') => {
            if let Ok(_) = app.session.new_session(&app.provider_name, &app.model_name) {
                app.rebuild_transcript_from_session();
                app.refresh_sidebar_sessions();
                app.notify(ToastKind::Success, "Sesi baru dibuat");
            }
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            if let Some(target) = app.sidebar_sessions.get(app.sidebar_selected).cloned() {
                app.sidebar_renaming = Some((target.id, target.title));
            }
        }
        KeyCode::Char('d') | KeyCode::Char('D') | KeyCode::Delete => {
            if let Some(target) = app.sidebar_sessions.get(app.sidebar_selected).cloned() {
                let _ = app.session.delete_session(&target.id, &app.provider_name, &app.model_name);
                app.rebuild_transcript_from_session();
                app.refresh_sidebar_sessions();
                app.notify(ToastKind::Info, format!("Sesi '{}' dihapus", target.title));
            }
        }
        KeyCode::Enter => {
            if let Some(target) = app.sidebar_sessions.get(app.sidebar_selected).cloned() {
                match app.session.switch_to(&target.id) {
                    Ok(_) => {
                        app.rebuild_transcript_from_session();
                        app.refresh_sidebar_sessions();
                        app.focus = FocusPane::Chat;
                        app.notify(ToastKind::Success, format!("Pindah ke sesi '{}'", target.title));
                    }
                    Err(e) => app.notify(ToastKind::Error, format!("{e}")),
                }
            }
        }
        _ => {}
    }
}

fn handle_palette_key(app: &mut App, key: KeyEvent) {
    let show_t = app.thinking.visible;
    let lvl = app.thinking.level.as_str().to_string();
    let Overlay::Palette(st) = &mut app.overlay else { return };

    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
        KeyCode::Down => {
            let max = st.filtered(show_t, &lvl).len().saturating_sub(1);
            st.selected = (st.selected + 1).min(max);
        }
        KeyCode::Backspace => {
            st.query.pop();
            st.selected = 0;
        }
        KeyCode::Enter => {
            let items = st.filtered(show_t, &lvl);
            if let Some(item) = items.get(st.selected.min(items.len().saturating_sub(1))) {
                let action = item.action;
                app.execute_palette_action(action);
            } else {
                app.overlay = Overlay::None;
            }
        }
        KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => app.overlay = Overlay::None,
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            st.query.push(c);
            st.selected = 0;
        }
        _ => {}
    }
}

fn handle_settings_key(app: &mut App, key: KeyEvent) {
    // Handle active inline text editor first.
    let in_edit = matches!(&app.overlay, Overlay::Settings(st) if st.edit_mode != SettingsEditMode::None);
    if in_edit {
        match key.code {
            KeyCode::Esc => {
                if let Overlay::Settings(st) = &mut app.overlay {
                    st.edit_mode = SettingsEditMode::None;
                    st.edit_buffer.clear();
                }
            }
            KeyCode::Enter => app.apply_settings_edit(),
            KeyCode::Backspace => {
                if let Overlay::Settings(st) = &mut app.overlay {
                    st.edit_buffer.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Overlay::Settings(st) = &mut app.overlay {
                    st.edit_buffer.push(c);
                }
            }
            _ => {}
        }
        return;
    }

    let tab = match &app.overlay {
        Overlay::Settings(st) => st.tab,
        _ => return,
    };

    // Tab navigation
    match key.code {
        KeyCode::Esc => {
            app.overlay = Overlay::None;
            return;
        }
        KeyCode::Tab | KeyCode::Right => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = st.tab.next();
                st.selected = 0;
            }
            return;
        }
        KeyCode::BackTab | KeyCode::Left => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = st.tab.prev();
                st.selected = 0;
            }
            return;
        }
        KeyCode::Char('1') => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = SettingsTab::ApiKeys;
                st.selected = 0;
            }
            return;
        }
        KeyCode::Char('2') => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = SettingsTab::Memory;
                st.selected = 0;
            }
            return;
        }
        KeyCode::Char('3') => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = SettingsTab::Integrations;
                st.selected = 0;
            }
            return;
        }
        KeyCode::Char('4') => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = SettingsTab::Theme;
                st.selected = 0;
            }
            return;
        }
        KeyCode::Char('5') => {
            if let Overlay::Settings(st) = &mut app.overlay {
                st.tab = SettingsTab::Guide;
                st.selected = 0;
            }
            return;
        }
        _ => {}
    }

    match tab {
        SettingsTab::ApiKeys => {
            let names: Vec<String> = app.config.providers.keys().cloned().collect();
            let Overlay::Settings(st) = &mut app.overlay else { return };
            match key.code {
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => st.selected = (st.selected + 1).min(names.len().saturating_sub(1)),
                KeyCode::Enter => {
                    if let Some(name) = names.get(st.selected).cloned() {
                        st.edit_buffer = app.config.providers.get(&name).and_then(|p| p.api_key.clone()).unwrap_or_default();
                        st.edit_mode = SettingsEditMode::ProviderKey(name);
                    }
                }
                KeyCode::Char('a') => {
                    app.open_add_custom_api(true);
                }
                KeyCode::Char('u') => {
                    if let Some(name) = names.get(st.selected).cloned() {
                        st.edit_buffer = app.config.providers.get(&name).map(|p| p.base_url()).unwrap_or_default();
                        st.edit_mode = SettingsEditMode::ProviderUrl(name);
                    }
                }
                KeyCode::Char('d') => {
                    if let Some(name) = names.get(st.selected).cloned()
                        && let Some(pc) = app.config.providers.get_mut(&name)
                    {
                        pc.api_key = None;
                        let _ = app.config.save(&app.paths);
                        app.notify(ToastKind::Info, format!("Cleared API key for {name}"));
                    }
                }
                KeyCode::Char('x') => {
                    const BUILTINS: [&str; 6] = ["anthropic", "openai", "google", "mistral", "ollama", "custom"];
                    if let Some(name) = names.get(st.selected).cloned() {
                        if BUILTINS.contains(&name.as_str()) {
                            app.notify(ToastKind::Warning, format!("Provider bawaan '{name}' tidak bisa dihapus"));
                        } else {
                            app.config.providers.remove(&name);
                            if app.provider_name == name {
                                app.provider_name = "anthropic".into();
                                app.config.defaults.provider = "anthropic".into();
                            }
                            let _ = app.config.save(&app.paths);
                            st.selected = st.selected.saturating_sub(1);
                            app.notify(ToastKind::Info, format!("Custom API '{name}' dihapus"));
                        }
                    }
                }
                _ => {}
            }
        }
        SettingsTab::Memory => {
            let filter = match &app.overlay {
                Overlay::Settings(st) => st.memory_filter.to_ascii_lowercase(),
                _ => String::new(),
            };
            let filtered_ids: Vec<(String, String)> = app
                .memory
                .entries()
                .iter()
                .rev()
                .filter(|e| filter.is_empty() || e.content.to_ascii_lowercase().contains(&filter) || e.source.to_ascii_lowercase().contains(&filter))
                .map(|e| (e.id.clone(), e.content.clone()))
                .collect();

            let Overlay::Settings(st) = &mut app.overlay else { return };
            match key.code {
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => st.selected = (st.selected + 1).min(filtered_ids.len().saturating_sub(1)),
                KeyCode::Char('/') => {
                    st.edit_buffer = st.memory_filter.clone();
                    st.edit_mode = SettingsEditMode::MemoryFilter;
                }
                KeyCode::Char('a') => {
                    st.edit_buffer.clear();
                    st.edit_mode = SettingsEditMode::MemoryAdd;
                }
                KeyCode::Char('e') | KeyCode::Enter => {
                    if let Some((id, content)) = filtered_ids.get(st.selected).cloned() {
                        st.edit_buffer = content;
                        st.edit_mode = SettingsEditMode::MemoryEdit(id);
                    }
                }
                KeyCode::Char('d') => {
                    if let Some((id, _)) = filtered_ids.get(st.selected).cloned() {
                        match app.memory.delete(&id) {
                            Ok(true) => app.notify(ToastKind::Success, "Deleted memory entry"),
                            Ok(false) => {}
                            Err(e) => app.notify(ToastKind::Error, format!("{e}")),
                        }
                    }
                }
                _ => {}
            }
        }
        SettingsTab::Integrations => {
            let Overlay::Settings(st) = &mut app.overlay else { return };
            let idx = st.selected.min(IntegrationKind::ALL.len() - 1);
            let kind = IntegrationKind::ALL[idx];
            match key.code {
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => st.selected = (st.selected + 1).min(IntegrationKind::ALL.len() - 1),
                KeyCode::Enter => {
                    st.edit_buffer.clear();
                    st.edit_mode = SettingsEditMode::IntegrationToken(kind);
                }
                KeyCode::Char('o') => {
                    app.trigger_integration_oauth(kind);
                }
                KeyCode::Char('d') => {
                    if let Some(ic) = app.config.integrations.get_mut(kind.id()) {
                        ic.token = None;
                        ic.account = None;
                        ic.connected_at = None;
                        let _ = app.config.save(&app.paths);
                        app.notify(ToastKind::Info, format!("Disconnected {}", kind.label()));
                    }
                }
                _ => {}
            }
        }
        SettingsTab::Theme => {
            let Overlay::Settings(st) = &mut app.overlay else { return };
            match key.code {
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => st.selected = (st.selected + 1).min(5),
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let sel = st.selected;
                    match sel {
                        0 => {
                            let next = if app.config.defaults.theme == "dark" { "light" } else { "dark" };
                            app.config.defaults.theme = next.to_string();
                            app.theme = Theme::by_name(next);
                            let _ = app.config.save(&app.paths);
                            app.notify(ToastKind::Success, format!("Tema diubah ke {next}"));
                        }
                        1 => {
                            let on = app.thinking.toggle_visibility();
                            app.config.defaults.show_thinking = on;
                            let _ = app.config.save(&app.paths);
                            app.notify(
                                ToastKind::Success,
                                if on { "Tampilan AI Thinking: ON" } else { "Tampilan AI Thinking: OFF" },
                            );
                        }
                        2 => {
                            app.toggle_sidebar();
                        }
                        3 => {
                            app.config.agent.confirm_shell = !app.config.agent.confirm_shell;
                            let _ = app.config.save(&app.paths);
                        }
                        4 => {
                            app.config.memory.auto_extract = !app.config.memory.auto_extract;
                            let _ = app.config.save(&app.paths);
                        }
                        5 => {
                            app.config.ui.mouse = !app.config.ui.mouse;
                            let _ = app.config.save(&app.paths);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        SettingsTab::Guide => {
            let Overlay::Settings(st) = &mut app.overlay else { return };
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => st.guide_scroll = st.guide_scroll.saturating_sub(2),
                KeyCode::Down | KeyCode::Char('j') => st.guide_scroll = st.guide_scroll.saturating_add(2),
                KeyCode::PageUp => st.guide_scroll = st.guide_scroll.saturating_sub(10),
                KeyCode::PageDown => st.guide_scroll = st.guide_scroll.saturating_add(10),
                KeyCode::Home => st.guide_scroll = 0,
                _ => {}
            }
        }
    }
}

fn handle_model_picker_key(app: &mut App, key: KeyEvent) {
    let custom_active = matches!(&app.overlay, Overlay::ModelPicker(st) if st.custom_input.is_some());
    if custom_active {
        match key.code {
            KeyCode::Esc => {
                if let Overlay::ModelPicker(st) = &mut app.overlay {
                    st.custom_input = None;
                }
            }
            KeyCode::Backspace => {
                if let Overlay::ModelPicker(st) = &mut app.overlay
                    && let Some(buf) = &mut st.custom_input
                {
                    buf.pop();
                }
            }
            KeyCode::Enter => {
                let picked = if let Overlay::ModelPicker(st) = &mut app.overlay {
                    let prov = st.entries.get(st.selected).map(|(p, _)| p.clone()).unwrap_or_else(|| "custom".into());
                    let m = st.custom_input.take().unwrap_or_default().trim().to_string();
                    if m.is_empty() { None } else { Some((prov, m, st.thinking)) }
                } else {
                    None
                };
                if let Some((p, m, t)) = picked {
                    app.overlay = Overlay::None;
                    app.select_model(p, m, t);
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Overlay::ModelPicker(st) = &mut app.overlay
                    && let Some(buf) = &mut st.custom_input
                {
                    buf.push(c);
                }
            }
            _ => {}
        }
        return;
    }

    let Overlay::ModelPicker(st) = &mut app.overlay else { return };
    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
        KeyCode::Down => st.selected = (st.selected + 1).min(st.entries.len().saturating_sub(1)),
        KeyCode::Left => {
            st.thinking = match st.thinking {
                ThinkingLevel::Low => ThinkingLevel::High,
                ThinkingLevel::Medium => ThinkingLevel::Low,
                ThinkingLevel::High => ThinkingLevel::Medium,
            };
        }
        KeyCode::Right => {
            st.thinking = match st.thinking {
                ThinkingLevel::Low => ThinkingLevel::Medium,
                ThinkingLevel::Medium => ThinkingLevel::High,
                ThinkingLevel::High => ThinkingLevel::Low,
            };
        }
        KeyCode::Char('c') => {
            st.custom_input = Some(String::new());
        }
        KeyCode::Enter => {
            if let Some((prov, model)) = st.entries.get(st.selected).cloned() {
                if model.starts_with("(custom") {
                    st.custom_input = Some(String::new());
                } else {
                    let t = st.thinking;
                    app.overlay = Overlay::None;
                    app.select_model(prov, model, t);
                }
            }
        }
        _ => {}
    }
}

fn handle_add_custom_api_key(app: &mut App, key: KeyEvent) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

    // Quick form-wide shortcuts: Ctrl-T runs Test API, Ctrl-S confirms & saves
    if ctrl && matches!(key.code, KeyCode::Char('t') | KeyCode::Char('T')) {
        app.trigger_custom_api_test();
        return;
    }
    if ctrl && matches!(key.code, KeyCode::Char('s') | KeyCode::Char('S')) {
        app.save_custom_api();
        return;
    }

    let focus = match &app.overlay {
        Overlay::AddCustomApi(st) => st.focus,
        _ => return,
    };

    match key.code {
        KeyCode::Esc => {
            let back_settings = matches!(&app.overlay, Overlay::AddCustomApi(st) if st.return_to_settings);
            app.overlay = if back_settings {
                let mut s = SettingsState::default();
                s.tab = SettingsTab::ApiKeys;
                Overlay::Settings(s)
            } else {
                Overlay::None
            };
        }
        KeyCode::Tab | KeyCode::Down => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.focus = st.focus.next();
            }
        }
        KeyCode::BackTab | KeyCode::Up => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.focus = st.focus.prev();
            }
        }
        KeyCode::Left if matches!(focus, CustomApiField::SaveButton) => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.focus = CustomApiField::TestButton;
            }
        }
        KeyCode::Right if matches!(focus, CustomApiField::TestButton) => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.focus = CustomApiField::SaveButton;
            }
        }
        KeyCode::Enter => match focus {
            CustomApiField::TestButton => app.trigger_custom_api_test(),
            CustomApiField::SaveButton => app.save_custom_api(),
            CustomApiField::SetActive => {
                if let Overlay::AddCustomApi(st) = &mut app.overlay {
                    st.set_active = !st.set_active;
                }
            }
            _ => {
                if let Overlay::AddCustomApi(st) = &mut app.overlay {
                    st.focus = st.focus.next();
                }
            }
        },
        KeyCode::Char(' ') if focus == CustomApiField::SetActive => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.set_active = !st.set_active;
            }
        }
        KeyCode::Char(' ') if focus == CustomApiField::TestButton => app.trigger_custom_api_test(),
        KeyCode::Char(' ') if focus == CustomApiField::SaveButton => app.save_custom_api(),
        KeyCode::Backspace => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.validation_error = None;
                match st.focus {
                    CustomApiField::Name => {
                        st.name.pop();
                    }
                    CustomApiField::BaseUrl => {
                        st.base_url.pop();
                    }
                    CustomApiField::ApiKey => {
                        st.api_key.pop();
                    }
                    CustomApiField::DefaultModel => {
                        st.default_model.pop();
                    }
                    _ => {}
                }
            }
        }
        KeyCode::Char(c) if !ctrl => {
            if let Overlay::AddCustomApi(st) = &mut app.overlay {
                st.validation_error = None;
                match st.focus {
                    CustomApiField::Name => st.name.push(c),
                    CustomApiField::BaseUrl => st.base_url.push(c),
                    CustomApiField::ApiKey => st.api_key.push(c),
                    CustomApiField::DefaultModel => st.default_model.push(c),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn handle_session_picker_key(app: &mut App, key: KeyEvent) {
    let renaming_active = matches!(&app.overlay, Overlay::SessionPicker(st) if st.renaming.is_some());
    if renaming_active {
        match key.code {
            KeyCode::Esc => {
                if let Overlay::SessionPicker(st) = &mut app.overlay {
                    st.renaming = None;
                }
            }
            KeyCode::Backspace => {
                if let Overlay::SessionPicker(st) = &mut app.overlay
                    && let Some((_, buf)) = &mut st.renaming
                {
                    buf.pop();
                }
            }
            KeyCode::Enter => {
                let data = if let Overlay::SessionPicker(st) = &mut app.overlay { st.renaming.take() } else { None };
                if let Some((id, title)) = data {
                    app.rename_session_by_id(&id, &title);
                    if let Overlay::SessionPicker(st) = &mut app.overlay {
                        st.sessions = app.session.list().unwrap_or_default();
                    }
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Overlay::SessionPicker(st) = &mut app.overlay
                    && let Some((_, buf)) = &mut st.renaming
                {
                    buf.push(c);
                }
            }
            _ => {}
        }
        return;
    }

    let Overlay::SessionPicker(st) = &mut app.overlay else { return };
    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
        KeyCode::Down => st.selected = (st.selected + 1).min(st.sessions.len().saturating_sub(1)),
        KeyCode::Char('n') | KeyCode::Char('N') => {
            app.overlay = Overlay::None;
            if let Ok(_) = app.session.new_session(&app.provider_name, &app.model_name) {
                app.rebuild_transcript_from_session();
                app.refresh_sidebar_sessions();
                app.notify(ToastKind::Success, "Sesi baru dibuat");
            }
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            if let Some(target) = st.sessions.get(st.selected).cloned() {
                st.renaming = Some((target.id, target.title));
            }
        }
        KeyCode::Char('d') | KeyCode::Char('D') | KeyCode::Delete => {
            if let Some(target) = st.sessions.get(st.selected).cloned() {
                let _ = app.session.delete_session(&target.id, &app.provider_name, &app.model_name);
                st.sessions = app.session.list().unwrap_or_default();
                st.selected = st.selected.min(st.sessions.len().saturating_sub(1));
                app.rebuild_transcript_from_session();
                app.refresh_sidebar_sessions();
                app.notify(ToastKind::Info, format!("Sesi '{}' dihapus", target.title));
            }
        }
        KeyCode::Enter => {
            if let Some(target) = st.sessions.get(st.selected).cloned() {
                app.overlay = Overlay::None;
                match app.session.switch_to(&target.id) {
                    Ok(_) => {
                        app.rebuild_transcript_from_session();
                        app.refresh_sidebar_sessions();
                        app.notify(ToastKind::Success, format!("Pindah ke sesi '{}'", target.title));
                    }
                    Err(e) => app.notify(ToastKind::Error, format!("{e}")),
                }
            }
        }
        _ => {}
    }
}

fn handle_add_skill_key(app: &mut App, key: KeyEvent) {
    let busy = matches!(&app.overlay, Overlay::AddSkill(st) if st.busy);
    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Enter if !busy => app.trigger_add_skill_install(),
        KeyCode::Backspace if !busy => {
            if let Overlay::AddSkill(st) = &mut app.overlay {
                st.url.pop();
            }
        }
        KeyCode::Char(c) if !busy && !key.modifiers.contains(KeyModifiers::CONTROL) => {
            if let Overlay::AddSkill(st) = &mut app.overlay {
                st.url.push(c);
            }
        }
        _ => {}
    }
}

fn handle_skills_manager_key(app: &mut App, key: KeyEvent) {
    let is_editing = matches!(&app.overlay, Overlay::SkillsManager(st) if st.editing.is_some());
    if is_editing {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('s') | KeyCode::Char('S')) {
            let save_data = if let Overlay::SkillsManager(st) = &mut app.overlay { st.editing.take() } else { None };
            if let Some((slug, content)) = save_data {
                match app.skills.save_manual(&slug, &content) {
                    Ok(_) => {
                        if let Overlay::SkillsManager(st) = &mut app.overlay {
                            st.skills = app.skills.list().unwrap_or_default();
                            st.preview_content = Some(content);
                        }
                        app.notify(ToastKind::Success, format!("Saved skill @{slug}"));
                    }
                    Err(e) => app.notify(ToastKind::Error, format!("{e}")),
                }
            }
            return;
        }
        let Overlay::SkillsManager(st) = &mut app.overlay else { return };
        match key.code {
            KeyCode::Esc => st.editing = None,
            KeyCode::Enter => {
                if let Some((_, buf)) = &mut st.editing {
                    buf.push('\n');
                }
            }
            KeyCode::Backspace => {
                if let Some((_, buf)) = &mut st.editing {
                    buf.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some((_, buf)) = &mut st.editing {
                    buf.push(c);
                }
            }
            _ => {}
        }
        return;
    }

    let Overlay::SkillsManager(st) = &mut app.overlay else { return };
    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Up => {
            st.selected = st.selected.saturating_sub(1);
            st.preview_content = st
                .skills
                .get(st.selected)
                .and_then(|s| app.skills.load(&s.slug).ok().flatten())
                .map(|l| l.content);
        }
        KeyCode::Down => {
            st.selected = (st.selected + 1).min(st.skills.len().saturating_sub(1));
            st.preview_content = st
                .skills
                .get(st.selected)
                .and_then(|s| app.skills.load(&s.slug).ok().flatten())
                .map(|l| l.content);
        }
        KeyCode::Char('a') => {
            app.overlay = Overlay::AddSkill(AddSkillState { url: String::new(), busy: false, feedback: None });
        }
        KeyCode::Char('e') | KeyCode::Enter => {
            if let Some(s) = st.skills.get(st.selected).cloned() {
                let content = app.skills.load(&s.slug).ok().flatten().map(|l| l.content).unwrap_or_default();
                st.editing = Some((s.slug, content));
            }
        }
        KeyCode::Char('d') => {
            if let Some(s) = st.skills.get(st.selected).cloned() {
                match app.skills.delete(&s.slug) {
                    Ok(()) => {
                        st.skills = app.skills.list().unwrap_or_default();
                        st.selected = st.selected.min(st.skills.len().saturating_sub(1));
                        st.preview_content = st
                            .skills
                            .get(st.selected)
                            .and_then(|r| app.skills.load(&r.slug).ok().flatten())
                            .map(|l| l.content);
                        app.notify(ToastKind::Info, format!("Removed skill @{}", s.slug));
                    }
                    Err(e) => app.notify(ToastKind::Error, format!("{e}")),
                }
            }
        }
        _ => {}
    }
}

fn handle_git_menu_key(app: &mut App, key: KeyEvent) {
    let Overlay::GitMenu(st) = &mut app.overlay else { return };
    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
        KeyCode::Down => st.selected = (st.selected + 1).min(3),
        KeyCode::Enter => {
            let sel = st.selected;
            match sel {
                0 => app.run_git_view("status"),
                1 => app.run_git_view("diff"),
                2 => app.open_git_commit(),
                3 => app.run_git_view("log"),
                _ => {}
            }
        }
        _ => {}
    }
}

fn handle_git_commit_key(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('g') | KeyCode::Char('G')) {
        app.trigger_ai_commit_message();
        return;
    }
    let Overlay::GitCommit(st) = &mut app.overlay else { return };
    match key.code {
        KeyCode::Esc => app.overlay = Overlay::None,
        KeyCode::Tab => st.stage_all = !st.stage_all,
        KeyCode::Backspace => {
            st.message.pop();
        }
        KeyCode::Enter => {
            let msg = st.message.trim().to_string();
            let stage_all = st.stage_all;
            if msg.is_empty() {
                app.notify(ToastKind::Warning, "Enter a commit message or press Ctrl-G to generate one");
                return;
            }
            match git_ops::commit(&app.workdir, &msg, stage_all, &app.config.git) {
                Ok(hash) => {
                    app.overlay = Overlay::None;
                    app.notify(ToastKind::Success, format!("Committed {hash}: {}", crate::util::first_line(&msg)));
                }
                Err(e) => app.notify(ToastKind::Error, format!("{e}")),
            }
        }
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => st.message.push(c),
        _ => {}
    }
}

fn handle_git_output_key(app: &mut App, key: KeyEvent) {
    let Overlay::GitOutput(st) = &mut app.overlay else { return };
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.overlay = Overlay::None,
        KeyCode::Up | KeyCode::Char('k') => st.scroll = st.scroll.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => st.scroll = st.scroll.saturating_add(1),
        KeyCode::PageUp => st.scroll = st.scroll.saturating_sub(12),
        KeyCode::PageDown => st.scroll = st.scroll.saturating_add(12),
        _ => {}
    }
}
