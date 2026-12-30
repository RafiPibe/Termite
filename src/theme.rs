//! Termite theme palette (dark slate + warm amber) and ANSI color resolution.

use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{AnyView, App, Hsla, Render, Rgba, Window, div, prelude::*, px, rgb, rgba};

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub bg_window: Rgba,
    pub bg_pane: Rgba,
    pub bg_block: Rgba,
    pub bg_block_header: Rgba,
    pub bg_input: Rgba,
    pub bg_tab_active: Rgba,
    pub bg_tab_hover: Rgba,
    pub border_subtle: Rgba,
    pub border_focus: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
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
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            bg_window: rgba(0x16181DC4),
            bg_pane: rgba(0x00000000),
            bg_block: rgb(0x1B1F27),
            bg_block_header: rgba(0x3B82F614),
            bg_input: rgba(0x12141AB8),
            bg_tab_active: rgba(0x272B34CC),
            bg_tab_hover: rgba(0x23273099),
            border_subtle: rgba(0x3A415088),
            border_focus: rgb(0x3B82F6),
            text_primary: rgb(0xECEFF4),
            text_secondary: rgb(0xB4BCCB),
            text_muted: rgb(0x8892A6),
            accent: rgb(0x3B82F6),
            success: rgb(0x57C478),
            danger: rgb(0xE06C75),
            selection: rgba(0x3B82F640),
            cursor: rgb(0x60A5FA),
            syn_command: rgb(0x6BD28A),
            syn_flag: rgb(0x60A5FA),
            syn_string: rgb(0xE5B567),
            syn_operator: rgb(0xE07A82),
            syn_comment: rgb(0x687082),
            ansi: [
                // Normal 0..8
                rgb(0x1A202C), // black
                rgb(0xE06C75), // red
                rgb(0x57C478), // green
                rgb(0xE5B567), // yellow
                rgb(0x60A5FA), // blue
                rgb(0xC084FC), // magenta
                rgb(0x56B6C2), // cyan
                rgb(0xD8DEE9), // white
                // Bright 8..16
                rgb(0x5C6578), // bright black
                rgb(0xEE8A92), // bright red
                rgb(0x78D994), // bright green
                rgb(0xF2C266), // bright yellow
                rgb(0x93C5FD), // bright blue
                rgb(0xD89CE8), // bright magenta
                rgb(0x76CFD9), // bright cyan
                rgb(0xF8FAFC), // bright white
            ],
        }
    }
}

pub fn mono_font_family() -> &'static str {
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

pub fn ui_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        ".SystemUIFont"
    }
    #[cfg(not(target_os = "macos"))]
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
        NamedColor::BrightBlack | NamedColor::DimBlack => theme.ansi[8].into(),
        NamedColor::BrightRed | NamedColor::DimRed => theme.ansi[9].into(),
        NamedColor::BrightGreen | NamedColor::DimGreen => theme.ansi[10].into(),
        NamedColor::BrightYellow | NamedColor::DimYellow => theme.ansi[11].into(),
        NamedColor::BrightBlue | NamedColor::DimBlue => theme.ansi[12].into(),
        NamedColor::BrightMagenta | NamedColor::DimMagenta => theme.ansi[13].into(),
        NamedColor::BrightCyan | NamedColor::DimCyan => theme.ansi[14].into(),
        NamedColor::BrightWhite => theme.ansi[15].into(),
        NamedColor::DimWhite => theme.text_secondary.into(),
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
    if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok()) {
        if path == home {
            return "~".to_string();
        }
        if let Some(rest) = path.strip_prefix(&home) {
            if rest.starts_with('/') {
                return format!("~{rest}");
            }
        }
    }
    path.to_string()
}

pub fn folder_name(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok()) {
        if trimmed == home {
            return "~".to_string();
        }
    }
    trimmed
        .rsplit('/')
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
