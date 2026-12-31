//! Termite — Fast cross-platform GPU-accelerated terminal built with Rust + GPUI.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod assets;
mod completions;
mod config;
mod drive;
mod input_editor;
mod key_encoding;
mod markdown;
mod markdown_editor;
mod osc;
mod pane;
#[cfg(test)]
mod perf_bench;
mod platform;
mod session;
mod shell_integration;
mod split_tree;
mod terminal_canvas;
mod terminal_engine;
mod text_buffer;
mod theme;
mod workspace;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use gpui::{
    App, Bounds, KeyBinding, QuitMode, SharedString, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, prelude::*, px, size,
};

#[cfg(target_os = "macos")]
use gpui::{Menu, MenuItem, OsAction, SystemMenuType, point};
#[cfg(target_os = "linux")]
use gpui::WindowDecorations;

use crate::input_editor::{
    AcceptSuggestion, Backspace, Clear, Copy, Cut, Delete, DeleteToLineStart, DeleteWordLeft,
    DismissSuggestions, Down, End, Eof, Home, Interrupt, Left, MoveToEnd, MoveToStart, Newline,
    NextSuggestion, Paste, PrevSuggestion, Redo, ReverseSearch, Right, SelectAll, SelectDown,
    SelectLeft, SelectRight, SelectToEnd, SelectToLineEnd, SelectToLineStart, SelectToStart,
    SelectUp, SelectWordLeft, SelectWordRight, Submit, Undo, Up, WordLeft, WordRight,
};
use crate::workspace::{
    ClearPane, ClosePane, Find, FocusNextPane, FocusPrevPane, NewTab, NewWindow, NextTab,
    OpenSettings, PrevTab, Quit, SelectTab1, SelectTab2, SelectTab3, SelectTab4, SelectTab5,
    SelectTab6, SelectTab7, SelectTab8, SelectTab9, SplitDown, SplitRight, TermiteWorkspace,
    ToggleMode, ToggleShortcuts, ToggleSidebar, ToggleZoomPane, ZoomIn, ZoomOut, ZoomReset,
};

#[cfg(target_os = "linux")]
fn load_linux_window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let bytes = include_bytes!("../assets/termite-icon-256.png");
    let img = image::load_from_memory(bytes).ok()?;
    Some(std::sync::Arc::new(img.into_rgba8()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LaunchTarget {
    cwd: Option<PathBuf>,
    command: Option<String>,
}

fn expand_home_path(raw: PathBuf) -> PathBuf {
    let text = raw.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"))
        && let Some(home) = crate::platform::home_dir()
    {
        return home.join(rest);
    }
    if text == "~"
        && let Some(home) = crate::platform::home_dir()
    {
        return home;
    }
    raw
}

fn absolutize_path(raw: PathBuf) -> PathBuf {
    let expanded = expand_home_path(raw);
    if expanded.is_absolute() {
        expanded
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(expanded)
    } else {
        expanded
    }
}

fn decode_file_url(raw: &str) -> Option<PathBuf> {
    let encoded_path = if let Some(rest) = raw.strip_prefix("file://localhost") {
        rest
    } else {
        let rest = raw.strip_prefix("file://")?;
        if rest.starts_with('/') {
            rest
        } else {
            &rest[rest.find('/')?..]
        }
    };
    let mut decoded = crate::osc::percent_decode(encoded_path);
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        decoded.remove(0);
    }
    while decoded.len() > 1 && decoded.ends_with('/') {
        let b = decoded.as_bytes();
        if b.len() == 3 && b[1] == b':' {
            break;
        }
        decoded.pop();
    }
    if decoded.is_empty() {
        None
    } else {
        Some(PathBuf::from(decoded))
    }
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn is_script_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "command" | "sh" | "zsh" | "bash" | "fish" | "tool"
            )
        })
}

fn build_script_command(path: &Path) -> String {
    let escaped = crate::platform::escape_shell_arg(&path.to_string_lossy());
    #[cfg(unix)]
    {
        if is_executable_file(path) {
            return escaped;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());
        match ext.as_deref() {
            Some("zsh") => format!("zsh {escaped}"),
            Some("bash") => format!("bash {escaped}"),
            Some("fish") => format!("fish {escaped}"),
            _ => format!("sh {escaped}"),
        }
    }
    #[cfg(not(unix))]
    {
        escaped
    }
}

fn resolve_cwd_arg(raw_path: PathBuf) -> Option<PathBuf> {
    let path = absolutize_path(raw_path);
    path.is_dir().then_some(path)
}

