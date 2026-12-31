//! Embedded monochrome SVG icons used in the VS Code-style Explorer sidebar and toolbar.

pub const CHEVRON_RIGHT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M6.22 3.22a.75.75 0 0 1 1.06 0l4.25 4.25a.75.75 0 0 1 0 1.06l-4.25 4.25a.75.75 0 0 1-1.06-1.06L9.94 8 6.22 4.28a.75.75 0 0 1 0-1.06Z"/></svg>"#;

pub const CHEVRON_DOWN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M3.22 6.22a.75.75 0 0 1 1.06 0L8 9.94l3.72-3.72a.75.75 0 1 1 1.06 1.06l-4.25 4.25a.75.75 0 0 1-1.06 0L3.22 7.28a.75.75 0 0 1 0-1.06Z"/></svg>"#;

pub const FOLDER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M1.75 2.5A1.25 1.25 0 0 0 .5 3.75v8.5A1.25 1.25 0 0 0 1.75 13.5h12.5a1.25 1.25 0 0 0 1.25-1.25V5.25A1.25 1.25 0 0 0 14.25 4H7.6l-1.15-1.15A1.25 1.25 0 0 0 5.57 2.5H1.75Z"/></svg>"#;

pub const FOLDER_OPEN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M1.5 3.75A1.25 1.25 0 0 1 2.75 2.5h3.1c.33 0 .65.13.88.37L7.6 3.75h5.15A1.25 1.25 0 0 1 14 5v1H4.1a1.25 1.25 0 0 0-1.2.9L1.5 11.7V3.75Zm2.45 3.5h10.8a.75.75 0 0 1 .72.96l-1.35 4.75a1.25 1.25 0 0 1-1.2.91H2.05a.75.75 0 0 1-.72-.96l1.42-4.75a1.25 1.25 0 0 1 1.2-.91Z"/></svg>"#;

pub const FILE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" fill-rule="evenodd" d="M3.5 1.75A1.25 1.25 0 0 1 4.75.5h4.79c.33 0 .65.13.88.37l3.21 3.21c.24.23.37.55.37.88v9.29a1.25 1.25 0 0 1-1.25 1.25h-8A1.25 1.25 0 0 1 3.5 14.25V1.75ZM9.25 2v2.25c0 .41.34.75.75.75h2.25V14h-7.5V2h4.5Z" clip-rule="evenodd"/></svg>"#;

pub const ARROW_UP_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M8.53 2.22a.75.75 0 0 0-1.06 0L3.22 6.47a.75.75 0 0 0 1.06 1.06l2.97-2.97v8.69a.75.75 0 0 0 1.5 0V4.56l2.97 2.97a.75.75 0 1 0 1.06-1.06L8.53 2.22Z"/></svg>"#;

pub const REFRESH_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M13.5 2.5v3.75a.75.75 0 0 1-.75.75H9a.75.75 0 0 1 0-1.5h1.92a4.5 4.5 0 1 0 1.24 4.18.75.75 0 1 1 1.48.24A6 6 0 1 1 12 4.17V2.5a.75.75 0 0 1 1.5 0Z"/></svg>"#;

pub const TERMINAL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M2.22 3.22a.75.75 0 0 1 1.06 0l4.25 4.25a.75.75 0 0 1 0 1.06l-4.25 4.25a.75.75 0 1 1-1.06-1.06L5.94 8 2.22 4.28a.75.75 0 0 1 0-1.06ZM8 12.25a.75.75 0 0 1 .75-.75h5a.75.75 0 0 1 0 1.5h-5a.75.75 0 0 1-.75-.75Z"/></svg>"#;

pub const COPY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" fill-rule="evenodd" d="M4 4h1V2.5A1.5 1.5 0 0 1 6.5 1h6A1.5 1.5 0 0 1 14 2.5v7A1.5 1.5 0 0 1 12.5 11H11v1.5A1.5 1.5 0 0 1 9.5 14h-6A1.5 1.5 0 0 1 2 12.5v-7A1.5 1.5 0 0 1 3.5 4H4Zm2.5-1.5v1.5h3A1.5 1.5 0 0 1 11 5.5v4h1.5V2.5h-6Zm-3 3v7h6v-7h-6Z" clip-rule="evenodd"/></svg>"#;

pub const CHECK_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M13.78 4.22a.75.75 0 0 1 0 1.06l-7.25 7.25a.75.75 0 0 1-1.06 0L2.22 9.28a.75.75 0 1 1 1.06-1.06L6 10.94l6.72-6.72a.75.75 0 0 1 1.06 0Z"/></svg>"#;

pub const PLAY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M4.25 2.68a.75.75 0 0 1 1.13-.65l8.25 4.82a.75.75 0 0 1 0 1.3l-8.25 4.82a.75.75 0 0 1-1.13-.65V2.68Z"/></svg>"#;

pub const SETTINGS_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" fill-rule="evenodd" d="M7.429 1.525a6.593 6.593 0 0 1 1.142 0c.036 1.02.69 1.89 1.678 2.164.987.274 2.05-.09 2.682-.879a6.579 6.579 0 0 1 .807.807c-.79.632-1.153 1.695-.879 2.682.274.988 1.144 1.642 2.164 1.678a6.593 6.593 0 0 1 0 1.142c-1.02.036-1.89.69-2.164 1.678-.274.987.09 2.05.879 2.682a6.579 6.579 0 0 1-.807.807c-.632-.79-1.695-1.153-2.682-.879-.988.274-1.642 1.144-1.678 2.164a6.593 6.593 0 0 1-1.142 0c-.036-1.02-.69-1.89-1.678-2.164-.987-.274-2.05.09-2.682.879a6.579 6.579 0 0 1-.807-.807c.79-.632 1.153-1.695.879-2.682-.274-.988-1.144-1.642-2.164-1.678a6.593 6.593 0 0 1 0-1.142c1.02-.036 1.89-.69 2.164-1.678.274-.987-.09-2.05-.879-2.682a6.579 6.579 0 0 1 .807-.807c.632.79 1.695 1.153 2.682.879.988-.274 1.642-1.144 1.678-2.164ZM8 10.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Z" clip-rule="evenodd" transform="translate(0 -0.5) scale(1)"/></svg>"#;

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const WIN_MINIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M3 7.5h10v1H3z"/></svg>"#;

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const WIN_MAXIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" fill-rule="evenodd" d="M3 3h10v10H3V3Zm1 1v8h8V4H4Z" clip-rule="evenodd"/></svg>"#;

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const WIN_RESTORE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" fill-rule="evenodd" d="M5 3h8v8h-2v2H3V5h2V3Zm1 1v1h5v5h1V4H6ZM4 6v6h6V6H4Z" clip-rule="evenodd"/></svg>"#;

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const WIN_CLOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path fill="currentColor" d="M3.72 3.72a.75.75 0 0 1 1.06 0L8 6.94l3.22-3.22a.75.75 0 1 1 1.06 1.06L9.06 8l3.22 3.22a.75.75 0 1 1-1.06 1.06L8 9.06l-3.22 3.22a.75.75 0 0 1-1.06-1.06L6.94 8 3.72 4.78a.75.75 0 0 1 0-1.06Z"/></svg>"#;
