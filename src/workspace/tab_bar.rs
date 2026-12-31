//! Tab strip bar, tab status indicators, inline rename, drag-to-reorder/split, and toolbar controls.

use super::*;

impl TermiteWorkspace {
    pub(super) fn render_tab_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let active_idx = self.active_tab;
        let tabs_info: Vec<(usize, u64, String, usize, bool, bool, bool)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (running, failed) = t
                    .panes
                    .get(&t.active_pane)
                    .map(|p| {
                        let pr = p.read(cx);
                        (pr.is_running(), pr.latest_exit_failed())
                    })
                    .unwrap_or((false, false));
                let dirty_md = t.markdown.as_ref().is_some_and(|m| m.read(cx).is_dirty());
                (
                    i,
                    t.id,
                    t.title(cx),
                    t.root.pane_count(),
                    running,
                    failed,
                    dirty_md,
                )
            })
            .collect();
        let tab_count = tabs_info.len();

        let left_pad = if self.sidebar_open {
            px(8.0)
        } else if cfg!(target_os = "macos") {
            px(78.0)
        } else {
            px(10.0)
        };

        let mut tabs_area = div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .overflow_hidden();

        #[cfg(target_os = "linux")]
        if !self.sidebar_open {
            if let Some(left_controls) = self.render_linux_caption_buttons(true, window, cx) {
                tabs_area = tabs_area.child(left_controls);
            }
        }

        if !self.sidebar_open {
            tabs_area = tabs_area.child(self.render_sidebar_toggle_btn(cx));
        }

        let mut tab_scroll = div()
            .id("tab-strip-scroll")
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .max_w_full()
            .flex_shrink(1.0)
            .min_w_0()
            .gap(px(4.0))
            .overflow_x_scroll()
            .track_scroll(&self.tab_bar_scroll);

        for (idx, tab_id, title, pane_count, is_running, is_failed, dirty_md) in tabs_info {
            let is_active = idx == active_idx;
            let renaming_draft = self
                .renaming_tab
                .as_ref()
                .filter(|(id, _)| *id == tab_id)
                .map(|(_, d)| d.clone());
            let bg = if is_active {
                self.theme.bg_tab_active
            } else {
                self.theme.bg_window
            };
            let text_col = if is_active {
                self.theme.text_primary
            } else {
                self.theme.text_secondary
            };

            let drag_title = title.clone();
            let rename_init = title.clone();
            let status_dot_color = if dirty_md {
                Some(gpui::rgb(0xF59E0B))
            } else if is_running {
                Some(self.theme.accent)
            } else if is_failed {
                Some(self.theme.danger)
            } else {
                None
            };

            let tab_el = div()
                .id(("tab", tab_id))
                .flex()
                .flex_col()
                .justify_between()
                .flex_shrink_0()
                .min_w(px(96.0))
                .h_full()
                .bg(bg)
                .cursor(CursorStyle::PointingHand)
                .hover(|s| {
                    if is_active {
                        s
                    } else {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    }
                })
                .tooltip(hint_tooltip(
                    "Click to switch · Double-click to rename · Drag to reorder or split",
                    None,
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if ev.click_count >= 2 {
                            this.renaming_tab = Some((tab_id, rename_init.clone()));
                            this.pending_rename_tab_focus = true;
                            this.tab_drag = None;
                            cx.notify();
                            return;
                        }
                        if this
                            .renaming_tab
                            .as_ref()
                            .is_some_and(|(id, _)| *id == tab_id)
                        {
                            return;
                        }
                        this.tab_drag = Some(TabDrag {
                            tab_id,
                            title: drag_title.clone(),
                            start_pos: ev.position,
                            current_pos: ev.position,
                            active: false,
                            dock_zone: None,
                        });
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.renaming_tab.is_some() {
                        return;
                    }
                    if let Some(idx) = this.tabs.iter().position(|t| t.id == tab_id) {
                        this.select_tab(idx, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_1()
                        .px(px(12.0))
                        .child(
                            div()
                                .font_family(crate::theme::mono_font_family())
                                .text_size(px(11.0))
                                .text_color(if is_active {
                                    self.theme.accent
                                } else {
                                    self.theme.text_muted
                                })
                                .child(">_"),
                        )
                        .when_some(status_dot_color, |el, col| {
                            el.child(div().size(px(6.0)).rounded_full().flex_shrink_0().bg(col))
                        })
                        .child(if let Some(draft) = renaming_draft {
                            div()
                                .id(("tab-rename-input", tab_id))
                                .track_focus(&self.rename_tab_focus)
                                .px(px(4.0))
                                .py(px(1.0))
                                .min_w(px(64.0))
                                .max_w(px(160.0))
                                .rounded(px(3.0))
                                .bg(self.theme.bg_input)
                                .border_1()
                                .border_color(self.theme.border_focus)
                                .text_size(px(12.0))
                                .text_color(self.theme.text_primary)
                                .on_key_down(cx.listener(
                                    move |this, ev: &gpui::KeyDownEvent, _, cx| {
                                        let ks = &ev.keystroke;
                                        let k = ks.key.as_str();
                                        if k.eq_ignore_ascii_case("escape") {
                                            this.renaming_tab = None;
                                            cx.stop_propagation();
                                            cx.notify();
                                        } else if k.eq_ignore_ascii_case("enter")
                                            || k.eq_ignore_ascii_case("return")
                                        {
                                            if let Some((id, val)) = this.renaming_tab.take()
                                                && let Some(t) =
                                                    this.tabs.iter_mut().find(|t| t.id == id)
                                            {
                                                let trimmed = val.trim();
                                                t.custom_title = (!trimmed.is_empty())
                                                    .then(|| trimmed.to_string());
                                                this.schedule_save_session(cx);
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        } else if k.eq_ignore_ascii_case("backspace") {
                                            if let Some((_, val)) = &mut this.renaming_tab {
                                                val.pop();
                                                cx.notify();
                                            }
                                            cx.stop_propagation();
                                        } else if !ks.modifiers.control
                                            && !ks.modifiers.platform
                                            && !ks.modifiers.alt
                                            && let Some(ch) = ks.key_char.as_deref()
                                            && !ch.is_empty()
                                        {
                                            if let Some((_, val)) = &mut this.renaming_tab {
                                                val.push_str(ch);
                                                cx.notify();
                                            }
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .child(format!("{draft}│"))
                                .into_any_element()
                        } else {
                            div()
                                .text_size(px(12.0))
                                .text_color(text_col)
                                .truncate()
                                .max_w(px(180.0))
                                .child(title)
                                .into_any_element()
                        })
                        .when(pane_count > 1, |el| {
                            el.child(
                                div()
                                    .px(px(4.0))
                                    .rounded(px(3.0))
                                    .bg(self.theme.accent_fill())
                                    .text_size(px(10.0))
                                    .text_color(self.theme.accent_text)
                                    .child(pane_count.to_string()),
                            )
                        })
                        .when(tab_count > 1 || is_active, |el| {
                            el.child(
                                div()
                                    .id(("tab-close", tab_id))
                                    .px(px(3.0))
                                    .rounded(px(3.0))
                                    .text_size(px(12.0))
                                    .text_color(self.theme.text_muted)
                                    .hover(|s| s.text_color(self.theme.danger))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_tab_at(idx, window, cx);
                                    }))
                                    .child("×"),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(2.0))
                        .bg(if is_active {
                            self.theme.accent
                        } else {
                            self.theme.bg_window
                        }),
                );

            tab_scroll = tab_scroll.child(tab_el);
        }

        // Empty titlebar spacer: dragging here moves the window, double-clicking zooms/minimizes.
        let drag_spacer = div().flex_1().min_w(px(16.0)).h_full();
        #[cfg(target_os = "windows")]
        let drag_spacer = drag_spacer.window_control_area(WindowControlArea::Drag);
        #[cfg(not(target_os = "windows"))]
        let drag_spacer = drag_spacer.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let drag_spacer = drag_spacer.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);
        tabs_area = tabs_area.child(tab_scroll).child(drag_spacer);

        let controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            // New Tab
            .child(
                div()
                    .id("btn-new-tab")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .text_size(px(15.0))
                    .text_color(self.theme.text_secondary)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let cwd = this.active_cwd(cx);
                        this.add_tab(cwd, cx);
                    }))
                    .tooltip(hint_tooltip("New Tab", Some(shortcuts::NEW_TAB)))
                    .child("+"),
            )
            // Split Right icon (drawn with native rects)
            .child(
                div()
                    .id("btn-split-right")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.split_active(SplitDirection::Horizontal, cx);
                    }))
                    .tooltip(hint_tooltip("Split Right", Some(shortcuts::SPLIT_RIGHT)))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(12.0))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    )
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(12.0))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    ),
            )
            // Split Down icon
            .child(
                div()
                    .id("btn-split-down")
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.split_active(SplitDirection::Vertical, cx);
                    }))
                    .tooltip(hint_tooltip("Split Down", Some(shortcuts::SPLIT_DOWN)))
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(5.5))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    )
                    .child(
                        div()
                            .w(px(12.0))
                            .h(px(5.5))
                            .rounded(px(1.5))
                            .border_1()
                            .border_color(self.theme.text_secondary),
                    ),
            )
            // Keyboard Shortcuts hint pill
            .child(
                div()
                    .id("btn-shortcuts")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .h(px(22.0))
                    .px(px(7.0))
                    .ml(px(2.0))
                    .rounded(px(5.0))
                    .bg(if self.shortcuts_open {
                        self.theme.accent_fill()
                    } else {
                        self.theme.subtle_fill()
                    })
                    .font_family(mono_font_family())
                    .text_size(px(11.0))
                    .text_color(if self.shortcuts_open {
                        self.theme.accent_text
                    } else {
                        self.theme.text_secondary
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| {
                        s.bg(self.theme.bg_tab_hover)
                            .text_color(self.theme.text_primary)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shortcuts_open = !this.shortcuts_open;
                        cx.notify();
                    }))
                    .tooltip(hint_tooltip("Keyboard Shortcuts", Some(shortcuts::SHORTCUTS)))
                    .child(shortcuts::SHORTCUTS_PILL),
            )
            // Settings / Preferences button
            .child(
                div()
                    .id("btn-settings")
                    .group("btn-settings")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(5.0))
                    .bg(if self.settings_open {
                        self.theme.accent_fill()
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_open_settings(&OpenSettings, window, cx);
                    }))
                    .tooltip(hint_tooltip("Preferences", Some(shortcuts::SETTINGS)))
                    .child(
                        svg()
                            .data(SETTINGS_SVG)
                            .size(px(13.5))
                            .text_color(if self.settings_open {
                                self.theme.accent_text
                            } else {
                                self.theme.text_secondary
                            })
                            .group_hover("btn-settings", |s| s.text_color(self.theme.text_primary)),
                    ),
            );

        let right_caption_buttons: Option<gpui::AnyElement> = {
            #[cfg(target_os = "windows")]
            {
                Some(self.render_windows_caption_buttons(window))
            }
            #[cfg(target_os = "linux")]
            {
                self.render_linux_caption_buttons(false, window, cx)
            }
            #[cfg(target_os = "macos")]
            {
                let _ = window;
                None
            }
        };

        let right_pad = if right_caption_buttons.is_some() {
            px(0.0)
        } else {
            px(10.0)
        };

        let bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(TAB_BAR_HEIGHT))
            .w_full()
            .pl(left_pad)
            .pr(right_pad)
            .gap(px(8.0))
            .bg(self.theme.bg_window)
            .border_b_1()
            .border_color(self.theme.border_subtle);
        #[cfg(not(target_os = "windows"))]
        let bar = bar.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let bar = bar.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);

        bar.child(tabs_area)
            .child(controls)
            .children(right_caption_buttons)
            .into_any_element()
    }

}