fn resolve_path_target(raw_path: PathBuf) -> Option<LaunchTarget> {
    let path = absolutize_path(raw_path);
    if path.is_dir() {
        return Some(LaunchTarget {
            cwd: Some(path),
            command: None,
        });
    }
    if path.is_file() {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
        let command = (is_script_extension(&path) || is_executable_file(&path))
            .then(|| build_script_command(&path));
        return Some(LaunchTarget {
            cwd: parent,
            command,
        });
    }
    None
}

fn merge_launch_target(dst: &mut LaunchTarget, src: LaunchTarget) {
    if dst.cwd.is_none() {
        dst.cwd = src.cwd;
    }
    if dst.command.is_none() {
        dst.command = src.command;
    }
}

fn parse_cli_args(args: &[OsString]) -> LaunchTarget {
    let mut target = LaunchTarget::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].to_string_lossy();
        if arg.starts_with("-psn_") {
            i += 1;
            continue;
        }
        if arg == "--" || arg == "-e" {
            let rest = &args[i + 1..];
            if !rest.is_empty() {
                let cmd = if rest.len() == 1 {
                    rest[0].to_string_lossy().into_owned()
                } else {
                    rest.iter()
                        .map(|a| crate::platform::escape_shell_arg(&a.to_string_lossy()))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                target.command = Some(cmd);
            }
            break;
        }
        if let Some(val) = arg
            .strip_prefix("--working-directory=")
            .or_else(|| arg.strip_prefix("--cwd="))
        {
            if let Some(cwd) = resolve_cwd_arg(PathBuf::from(val)) {
                target.cwd = Some(cwd);
            }
            i += 1;
            continue;
        }
        if matches!(arg.as_ref(), "--working-directory" | "--cwd" | "-d") {
            if i + 1 < args.len() {
                i += 1;
                if let Some(cwd) = resolve_cwd_arg(PathBuf::from(&args[i])) {
                    target.cwd = Some(cwd);
                }
            }
            i += 1;
            continue;
        }
        if arg.starts_with("file://") {
            if let Some(path) = decode_file_url(&arg)
                && let Some(resolved) = resolve_path_target(path)
            {
                merge_launch_target(&mut target, resolved);
            }
            i += 1;
            continue;
        }
        if let Some(resolved) = resolve_path_target(PathBuf::from(&args[i])) {
            merge_launch_target(&mut target, resolved);
        }
        i += 1;
    }
    target
}

fn handle_open_urls(urls: Vec<String>, cx: &mut App) -> bool {
    let mut opened = false;
    for raw in urls {
        let Some(path) = decode_file_url(&raw) else {
            continue;
        };
        let Some(target) = resolve_path_target(path) else {
            continue;
        };
        open_termite_window(cx, false, target.cwd, target.command);
        opened = true;
    }
    if opened {
        cx.activate(true);
    }
    opened
}

