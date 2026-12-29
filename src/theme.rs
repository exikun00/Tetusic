use std::io::IsTerminal;

use ratatui::style::{Color, Modifier, Style};

// Purple-accent palette for Tetusic TUI
pub const ACCENT: Color = Color::Rgb(139, 44, 245);        // #8B2CF5 Tetusic icon purple
pub const ACCENT_LIGHT: Color = Color::Rgb(183, 126, 252); // #B77EFC lavender
pub const ACCENT_SOFT: Color = Color::Rgb(233, 213, 255);  // #E9D5FF soft lilac
pub const ACCENT_DIM: Color = Color::Rgb(91, 27, 166);     // #5B1BA6 deep purple
pub const SELECTION_BG: Color = Color::Rgb(42, 14, 84);    // #2A0E54 dark purple highlight
pub const HEADER_BG: Color = Color::Rgb(21, 10, 38);       // #150A26 dark violet header
pub const MODAL_BG: Color = Color::Rgb(18, 9, 32);         // #120920 modal surface

pub const PROFILE_ALBUM: Color = Color::Rgb(139, 44, 245);  // #8B2CF5 purple
pub const PROFILE_SINGLE: Color = Color::Rgb(232, 121, 249); // #E879F9 fuchsia
pub const PROFILE_MIX: Color = Color::Rgb(129, 140, 248);   // #818CF8 indigo
pub const PROFILE_DISCOGRAPHY: Color = Color::Rgb(56, 189, 248); // #38BDF8 sky cyan

pub const STATUS_OK: Color = Color::Rgb(52, 211, 153);      // #34D399 emerald
pub const STATUS_PENDING: Color = Color::Rgb(251, 191, 36); // #FBBF24 amber
pub const STATUS_EXCLUDED: Color = Color::Rgb(248, 113, 113); // #F87171 coral red
pub const STATUS_INFO: Color = Color::Rgb(129, 140, 248);   // #818CF8 indigo

pub const TEXT_PRIMARY: Color = Color::Rgb(229, 231, 235);  // #E5E7EB soft white
pub const TEXT_MUTED: Color = Color::Rgb(156, 163, 175);    // #9CA3AF muted gray
pub const BORDER_INACTIVE: Color = Color::Rgb(75, 85, 99);  // #4B5563 slate border

pub fn border_style(active: bool) -> Style {
    if active {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(BORDER_INACTIVE)
    }
}

pub fn title_style(active: bool) -> Style {
    if active {
        Style::default()
            .fg(ACCENT_LIGHT)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(TEXT_MUTED)
    }
}

pub fn selected_row_style() -> Style {
    Style::default()
        .bg(SELECTION_BG)
        .fg(ACCENT_SOFT)
        .add_modifier(Modifier::BOLD)
}

// ANSI styling for CLI output (honors NO_COLOR and TTY detection)
pub fn use_ansi_color() -> bool {
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    std::io::stdout().is_terminal()
}

pub fn ansi_purple(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[38;2;139;44;245m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn ansi_lavender_bold(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[1;38;2;192;132;252m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn ansi_green(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[38;2;52;211;153m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn ansi_yellow(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[38;2;251;191;36m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn ansi_red(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[38;2;248;113;113m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn ansi_indigo(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[38;2;129;140;248m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

pub fn ansi_muted(text: &str) -> String {
    if use_ansi_color() {
        format!("\x1b[38;2;156;163;175m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}
