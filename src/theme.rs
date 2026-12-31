//! Termite theme presets (Dark, Light, High Contrast) and ANSI color resolution.

use std::sync::OnceLock;

use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{
    AnyView, App, Hsla, Render, Rgba, SharedString, Window, div, prelude::*, px, rgb, rgba,
};
use parking_lot::RwLock;

use crate::config::ThemePreset;

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub bg_window: Rgba,
    pub bg_pane: Rgba,
    pub bg_block: Rgba,
    pub bg_block_header: Rgba,
    pub bg_input: Rgba,
    pub bg_tab_active: Rgba,
    pub bg_tab_hover: Rgba,
    pub bg_elevated: Rgba,
    pub bg_surface: Rgba,
    pub border_subtle: Rgba,
    pub border_strong: Rgba,
    pub border_focus: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
    pub selection: Rgba,
    pub cursor: Rgba,
    pub syn_command: Rgba,
    pub syn_flag: Rgba,
    pub syn_string: Rgba,
    pub syn_operator: Rgba,
    pub syn_comment: Rgba,
    pub ansi: [Rgba; 16],
    pub is_light: bool,
}

impl Theme {
    pub fn preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::Dark => Self::dark(),
            ThemePreset::Light => Self::light(),
            ThemePreset::HighContrast => Self::high_contrast(),
        }
    }

    pub fn dark() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            bg_window: rgba(0x16181DC4),
            #[cfg(not(target_os = "macos"))]
            bg_window: rgb(0x16181D),
            bg_pane: rgba(0x00000000),
            bg_block: rgb(0x1B1F27),
            bg_block_header: rgba(0x3B82F614),
            #[cfg(target_os = "macos")]
            bg_input: rgba(0x12141AB8),
            #[cfg(not(target_os = "macos"))]
            bg_input: rgb(0x12141A),
            #[cfg(target_os = "macos")]
            bg_tab_active: rgba(0x272B34CC),
            #[cfg(not(target_os = "macos"))]
            bg_tab_active: rgb(0x272B34),
            #[cfg(target_os = "macos")]
            bg_tab_hover: rgba(0x23273099),
            #[cfg(not(target_os = "macos"))]
            bg_tab_hover: rgb(0x232730),
            bg_elevated: rgb(0x181C24),
            bg_surface: rgb(0x13161D),
            border_subtle: rgba(0x3A415088),
            border_strong: rgb(0x363E4F),
            border_focus: rgb(0x3B82F6),
            text_primary: rgb(0xECEFF4),
            text_secondary: rgb(0xB4BCCB),
            text_muted: rgb(0x94A0B4),
            accent: rgb(0x3B82F6),
            accent_text: rgb(0x93C5FD),
            success: rgb(0x57C478),
            danger: rgb(0xE06C75),
            selection: rgba(0x3B82F640),
            cursor: rgb(0x60A5FA),
            syn_command: rgb(0x6BD28A),
            syn_flag: rgb(0x60A5FA),
            syn_string: rgb(0xE5B567),
            syn_operator: rgb(0xE07A82),
            syn_comment: rgb(0x8B95AA),
            ansi: [
                // Normal 0..8
                rgb(0x434C5E), // black
                rgb(0xE06C75), // red
                rgb(0x57C478), // green
                rgb(0xE5B567), // yellow
                rgb(0x60A5FA), // blue
                rgb(0xC084FC), // magenta
                rgb(0x56B6C2), // cyan
                rgb(0xD8DEE9), // white
                // Bright 8..16
                rgb(0x8B95A8), // bright black
                rgb(0xEE8A92), // bright red
                rgb(0x78D994), // bright green
                rgb(0xF2C266), // bright yellow
                rgb(0x93C5FD), // bright blue
                rgb(0xD89CE8), // bright magenta
                rgb(0x76CFD9), // bright cyan
                rgb(0xF8FAFC), // bright white
            ],
            is_light: false,
        }
    }

    pub fn light() -> Self {
        Self {
            bg_window: rgb(0xF6F8FA),
            bg_pane: rgb(0xFFFFFF),
            bg_block: rgb(0xFFFFFF),
            bg_block_header: rgba(0x2563EB12),
            bg_input: rgb(0xEEF2F6),
            bg_tab_active: rgb(0xFFFFFF),
            bg_tab_hover: rgb(0xE5EAF2),
            bg_elevated: rgb(0xFFFFFF),
            bg_surface: rgb(0xEDF1F7),
            border_subtle: rgb(0xCBD5E1),
            border_strong: rgb(0x94A3B8),
            border_focus: rgb(0x2563EB),
            text_primary: rgb(0x0F172A),
            text_secondary: rgb(0x334155),
            text_muted: rgb(0x475569),
            accent: rgb(0x2563EB),
            accent_text: rgb(0x1D4ED8),
            success: rgb(0x15803D),
            danger: rgb(0xDC2626),
            selection: rgba(0x2563EB33),
            cursor: rgb(0x2563EB),
            syn_command: rgb(0x15803D),
            syn_flag: rgb(0x1D4ED8),
            syn_string: rgb(0xB45309),
            syn_operator: rgb(0xBE123C),
            syn_comment: rgb(0x475569),
            ansi: [
                // Normal 0..8
                rgb(0x0F172A), // black
                rgb(0xB91C1C), // red
                rgb(0x15803D), // green
                rgb(0xA16207), // yellow
                rgb(0x1D4ED8), // blue
                rgb(0x7E22CE), // magenta
                rgb(0x0E7490), // cyan
                rgb(0x334155), // white
                // Bright 8..16
                rgb(0x475569), // bright black
                rgb(0xDC2626), // bright red
                rgb(0x166534), // bright green
                rgb(0x92400E), // bright yellow
                rgb(0x2563EB), // bright blue
                rgb(0x9333EA), // bright magenta
                rgb(0x0369A1), // bright cyan
                rgb(0x1E293B), // bright white
            ],
            is_light: true,
        }
    }

    pub fn high_contrast() -> Self {
        Self {
            bg_window: rgb(0x0B0D12),
            bg_pane: rgb(0x0B0D12),
            bg_block: rgb(0x11141C),
            bg_block_header: rgba(0x60A5FA1E),
            bg_input: rgb(0x090B10),
            bg_tab_active: rgb(0x1E2433),
            bg_tab_hover: rgb(0x171C28),
            bg_elevated: rgb(0x141822),
            bg_surface: rgb(0x0D1017),
            border_subtle: rgb(0x64748B),
            border_strong: rgb(0x94A3B8),
            border_focus: rgb(0x60A5FA),
            text_primary: rgb(0xFFFFFF),
            text_secondary: rgb(0xE2E8F0),
            text_muted: rgb(0xCBD5E1),
            accent: rgb(0x60A5FA),
            accent_text: rgb(0xBFDBFE),
            success: rgb(0x4ADE80),
            danger: rgb(0xF87171),
            selection: rgba(0x60A5FA55),
            cursor: rgb(0x93C5FD),
            syn_command: rgb(0x4ADE80),
            syn_flag: rgb(0x93C5FD),
            syn_string: rgb(0xFCD34D),
            syn_operator: rgb(0xFCA5A5),
            syn_comment: rgb(0xB0BCCF),
            ansi: [
                // Normal 0..8
                rgb(0x64748B), // black
                rgb(0xFCA5A5), // red
                rgb(0x86EFAC), // green
                rgb(0xFDE047), // yellow
                rgb(0x93C5FD), // blue
                rgb(0xE9D5FF), // magenta
                rgb(0x67E8F9), // cyan
                rgb(0xF1F5F9), // white
                // Bright 8..16
                rgb(0xA8B3C5), // bright black
                rgb(0xFECACA), // bright red
                rgb(0xBBF7D0), // bright green
                rgb(0xFEF08A), // bright yellow
                rgb(0xBFDBFE), // bright blue
                rgb(0xF3E8FF), // bright magenta
                rgb(0xA5F3FC), // bright cyan
                rgb(0xFFFFFF), // bright white
            ],
            is_light: false,
        }
    }

    pub fn hover_overlay(&self) -> Rgba {
        if self.is_light {
            rgba(0x0000000E)
        } else {
            rgba(0xFFFFFF12)
        }
    }

    pub fn subtle_fill(&self) -> Rgba {
        if self.is_light {
            rgba(0x00000008)
        } else {
            rgba(0xFFFFFF0D)
        }
    }

    pub fn accent_fill(&self) -> Rgba {
        if self.is_light {
            rgba(0x2563EB20)
        } else {
            rgba(0x3B82F626)
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

fn mono_font_override_slot() -> &'static RwLock<Option<SharedString>> {
    static MONO_FONT_OVERRIDE: OnceLock<RwLock<Option<SharedString>>> = OnceLock::new();
    MONO_FONT_OVERRIDE.get_or_init(|| RwLock::new(None))
}

pub fn default_mono_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

pub fn set_mono_font_override(family: Option<&str>) {
    let next = family
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| SharedString::from(s.to_string()));
    *mono_font_override_slot().write() = next;
}