pub fn open_termite_window(
    cx: &mut App,
    restore_session: bool,
    initial_cwd: Option<PathBuf>,
    initial_command: Option<String>,
) {
    let bounds = Bounds::centered(None, size(px(1120.0), px(720.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.0), px(400.0))),
        window_background: if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        app_id: Some("dev.termite.terminal".to_string()),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        window_decorations: if cfg!(target_os = "linux") {
            #[cfg(target_os = "linux")]
            {
                Some(WindowDecorations::Client)
            }
            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        } else {
            None
        },
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::from("Termite")),
            appears_transparent: true,
            traffic_light_position: {
                #[cfg(target_os = "macos")]
                {
                    Some(point(px(14.0), px(12.0)))
                }
                #[cfg(not(target_os = "macos"))]
                {
                    None
                }
            },
        }),
        icon: {
            #[cfg(target_os = "linux")]
            {
                load_linux_window_icon()
            }
            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        },
        ..Default::default()
    };

    let opening = cx.open_window(options, move |window, cx| {
        let ws = cx.new(|cx| {
            TermiteWorkspace::new_with_options(restore_session, initial_cwd, initial_command, cx)
        });
        let ws_close = ws.clone();
        window.on_window_should_close(cx, move |window, cx| {
            ws_close.update(cx, |this, cx| this.on_window_should_close(window, cx))
        });
        ws
    });
    cx.spawn(async move |_cx| {
        if let Err(err) = opening.await {
            eprintln!("failed to open Termite window: {err}");
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn register_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu::new("Termite").items([
            MenuItem::action("Preferences…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit Termite", Quit),
        ]),
        Menu::new("Shell").items([
            MenuItem::action("New Window", NewWindow),
            MenuItem::action("New Tab", NewTab),
            MenuItem::separator(),
            MenuItem::action("Split Right", SplitRight),
            MenuItem::action("Split Down", SplitDown),
            MenuItem::action("Zoom / Unzoom Pane", ToggleZoomPane),
            MenuItem::separator(),
            MenuItem::action("Close Pane", ClosePane),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", Find),
        ]),
        Menu::new("View").items([
            MenuItem::action("Toggle Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Blocks / Classic", ToggleMode),
            MenuItem::action("Clear Blocks", ClearPane),
            MenuItem::separator(),
            MenuItem::action("Zoom In", ZoomIn),
            MenuItem::action("Zoom Out", ZoomOut),
            MenuItem::action("Reset Zoom", ZoomReset),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Next Tab", NextTab),
            MenuItem::action("Previous Tab", PrevTab),
            MenuItem::separator(),
            MenuItem::action("Next Pane", FocusNextPane),
            MenuItem::action("Previous Pane", FocusPrevPane),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", ToggleShortcuts)]),
    ]);
}

fn main() {
    let (open_urls_tx, open_urls_rx) = async_channel::unbounded::<Vec<String>>();
    let app = gpui_platform::application().with_quit_mode(QuitMode::LastWindowClosed);
    app.on_open_urls(move |urls| {
        let _ = open_urls_tx.try_send(urls);
    });
    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            open_termite_window(cx, true, None, None);
        }
        cx.activate(true);
    });
    app.run(move |cx: &mut App| {
        let cfg = config::AppConfig::load();
        theme::set_mono_font_override(cfg.font_family.as_deref());
        register_keybindings(cx);
        #[cfg(target_os = "macos")]
        register_menus(cx);

        let mut startup_urls = Vec::new();
        while let Ok(batch) = open_urls_rx.try_recv() {
            startup_urls.extend(batch);
        }
        let opened_from_urls = !startup_urls.is_empty() && handle_open_urls(startup_urls, cx);
        if !opened_from_urls {
            let cli_args: Vec<OsString> = std::env::args_os().skip(1).collect();
            let target = parse_cli_args(&cli_args);
            if target.cwd.is_some() || target.command.is_some() {
                open_termite_window(cx, false, target.cwd, target.command);
            } else {
                open_termite_window(cx, true, None, None);
            }
        }

        let rx = open_urls_rx.clone();
        cx.spawn(async move |cx| {
            while let Ok(urls) = rx.recv().await {
                cx.update(|cx| {
                    handle_open_urls(urls, cx);
                });
            }
        })
        .detach();

        cx.activate(true);
    });
}

