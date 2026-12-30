//! Termite — Fast cross-platform GPU-accelerated terminal built with Rust + GPUI.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod assets;
mod completions;
mod drive;
mod input_editor;
mod key_encoding;
mod markdown;
mod markdown_editor;
mod osc;
mod pane;
mod platform;
mod session;
mod shell_integration;
mod split_tree;
mod terminal_canvas;
mod terminal_engine;
mod theme;
mod workspace;

use gpui::{
    App, Bounds, KeyBinding, QuitMode, SharedString, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, prelude::*, px, size,
};

#[cfg(target_os = "macos")]
use gpui::point;
#[cfg(target_os = "linux")]
use gpui::WindowDecorations;

use crate::input_editor::{
    AcceptSuggestion, Backspace, Clear, Copy, Cut, Delete, DeleteToLineStart, DeleteWordLeft,
    DismissSuggestions, Down, End, Home, Interrupt, Left, MoveToEnd, MoveToStart, Newline,
    NextSuggestion, Paste, PrevSuggestion, Right, SelectAll, SelectDown, SelectLeft, SelectRight,
    SelectToEnd, SelectToLineEnd, SelectToLineStart, SelectToStart, SelectUp, SelectWordLeft,
    SelectWordRight, Submit, Up, WordLeft, WordRight,
};
use crate::workspace::{
    ClearPane, ClosePane, FocusNextPane, FocusPrevPane, NewTab, NextTab, PrevTab, Quit, SelectTab1,
    SelectTab2, SelectTab3, SelectTab4, SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9,
    SplitDown, SplitRight, TermiteWorkspace, ToggleMode, ToggleShortcuts, ToggleSidebar, ZoomIn,
    ZoomOut, ZoomReset,
};

#[cfg(target_os = "linux")]
fn load_linux_window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let bytes = include_bytes!("../assets/termite-icon-256.png");
    let img = image::load_from_memory(bytes).ok()?;
    Some(std::sync::Arc::new(img.into_rgba8()))
}

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            register_keybindings(cx);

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

            let opening = cx.open_window(options, |window, cx| {
                let ws = cx.new(TermiteWorkspace::new);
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
    ];

    #[cfg(target_os = "macos")]
    bindings.extend([
        // Workspace & window shortcuts
        KeyBinding::new("cmd-t", NewTab, None),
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
    ]);

    #[cfg(not(target_os = "macos"))]
    bindings.extend([
        // Workspace & window shortcuts
        KeyBinding::new("ctrl-shift-t", NewTab, None),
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
    ]);

    cx.bind_keys(bindings);
}