pub fn mono_font_family() -> SharedString {
    if let Some(custom) = mono_font_override_slot().read().clone() {
        custom
    } else {
        SharedString::from(default_mono_font_family())
    }
}

pub fn ui_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        ".SystemUIFont"
    }
    #[cfg(target_os = "windows")]
    {
        "Segoe UI"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "sans-serif"
    }
}

pub fn resolve_color(color: Color, is_fg: bool, theme: &Theme) -> Hsla {
    match color {
        Color::Spec(Rgb { r, g, b }) => Hsla::from(rgba(
            ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xFF,
        )),
        Color::Indexed(idx) => resolve_indexed(idx, theme),
        Color::Named(named) => resolve_named(named, is_fg, theme),
    }
}

fn dim_rgba(c: Rgba) -> Hsla {
    let mut h: Hsla = c.into();
    h.l *= 0.72;
    h
}

fn resolve_named(named: NamedColor, is_fg: bool, theme: &Theme) -> Hsla {
    match named {
        NamedColor::Black => theme.ansi[0].into(),
        NamedColor::Red => theme.ansi[1].into(),
        NamedColor::Green => theme.ansi[2].into(),
        NamedColor::Yellow => theme.ansi[3].into(),
        NamedColor::Blue => theme.ansi[4].into(),
        NamedColor::Magenta => theme.ansi[5].into(),
        NamedColor::Cyan => theme.ansi[6].into(),
        NamedColor::White => theme.ansi[7].into(),
        NamedColor::DimBlack => dim_rgba(theme.ansi[0]),
        NamedColor::DimRed => dim_rgba(theme.ansi[1]),
        NamedColor::DimGreen => dim_rgba(theme.ansi[2]),
        NamedColor::DimYellow => dim_rgba(theme.ansi[3]),
        NamedColor::DimBlue => dim_rgba(theme.ansi[4]),
        NamedColor::DimMagenta => dim_rgba(theme.ansi[5]),
        NamedColor::DimCyan => dim_rgba(theme.ansi[6]),
        NamedColor::BrightBlack => theme.ansi[8].into(),
        NamedColor::BrightRed => theme.ansi[9].into(),
        NamedColor::BrightGreen => theme.ansi[10].into(),
        NamedColor::BrightYellow => theme.ansi[11].into(),
        NamedColor::BrightBlue => theme.ansi[12].into(),
        NamedColor::BrightMagenta => theme.ansi[13].into(),
        NamedColor::BrightCyan => theme.ansi[14].into(),
        NamedColor::BrightWhite => theme.ansi[15].into(),
        NamedColor::DimWhite => dim_rgba(theme.ansi[7]),
        NamedColor::Foreground | NamedColor::BrightForeground => theme.text_primary.into(),
        NamedColor::DimForeground => theme.text_secondary.into(),
        NamedColor::Background => {
            if is_fg {
                theme.text_primary.into()
            } else {
                theme.bg_pane.into()
            }
        }
        NamedColor::Cursor => theme.cursor.into(),
    }
}