fn register_keybindings(cx: &mut App) {
    // Common CommandInput bindings across all platforms.
    let mut bindings = vec![
        KeyBinding::new("tab", AcceptSuggestion, Some("CommandInput")),
        KeyBinding::new("ctrl-n", NextSuggestion, Some("CommandInput")),
        KeyBinding::new("ctrl-p", PrevSuggestion, Some("CommandInput")),
        KeyBinding::new("escape", DismissSuggestions, Some("CommandInput")),
        KeyBinding::new("backspace", Backspace, Some("CommandInput")),
        KeyBinding::new("delete", Delete, Some("CommandInput")),
        KeyBinding::new("left", Left, Some("CommandInput")),
        KeyBinding::new("right", Right, Some("CommandInput")),
        KeyBinding::new("up", Up, Some("CommandInput")),
        KeyBinding::new("down", Down, Some("CommandInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("CommandInput")),
        KeyBinding::new("shift-right", SelectRight, Some("CommandInput")),
        KeyBinding::new("shift-home", SelectToLineStart, Some("CommandInput")),
        KeyBinding::new("shift-end", SelectToLineEnd, Some("CommandInput")),
        KeyBinding::new("shift-up", SelectUp, Some("CommandInput")),
        KeyBinding::new("shift-down", SelectDown, Some("CommandInput")),
        KeyBinding::new("home", Home, Some("CommandInput")),
        KeyBinding::new("end", End, Some("CommandInput")),
        KeyBinding::new("enter", Submit, Some("CommandInput")),
        KeyBinding::new("shift-enter", Newline, Some("CommandInput")),
        KeyBinding::new("ctrl-c", Interrupt, Some("CommandInput")),
        KeyBinding::new("ctrl-l", Clear, Some("CommandInput")),
        KeyBinding::new("ctrl-r", ReverseSearch, Some("CommandInput")),
        KeyBinding::new("ctrl-d", Eof, Some("CommandInput")),
    ];

    #[cfg(target_os = "macos")]
    bindings.extend([
        // Workspace & window shortcuts
        KeyBinding::new("cmd-n", NewWindow, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-shift-enter", ToggleZoomPane, None),
        KeyBinding::new("cmd-t", NewTab, None),
        KeyBinding::new("cmd-f", Find, None),
        KeyBinding::new("cmd-w", ClosePane, None),
        KeyBinding::new("cmd-d", SplitRight, None),
        KeyBinding::new("cmd-shift-d", SplitDown, None),
        KeyBinding::new("cmd-]", FocusNextPane, None),
        KeyBinding::new("cmd-[", FocusPrevPane, None),
        KeyBinding::new("cmd-shift-]", NextTab, None),
        KeyBinding::new("cmd-shift-[", PrevTab, None),
        KeyBinding::new("cmd-1", SelectTab1, None),
        KeyBinding::new("cmd-2", SelectTab2, None),
        KeyBinding::new("cmd-3", SelectTab3, None),
        KeyBinding::new("cmd-4", SelectTab4, None),
        KeyBinding::new("cmd-5", SelectTab5, None),
        KeyBinding::new("cmd-6", SelectTab6, None),
        KeyBinding::new("cmd-7", SelectTab7, None),
        KeyBinding::new("cmd-8", SelectTab8, None),
        KeyBinding::new("cmd-9", SelectTab9, None),
        KeyBinding::new("cmd-k", ClearPane, None),
        KeyBinding::new("cmd-shift-m", ToggleMode, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-\\", ToggleSidebar, None),
        KeyBinding::new("cmd-/", ToggleShortcuts, None),
        KeyBinding::new("cmd-shift-/", ToggleShortcuts, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ZoomReset, None),
        KeyBinding::new("cmd-q", Quit, None),
        // CommandInput macOS bindings
        KeyBinding::new("alt-backspace", DeleteWordLeft, Some("CommandInput")),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, Some("CommandInput")),
        KeyBinding::new("alt-left", WordLeft, Some("CommandInput")),
        KeyBinding::new("alt-right", WordRight, Some("CommandInput")),
        KeyBinding::new("alt-shift-left", SelectWordLeft, Some("CommandInput")),
        KeyBinding::new("alt-shift-right", SelectWordRight, Some("CommandInput")),
        KeyBinding::new("cmd-shift-left", SelectToLineStart, Some("CommandInput")),
        KeyBinding::new("cmd-shift-right", SelectToLineEnd, Some("CommandInput")),
        KeyBinding::new("cmd-shift-up", SelectToStart, Some("CommandInput")),
        KeyBinding::new("cmd-shift-down", SelectToEnd, Some("CommandInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("CommandInput")),
        KeyBinding::new("cmd-left", Home, Some("CommandInput")),
        KeyBinding::new("cmd-right", End, Some("CommandInput")),
        KeyBinding::new("cmd-up", MoveToStart, Some("CommandInput")),
        KeyBinding::new("cmd-down", MoveToEnd, Some("CommandInput")),
        KeyBinding::new("cmd-v", Paste, Some("CommandInput")),
        KeyBinding::new("cmd-c", Copy, Some("CommandInput")),
        KeyBinding::new("cmd-x", Cut, Some("CommandInput")),
        KeyBinding::new("cmd-z", Undo, Some("CommandInput")),
        KeyBinding::new("cmd-shift-z", Redo, Some("CommandInput")),
    ]);

    #[cfg(not(target_os = "macos"))]
    bindings.extend([
        // Workspace & window shortcuts
        KeyBinding::new("ctrl-shift-n", NewWindow, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-shift-enter", ToggleZoomPane, None),
        KeyBinding::new("ctrl-shift-t", NewTab, None),
        KeyBinding::new("ctrl-shift-f", Find, None),
        KeyBinding::new("ctrl-shift-w", ClosePane, None),
        KeyBinding::new("ctrl-shift-d", SplitRight, None),
        KeyBinding::new("ctrl-shift-e", SplitDown, None),
        KeyBinding::new("alt-]", FocusNextPane, None),
        KeyBinding::new("alt-[", FocusPrevPane, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-pagedown", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("ctrl-pageup", PrevTab, None),
        KeyBinding::new("alt-1", SelectTab1, None),
        KeyBinding::new("alt-2", SelectTab2, None),
        KeyBinding::new("alt-3", SelectTab3, None),
        KeyBinding::new("alt-4", SelectTab4, None),
        KeyBinding::new("alt-5", SelectTab5, None),
        KeyBinding::new("alt-6", SelectTab6, None),
        KeyBinding::new("alt-7", SelectTab7, None),
        KeyBinding::new("alt-8", SelectTab8, None),
        KeyBinding::new("alt-9", SelectTab9, None),
        KeyBinding::new("ctrl-shift-k", ClearPane, None),
        KeyBinding::new("ctrl-shift-m", ToggleMode, None),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-shift-\\", ToggleSidebar, None),
        KeyBinding::new("ctrl-shift-/", ToggleShortcuts, None),
        KeyBinding::new("ctrl-shift-?", ToggleShortcuts, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl-shift-=", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-shift--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
        KeyBinding::new("ctrl-shift-q", Quit, None),
        // CommandInput Windows/Linux bindings
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, Some("CommandInput")),
        KeyBinding::new("ctrl-u", DeleteToLineStart, Some("CommandInput")),
        KeyBinding::new("ctrl-left", WordLeft, Some("CommandInput")),
        KeyBinding::new("ctrl-right", WordRight, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some("CommandInput")),
        KeyBinding::new("ctrl-home", MoveToStart, Some("CommandInput")),
        KeyBinding::new("ctrl-end", MoveToEnd, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-home", SelectToStart, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-end", SelectToEnd, Some("CommandInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-a", SelectAll, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-c", Copy, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-x", Cut, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-v", Paste, Some("CommandInput")),
        KeyBinding::new("ctrl-v", Paste, Some("CommandInput")),
        KeyBinding::new("shift-insert", Paste, Some("CommandInput")),
        KeyBinding::new("ctrl-z", Undo, Some("CommandInput")),
        KeyBinding::new("ctrl-y", Redo, Some("CommandInput")),
        KeyBinding::new("ctrl-shift-z", Redo, Some("CommandInput")),
    ]);

    cx.bind_keys(bindings);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_urls_with_spaces_and_hosts() {
        assert_eq!(
            decode_file_url("file:///Users/me/Le%20Projects/Termite/"),
            Some(PathBuf::from("/Users/me/Le Projects/Termite"))
        );
        assert_eq!(
            decode_file_url("file://localhost/tmp/test%20dir"),
            Some(PathBuf::from("/tmp/test dir"))
        );
        assert_eq!(decode_file_url("https://example.com/foo"), None);
    }

    #[test]
    fn parses_cli_flags_and_ignores_psn() {
        let dir = std::env::temp_dir();
        let args = vec![
            OsString::from("-psn_0_12345"),
            OsString::from("--working-directory"),
            dir.clone().into_os_string(),
            OsString::from("-e"),
            OsString::from("echo hi"),
        ];
        let parsed = parse_cli_args(&args);
        assert_eq!(parsed.cwd, Some(dir.clone()));
        assert_eq!(parsed.command.as_deref(), Some("echo hi"));

        let eq_args = vec![
            OsString::from(format!("--cwd={}", dir.display())),
            OsString::from("--"),
            OsString::from("ls"),
            OsString::from("-la"),
        ];
        let eq_parsed = parse_cli_args(&eq_args);
        assert_eq!(eq_parsed.cwd, Some(dir));
        assert!(eq_parsed.command.as_deref().is_some_and(|c| c.contains("ls")));
    }

    #[test]
    fn resolves_dir_scripts_and_plain_files() {
        let base = std::env::temp_dir().join(format!("termite-launch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let dir_target = resolve_path_target(base.clone()).unwrap();
        assert_eq!(dir_target.cwd, Some(base.clone()));
        assert_eq!(dir_target.command, None);

        let cmd_file = base.join("run.command");
        std::fs::write(&cmd_file, "#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&cmd_file).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&cmd_file, perms).unwrap();
        }
        let cmd_target = resolve_path_target(cmd_file.clone()).unwrap();
        assert_eq!(cmd_target.cwd, Some(base.clone()));
        assert_eq!(
            cmd_target.command,
            Some(crate::platform::escape_shell_arg(&cmd_file.to_string_lossy()))
        );

        let sh_file = base.join("script.sh");
        std::fs::write(&sh_file, "echo ok\n").unwrap();
        let sh_target = resolve_path_target(sh_file.clone()).unwrap();
        assert_eq!(sh_target.cwd, Some(base.clone()));
        #[cfg(unix)]
        assert_eq!(
            sh_target.command,
            Some(format!(
                "sh {}",
                crate::platform::escape_shell_arg(&sh_file.to_string_lossy())
            ))
        );

        let txt_file = base.join("notes.txt");
        std::fs::write(&txt_file, "hello").unwrap();
        let txt_target = resolve_path_target(txt_file).unwrap();
        assert_eq!(txt_target.cwd, Some(base.clone()));
        assert_eq!(txt_target.command, None);

        let _ = std::fs::remove_dir_all(&base);
    }
}
