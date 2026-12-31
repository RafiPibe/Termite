//! Platform window chrome: titlebar dragging, sidebar toggle, and Linux/Windows caption buttons.

use super::*;

#[cfg(not(target_os = "windows"))]
pub(super) fn handle_titlebar_drag_mouse_down(ev: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    if ev.click_count >= 2 {
        window.titlebar_double_click();
    } else {
        window.start_window_move();
    }
}

#[cfg(target_os = "linux")]
pub(super) fn handle_titlebar_right_click(ev: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    cx.stop_propagation();
    window.show_window_menu(ev.position);
}

impl TermiteWorkspace {
    pub(super) fn render_sidebar_toggle_btn(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("btn-toggle-sidebar")
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(gpui::rgba(0xFFFFFF00))
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(self.theme.bg_tab_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .tooltip(hint_tooltip("Toggle Sidebar", Some(shortcuts::TOGGLE_SIDEBAR)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .w(px(14.0))
                    .h(px(11.0))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(self.theme.text_secondary)
                    .overflow_hidden()
                    .child(
                        div()
                            .w(px(4.5))
                            .h_full()
                            .bg(if self.sidebar_open {
                                gpui::rgba(0x3B82F644)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .border_r_1()
                            .border_color(self.theme.text_secondary),
                    ),
            )
            .into_any_element()
    }


    #[cfg(target_os = "windows")]
    pub(super) fn render_windows_caption_buttons(&self, window: &Window) -> gpui::AnyElement {
        let max_icon = if window.is_maximized() {
            WIN_RESTORE_SVG
        } else {
            WIN_MAXIMIZE_SVG
        };
        let btn = |id: &'static str,
                   icon: &'static [u8],
                   area: WindowControlArea,
                   is_close: bool| {
            div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(40.0))
                .h_full()
                .cursor(CursorStyle::Arrow)
                .hover(move |s| {
                    s.bg(if is_close {
                        gpui::rgb(0xE81123)
                    } else {
                        self.theme.bg_tab_hover
                    })
                })
                .window_control_area(area)
                // `svg()` only paints with its own text color; it does not inherit the button's.
                .child(
                    svg()
                        .size(px(12.0))
                        .data(icon)
                        .text_color(self.theme.text_secondary)
                        .group_hover(id, move |s| {
                            s.text_color(if is_close {
                                gpui::rgb(0xFFFFFF)
                            } else {
                                self.theme.text_primary
                            })
                        }),
                )
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .child(btn(
                "win-btn-min",
                WIN_MINIMIZE_SVG,
                WindowControlArea::Min,
                false,
            ))
            .child(btn("win-btn-max", max_icon, WindowControlArea::Max, false))
            .child(btn(
                "win-btn-close",
                WIN_CLOSE_SVG,
                WindowControlArea::Close,
                true,
            ))
            .into_any_element()
    }

    #[cfg(target_os = "linux")]
    pub(super) fn render_linux_caption_buttons(
        &self,
        left_side: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return None;
        }
        let controls = window.window_controls();
        let layout = cx
            .button_layout()
            .unwrap_or_else(gpui::WindowButtonLayout::linux_default);
        let side = if left_side {
            layout.left
        } else {
            layout.right
        };
        let is_max = window.is_maximized();
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0();
        let mut count = 0usize;

        for button in side.into_iter().flatten() {
            match button {
                WindowButton::Minimize if !controls.minimize => continue,
                WindowButton::Maximize if !controls.maximize => continue,
                _ => {}
            }
            count += 1;
            let (id, icon, is_close) = match button {
                WindowButton::Minimize => ("linux-btn-min", WIN_MINIMIZE_SVG, false),
                WindowButton::Maximize => (
                    "linux-btn-max",
                    if is_max {
                        WIN_RESTORE_SVG
                    } else {
                        WIN_MAXIMIZE_SVG
                    },
                    false,
                ),
                WindowButton::Close => ("linux-btn-close", WIN_CLOSE_SVG, true),
            };
            let el = div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(36.0))
                .h_full()
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| {
                    if is_close {
                        s.bg(gpui::rgb(0xE81123))
                    } else {
                        s.bg(self.theme.bg_tab_hover)
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    match button {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => {
                            if this.on_window_should_close(window, cx) {
                                window.remove_window();
                            }
                        }
                    }
                }))
                .child(
                    svg()
                        .size(px(12.0))
                        .data(icon)
                        .text_color(self.theme.text_secondary)
                        .group_hover(id, move |s| {
                            s.text_color(if is_close {
                                gpui::rgb(0xFFFFFF)
                            } else {
                                self.theme.text_primary
                            })
                        }),
                );
            row = row.child(el);
        }

        (count > 0).then(|| row.into_any_element())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn render_linux_resize_handles(&self, tiling: gpui::Tiling) -> Vec<gpui::AnyElement> {
        if tiling.is_tiled() {
            return Vec::new();
        }
        let edge_t = px(5.0);
        let corner_t = px(10.0);
        let mut handles = Vec::new();
        let make_handle = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
            div()
                .id(id)
                .absolute()
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.start_window_resize(edge);
                })
        };

        if !tiling.top {
            handles.push(
                make_handle("resize-t", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                    .top_0()
                    .left(corner_t)
                    .right(corner_t)
                    .h(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.bottom {
            handles.push(
                make_handle("resize-b", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                    .bottom_0()
                    .left(corner_t)
                    .right(corner_t)
                    .h(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.left {
            handles.push(
                make_handle("resize-l", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                    .left_0()
                    .top(corner_t)
                    .bottom(corner_t)
                    .w(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.right {
            handles.push(
                make_handle("resize-r", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                    .right_0()
                    .top(corner_t)
                    .bottom(corner_t)
                    .w(edge_t)
                    .into_any_element(),
            );
        }
        if !tiling.top && !tiling.left {
            handles.push(
                make_handle(
                    "resize-tl",
                    ResizeEdge::TopLeft,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .top_0()
                .left_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        if !tiling.top && !tiling.right {
            handles.push(
                make_handle(
                    "resize-tr",
                    ResizeEdge::TopRight,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .top_0()
                .right_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        if !tiling.bottom && !tiling.left {
            handles.push(
                make_handle(
                    "resize-bl",
                    ResizeEdge::BottomLeft,
                    CursorStyle::ResizeUpRightDownLeft,
                )
                .bottom_0()
                .left_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        if !tiling.bottom && !tiling.right {
            handles.push(
                make_handle(
                    "resize-br",
                    ResizeEdge::BottomRight,
                    CursorStyle::ResizeUpLeftDownRight,
                )
                .bottom_0()
                .right_0()
                .size(corner_t)
                .into_any_element(),
            );
        }
        handles
    }

}