fn resolve_indexed(idx: u8, theme: &Theme) -> Hsla {
    match idx {
        0..=15 => theme.ansi[idx as usize].into(),
        16..=231 => {
            let n = idx - 16;
            let r = cube_component(n / 36);
            let g = cube_component((n % 36) / 6);
            let b = cube_component(n % 6);
            Hsla::from(rgba(
                ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xFF,
            ))
        }
        232..=255 => {
            let v = 8 + (idx - 232) * 10;
            Hsla::from(rgba(
                ((v as u32) << 24) | ((v as u32) << 16) | ((v as u32) << 8) | 0xFF,
            ))
        }
    }
}

fn cube_component(level: u8) -> u8 {
    match level {
        0 => 0,
        1 => 95,
        2 => 135,
        3 => 175,
        4 => 215,
        _ => 255,
    }
}

pub fn shorten_home(path: &str) -> String {
    let home = crate::platform::home_dir().and_then(|h| h.into_os_string().into_string().ok());
    shorten_home_with(path, home.as_deref(), cfg!(windows))
}

fn shorten_home_with(path: &str, home: Option<&str>, case_insensitive: bool) -> String {
    if let Some(home) = home {
        let home_trimmed = home.trim_end_matches(['/', '\\']);
        let path_trimmed = path.trim_end_matches(['/', '\\']);
        if !home_trimmed.is_empty() {
            let exact_match = if case_insensitive {
                path_trimmed.eq_ignore_ascii_case(home_trimmed)
            } else {
                path_trimmed == home_trimmed
            };
            if exact_match {
                return "~".to_string();
            }
            if path.len() > home_trimmed.len() {
                let prefix_match = if case_insensitive {
                    path.is_char_boundary(home_trimmed.len())
                        && path[..home_trimmed.len()].eq_ignore_ascii_case(home_trimmed)
                } else {
                    path.starts_with(home_trimmed)
                };
                if prefix_match {
                    let rest = &path[home_trimmed.len()..];
                    if rest.starts_with(['/', '\\']) {
                        return format!("~{rest}");
                    }
                }
            }
        }
    }
    path.to_string()
}

