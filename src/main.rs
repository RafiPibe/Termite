//! Termite — Fast cross-platform GPU-accelerated terminal built with Rust + GPUI.

mod assets;
mod completions;
mod drive;
mod input_editor;
mod key_encoding;
mod markdown;
mod markdown_editor;
mod osc;
mod pane;
mod session;
mod shell_integration;
mod split_tree;
mod terminal_canvas;
mod terminal_engine;
mod theme;
mod workspace;

use gpui::{
    App, Bounds, KeyBinding, QuitMode, SharedString, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, point, prelude::*, px, size,
};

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

fn main() {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            register_keybindings(cx);

            let bounds = Bounds::centered(None, size(px(1120.0), px(720.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(640.0), px(400.0))),
                window_background: WindowBackgroundAppearance::Blurred,
                app_owns_titlebar_drag: true,
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from("Termite")),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.0), px(12.0))),
                }),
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
    cx.bind_keys([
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
        // CommandInput editor bindings
        KeyBinding::new("tab", AcceptSuggestion, Some("CommandInput")),
        KeyBinding::new("ctrl-n", NextSuggestion, Some("CommandInput")),
        KeyBinding::new("ctrl-p", PrevSuggestion, Some("CommandInput")),
        KeyBinding::new("escape", DismissSuggestions, Some("CommandInput")),
        KeyBinding::new("backspace", Backspace, Some("CommandInput")),
        KeyBinding::new("delete", Delete, Some("CommandInput")),
        KeyBinding::new("alt-backspace", DeleteWordLeft, Some("CommandInput")),
        KeyBinding::new("cmd-backspace", DeleteToLineStart, Some("CommandInput")),
        KeyBinding::new("left", Left, Some("CommandInput")),
        KeyBinding::new("right", Right, Some("CommandInput")),
        KeyBinding::new("up", Up, Some("CommandInput")),
        KeyBinding::new("down", Down, Some("CommandInput")),
        KeyBinding::new("alt-left", WordLeft, Some("CommandInput")),
        KeyBinding::new("alt-right", WordRight, Some("CommandInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("CommandInput")),
        KeyBinding::new("shift-right", SelectRight, Some("CommandInput")),
        KeyBinding::new("alt-shift-left", SelectWordLeft, Some("CommandInput")),
        KeyBinding::new("alt-shift-right", SelectWordRight, Some("CommandInput")),
        KeyBinding::new("cmd-shift-left", SelectToLineStart, Some("CommandInput")),
        KeyBinding::new("cmd-shift-right", SelectToLineEnd, Some("CommandInput")),
        KeyBinding::new("shift-home", SelectToLineStart, Some("CommandInput")),
        KeyBinding::new("shift-end", SelectToLineEnd, Some("CommandInput")),
        KeyBinding::new("shift-up", SelectUp, Some("CommandInput")),
        KeyBinding::new("shift-down", SelectDown, Some("CommandInput")),
        KeyBinding::new("cmd-shift-up", SelectToStart, Some("CommandInput")),
        KeyBinding::new("cmd-shift-down", SelectToEnd, Some("CommandInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("CommandInput")),
        KeyBinding::new("cmd-left", Home, Some("CommandInput")),
        KeyBinding::new("cmd-right", End, Some("CommandInput")),
        KeyBinding::new("cmd-up", MoveToStart, Some("CommandInput")),
        KeyBinding::new("cmd-down", MoveToEnd, Some("CommandInput")),
        KeyBinding::new("home", Home, Some("CommandInput")),
        KeyBinding::new("end", End, Some("CommandInput")),
        KeyBinding::new("cmd-v", Paste, Some("CommandInput")),
        KeyBinding::new("cmd-c", Copy, Some("CommandInput")),
        KeyBinding::new("cmd-x", Cut, Some("CommandInput")),
        KeyBinding::new("enter", Submit, Some("CommandInput")),
        KeyBinding::new("shift-enter", Newline, Some("CommandInput")),
        KeyBinding::new("ctrl-c", Interrupt, Some("CommandInput")),
        KeyBinding::new("ctrl-l", Clear, Some("CommandInput")),
    ]);
}
