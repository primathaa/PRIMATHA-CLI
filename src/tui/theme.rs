//! Color palette & theme definitions.
//! Default Dark theme uses pastel purple `#C9A8E0`, `#2D2D2D` bg, `#1E1E1E` panel, `#A5A5A5` muted.

use ratatui::style::Color;

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    #[allow(dead_code)]
    pub name: &'static str,
    pub accent: Color,
    pub accent_dim: Color,
    pub bg: Color,
    pub panel: Color,
    pub surface: Color,
    pub border: Color,
    pub border_focus: Color,
    pub text: Color,
    pub muted: Color,
    pub user_fg: Color,
    pub user_bg: Color,
    pub ai_bg: Color,
    pub ai_code_bg: Color,
    pub thinking_fg: Color,
    pub thinking_bg: Color,
    pub badge_file: Color,
    pub badge_shell: Color,
    pub badge_patch: Color,
    pub badge_git: Color,
    pub badge_api: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub selection_bg: Color,
}

impl Theme {
    pub const DARK: Theme = Theme {
        name: "dark",
        accent: Color::Rgb(0xC9, 0xA8, 0xE0),       // #C9A8E0 pastel purple
        accent_dim: Color::Rgb(0x8E, 0x6E, 0xA8),
        bg: Color::Rgb(0x2D, 0x2D, 0x2D),           // #2D2D2D
        panel: Color::Rgb(0x1E, 0x1E, 0x1E),        // #1E1E1E
        surface: Color::Rgb(0x25, 0x25, 0x28),
        border: Color::Rgb(0x44, 0x44, 0x4A),
        border_focus: Color::Rgb(0xC9, 0xA8, 0xE0),
        text: Color::Rgb(0xEC, 0xEC, 0xEE),
        muted: Color::Rgb(0xA5, 0xA5, 0xA5),        // #A5A5A5
        user_fg: Color::Rgb(0xF7, 0xF5, 0xFA),
        user_bg: Color::Rgb(0x38, 0x2F, 0x42),      // subtle pastel-purple tint for User chat
        ai_bg: Color::Rgb(0x21, 0x21, 0x26),        // deep charcoal panel for AI chat
        ai_code_bg: Color::Rgb(0x18, 0x18, 0x1C),
        thinking_fg: Color::Rgb(0xB8, 0xA8, 0xCC),
        thinking_bg: Color::Rgb(0x26, 0x22, 0x2E),
        badge_file: Color::Rgb(0x8A, 0xCE, 0xE8),
        badge_shell: Color::Rgb(0xF6, 0xC1, 0x77),
        badge_patch: Color::Rgb(0x81, 0xC9, 0x95),
        badge_git: Color::Rgb(0xC9, 0xA8, 0xE0),
        badge_api: Color::Rgb(0xF2, 0x99, 0xB8),
        success: Color::Rgb(0x81, 0xC9, 0x95),
        warning: Color::Rgb(0xFD, 0xD6, 0x63),
        error: Color::Rgb(0xF2, 0x8B, 0x82),
        selection_bg: Color::Rgb(0x3B, 0x32, 0x46),
    };

    pub const LIGHT: Theme = Theme {
        name: "light",
        accent: Color::Rgb(0x7B, 0x4E, 0xA3),
        accent_dim: Color::Rgb(0xA5, 0x7E, 0xC7),
        bg: Color::Rgb(0xF5, 0xF4, 0xF8),
        panel: Color::Rgb(0xFF, 0xFF, 0xFF),
        surface: Color::Rgb(0xEC, 0xEA, 0xF2),
        border: Color::Rgb(0xCF, 0xCA, 0xDC),
        border_focus: Color::Rgb(0x7B, 0x4E, 0xA3),
        text: Color::Rgb(0x1E, 0x1E, 0x24),
        muted: Color::Rgb(0x68, 0x68, 0x74),
        user_fg: Color::Rgb(0x12, 0x12, 0x18),
        user_bg: Color::Rgb(0xE9, 0xE0, 0xF5),      // soft lavender tint for User chat
        ai_bg: Color::Rgb(0xFF, 0xFF, 0xFF),        // clean white card for AI chat
        ai_code_bg: Color::Rgb(0xEF, 0xED, 0xF4),
        thinking_fg: Color::Rgb(0x5E, 0x52, 0x70),
        thinking_bg: Color::Rgb(0xF2, 0xEE, 0xF8),
        badge_file: Color::Rgb(0x1A, 0x6E, 0x8E),
        badge_shell: Color::Rgb(0xA8, 0x64, 0x00),
        badge_patch: Color::Rgb(0x1D, 0x7A, 0x43),
        badge_git: Color::Rgb(0x7B, 0x4E, 0xA3),
        badge_api: Color::Rgb(0xB3, 0x35, 0x67),
        success: Color::Rgb(0x1D, 0x7A, 0x43),
        warning: Color::Rgb(0xA8, 0x64, 0x00),
        error: Color::Rgb(0xC5, 0x22, 0x1F),
        selection_bg: Color::Rgb(0xE8, 0xDC, 0xF4),
    };

    pub fn by_name(name: &str) -> Theme {
        if name.eq_ignore_ascii_case("light") { Self::LIGHT } else { Self::DARK }
    }
}