pub fn folder_name(path: &str) -> String {
    let home = crate::platform::home_dir().and_then(|h| h.into_os_string().into_string().ok());
    folder_name_with(path, home.as_deref(), cfg!(windows))
}

fn folder_name_with(path: &str, home: Option<&str>, case_insensitive: bool) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return "/".to_string();
    }
    // Windows drive roots like "C:\" or "C:/" trim to "C:".
    if trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        return format!("{trimmed}\\");
    }
    if let Some(home) = home {
        let home_trimmed = home.trim_end_matches(['/', '\\']);
        let matches_home = if case_insensitive {
            trimmed.eq_ignore_ascii_case(home_trimmed)
        } else {
            trimmed == home_trimmed
        };
        if !home_trimmed.is_empty() && matches_home {
            return "~".to_string();
        }
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

pub fn read_git_branch(cwd: &str) -> Option<String> {
    let mut dir = std::path::Path::new(cwd);
    loop {
        let dot_git = dir.join(".git");
        let head_path = if dot_git.is_dir() {
            dot_git.join("HEAD")
        } else if dot_git.is_file() {
            let content = std::fs::read_to_string(&dot_git).ok()?;
            let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
            let resolved = if std::path::Path::new(gitdir).is_absolute() {
                std::path::PathBuf::from(gitdir)
            } else {
                dir.join(gitdir)
            };
            resolved.join("HEAD")
        } else {
            dir = dir.parent()?;
            continue;
        };

        let head = std::fs::read_to_string(head_path).ok()?;
        let trimmed = head.trim();
        if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
            return Some(branch.to_string());
        }
        if trimmed.len() >= 7 {
            return Some(trimmed[..7].to_string());
        }
        return None;
    }
}

pub struct HintTooltip {
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
}

impl Render for HintTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(rgb(0x181C24))
            .border_1()
            .border_color(rgb(0x303746))
            .shadow_md()
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(0xECEFF4))
                    .child(self.label),
            )
            .when_some(self.shortcut, |el, key| {
                el.child(
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(rgba(0x3B82F62E))
                        .font_family(mono_font_family())
                        .text_size(px(10.0))
                        .text_color(rgb(0x93C5FD))
                        .child(key),
                )
            })
    }
}

pub fn hint_tooltip(
    label: &'static str,
    shortcut: Option<&'static str>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_window, cx| cx.new(|_| HintTooltip { label, shortcut }).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_unix_and_windows_home_paths() {
        assert_eq!(shorten_home_with("/Users/me", Some("/Users/me"), false), "~");
        assert_eq!(
            shorten_home_with("/Users/me/projects/termite", Some("/Users/me"), false),
            "~/projects/termite"
        );
        assert_eq!(
            shorten_home_with("/Users/me2/projects", Some("/Users/me"), false),
            "/Users/me2/projects"
        );
        assert_eq!(
            shorten_home_with(r"c:\users\rafi\Projects", Some(r"C:\Users\Rafi"), true),
            r"~\Projects"
        );
        assert_eq!(
            shorten_home_with(r"C:\Users\Rafi\", Some(r"C:\Users\Rafi"), true),
            "~"
        );
    }

    #[test]
    fn extracts_unix_and_windows_folder_names() {
        assert_eq!(folder_name_with("/", Some("/home/me"), false), "/");
        assert_eq!(folder_name_with("/home/me", Some("/home/me"), false), "~");
        assert_eq!(
            folder_name_with("/home/me/app/", Some("/home/me"), false),
            "app"
        );
        assert_eq!(folder_name_with(r"C:\", Some(r"C:\Users\Rafi"), true), r"C:\");
        assert_eq!(folder_name_with("C:/", Some(r"C:\Users\Rafi"), true), r"C:\");
        assert_eq!(
            folder_name_with(r"c:\users\rafi", Some(r"C:\Users\Rafi"), true),
            "~"
        );
        assert_eq!(
            folder_name_with(r"C:\Users\Rafi\Projects\", Some(r"C:\Users\Rafi"), true),
            "Projects"
        );
    }

    #[test]
    fn dim_ansi_colors_differ_from_bright_colors() {
        let theme = Theme::default();
        assert_ne!(
            resolve_color(Color::Named(NamedColor::DimRed), true, &theme),
            resolve_color(Color::Named(NamedColor::BrightRed), true, &theme)
        );
        assert_ne!(
            resolve_color(Color::Named(NamedColor::DimBlue), true, &theme),
            resolve_color(Color::Named(NamedColor::BrightBlue), true, &theme)
        );
        assert_ne!(
            resolve_color(Color::Named(NamedColor::DimCyan), true, &theme),
            resolve_color(Color::Named(NamedColor::Cyan), true, &theme)
        );
    }

    fn relative_luminance(c: Rgba) -> f32 {
        fn linearize(v: f32) -> f32 {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linearize(c.r) + 0.7152 * linearize(c.g) + 0.0722 * linearize(c.b)
    }

    fn contrast_ratio(fg: Rgba, bg: Rgba) -> f32 {
        let bg_rgb = if bg.a < 0.99 {
            Rgba {
                r: bg.r * bg.a + 0.086 * (1.0 - bg.a),
                g: bg.g * bg.a + 0.094 * (1.0 - bg.a),
                b: bg.b * bg.a + 0.114 * (1.0 - bg.a),
                a: 1.0,
            }
        } else {
            bg
        };
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg_rgb);
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn wcag_contrast_passes_for_all_theme_presets() {
        for preset in ThemePreset::all() {
            let t = Theme::preset(preset);
            for (bg_name, bg) in [("bg_block", t.bg_block), ("bg_input", t.bg_input)] {
                for (fg_name, fg) in [
                    ("text_primary", t.text_primary),
                    ("text_secondary", t.text_secondary),
                    ("text_muted", t.text_muted),
                    ("syn_comment", t.syn_comment),
                    ("ansi[8]", t.ansi[8]),
                ] {
                    let ratio = contrast_ratio(fg, bg);
                    assert!(
                        ratio >= 4.5,
                        "{} contrast {fg_name} on {bg_name} = {ratio:.2} (< 4.5)",
                        preset.label()
                    );
                }
            }
        }
    }
}
