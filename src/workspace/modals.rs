//! Workspace modal overlays: Shortcuts, Preferences, Drive CRUD, unsaved changes, close prompt, and toasts.

use super::*;

impl TermiteWorkspace {
    pub(super) fn render_shortcuts_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let rows: &[(&str, &[(&str, &str)])] = &[
            (
                "TABS, WINDOWS & SPLIT PANES",
                &[
                    (shortcuts::NEW_WINDOW, "New window"),
                    (shortcuts::NEW_TAB, "New tab"),
                    (shortcuts::CLOSE_PANE, "Close pane / tab"),
                    (shortcuts::SPLIT_RIGHT, "Split right"),
                    (shortcuts::SPLIT_DOWN, "Split down"),
                    (shortcuts::ZOOM_PANE, "Zoom / unzoom split pane"),
                    (shortcuts::PANE_CYCLE, "Next / previous pane"),
                    (shortcuts::TAB_CYCLE, "Next / previous tab"),
                    ("⌘1–9 / Alt+1–9", "Jump to tab 1–9"),
                    ("Drag Tab", "Drop on edge to split"),
                ],
            ),
            (
                "SIDEBAR & PROMPT",
                &[
                    (shortcuts::TOGGLE_SIDEBAR_PAIR, "Toggle sidebar"),
                    ("Ctrl+R", "Reverse history search"),
                    (shortcuts::UNDO_REDO, "Undo / redo input"),
                    (shortcuts::FIND, "Find in pane / document"),
                    (shortcuts::SAVE, "Save Markdown document"),
                    ("↑  /  ↓", "Pick suggestion (or history)"),
                    ("Tab / → / ↵", "Accept picked suggestion"),
                    ("Esc", "Hide popup / close modal"),
                    (shortcuts::NEWLINE, "Insert newline"),
                ],
            ),
            (
                "VIEW & PREFERENCES",
                &[
                    (shortcuts::SETTINGS, "Open Preferences"),
                    (shortcuts::TOGGLE_MODE, "Blocks / Classic mode"),
                    (shortcuts::CLEAR_BLOCKS, "Clear blocks"),
                    (shortcuts::ZOOM_TRIPLE, "Zoom in / out / reset"),
                    (shortcuts::SHORTCUTS, "Toggle shortcuts"),
                ],
            ),
        ];

        let mut card = div()
            .flex()
            .flex_col()
            .w(px(480.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(self.theme.bg_elevated)
            .border_1()
            .border_color(self.theme.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(10.0))
                    .bg(self.theme.bg_surface)
                    .border_b_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child("Keyboard Shortcuts"),
                    )
                    .child(
                        div()
                            .id("shortcuts-close")
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(px(12.0))
                            .text_color(self.theme.text_muted)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| {
                                s.bg(self.theme.bg_tab_hover)
                                    .text_color(self.theme.text_primary)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.shortcuts_open = false;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            );

        let mut body = div()
            .id("shortcuts-scroll-body")
            .flex()
            .flex_col()
            .max_h(px(520.0))
            .overflow_y_scroll()
            .p(px(14.0))
            .gap(px(12.0));
        for &(section, items) in rows {
            let mut sec = div().flex().flex_col().gap(px(5.0)).child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.theme.text_muted)
                    .child(section),
            );
            for &(key, desc) in items {
                sec = sec.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .py(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(self.theme.text_secondary)
                                .child(desc),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(self.theme.accent_fill())
                                .font_family(mono_font_family())
                                .text_size(px(11.0))
                                .text_color(self.theme.accent_text)
                                .child(key),
                        ),
                );
            }
            body = body.child(sec);
        }

        card = card.child(body);

        deferred(
            div()
                .id("shortcuts-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000066))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.shortcuts_open = false;
                        cx.notify();
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }

    pub(super) fn render_settings_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let active_theme = self.config.theme;
        let active_mode = self.config.default_mode;
        let active_osc = self.config.osc52_clipboard;
        let show_hidden = self.config.show_hidden_files;
        let confirm_close = self.config.confirm_on_close;
        let font_editing = self.settings_editing == Some(SettingsField::FontFamily);
        let shell_editing = self.settings_editing == Some(SettingsField::Shell);
        let font_size_label = format!("{:.1} pt", self.config.font_size);
        let default_font = crate::theme::default_mono_font_family();

        let seg_btn = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .bg(if active {
                    self.theme.accent
                } else {
                    self.theme.subtle_fill()
                })
                .border_1()
                .border_color(if active {
                    self.theme.accent
                } else {
                    self.theme.border_subtle
                })
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    gpui::rgb(0xFFFFFF)
                } else {
                    self.theme.text_secondary
                })
                .cursor(CursorStyle::PointingHand)
                .hover(|s| {
                    if active {
                        s
                    } else {
                        s.bg(self.theme.hover_overlay())
                            .text_color(self.theme.text_primary)
                    }
                })
                .child(label)
        };

        let card = div()
            .id("settings-card")
            .track_focus(&self.settings_focus)
            .flex()
            .flex_col()
            .w(px(520.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(self.theme.bg_elevated)
            .border_1()
            .border_color(self.theme.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                let key = ks.key.as_str();
                if key.eq_ignore_ascii_case("escape") {
                    if this.settings_editing.take().is_none() {
                        this.settings_open = false;
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let Some(field) = this.settings_editing else {
                    return;
                };
                if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
                    match field {
                        SettingsField::FontFamily => {
                            let trimmed = this.settings_font_draft.trim();
                            this.config.font_family =
                                (!trimmed.is_empty()).then(|| trimmed.to_string());
                        }
                        SettingsField::Shell => {
                            let trimmed = this.settings_shell_draft.trim();
                            this.config.shell =
                                (!trimmed.is_empty()).then(|| trimmed.to_string());
                        }
                    }
                    this.settings_editing = None;
                    this.apply_config_change(cx);
                    this.show_toast("Preferences saved", false, cx);
                    cx.stop_propagation();
                    return;
                }
                let draft = match field {
                    SettingsField::FontFamily => &mut this.settings_font_draft,
                    SettingsField::Shell => &mut this.settings_shell_draft,
                };
                if key.eq_ignore_ascii_case("backspace") {
                    draft.pop();
                    cx.stop_propagation();
                    cx.notify();
                } else if (ks.modifiers.platform || ks.modifiers.control)
                    && key.eq_ignore_ascii_case("v")
                    && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                {
                    draft.push_str(text.lines().next().unwrap_or(""));
                    cx.stop_propagation();
                    cx.notify();
                } else if !ks.modifiers.control
                    && !ks.modifiers.platform
                    && !ks.modifiers.alt
                    && let Some(ch) = ks.key_char.as_deref()
                    && !ch.is_empty()
                {
                    draft.push_str(ch);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(12.0))
                    .bg(self.theme.bg_surface)
                    .border_b_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child("Preferences"),
                    )
                    .child(
                        div()
                            .id("settings-close")
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .text_size(px(13.0))
                            .text_color(self.theme.text_muted)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| {
                                s.bg(self.theme.bg_tab_hover)
                                    .text_color(self.theme.text_primary)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_open = false;
                                this.settings_editing = None;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex()
                    .flex_col()
                    .max_h(px(540.0))
                    .overflow_y_scroll()
                    .p(px(16.0))
                    .gap(px(16.0))
                    // Appearance
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(self.theme.text_muted)
                                    .child("APPEARANCE"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Theme"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(6.0))
                                            .child(
                                                seg_btn(
                                                    "pref-theme-dark",
                                                    "Dark",
                                                    active_theme == ThemePreset::Dark,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.theme = ThemePreset::Dark;
                                                    this.apply_config_change(cx);
                                                })),
                                            )
                                            .child(
                                                seg_btn(
                                                    "pref-theme-light",
                                                    "Light",
                                                    active_theme == ThemePreset::Light,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.theme = ThemePreset::Light;
                                                    this.apply_config_change(cx);
                                                })),
                                            )
                                            .child(
                                                seg_btn(
                                                    "pref-theme-hc",
                                                    "High Contrast",
                                                    active_theme == ThemePreset::HighContrast,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.theme = ThemePreset::HighContrast;
                                                    this.apply_config_change(cx);
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Font Size"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                seg_btn("pref-font-dec", "−", false).on_click(
                                                    cx.listener(|this, _, _, cx| {
                                                        this.apply_font_size(
                                                            this.font_size - 1.0,
                                                            cx,
                                                        );
                                                    }),
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .min_w(px(58.0))
                                                    .text_center()
                                                    .font_family(mono_font_family())
                                                    .text_size(px(12.0))
                                                    .text_color(self.theme.text_primary)
                                                    .child(font_size_label),
                                            )
                                            .child(
                                                seg_btn("pref-font-inc", "+", false).on_click(
                                                    cx.listener(|this, _, _, cx| {
                                                        this.apply_font_size(
                                                            this.font_size + 1.0,
                                                            cx,
                                                        );
                                                    }),
                                                ),
                                            )
                                            .child(
                                                seg_btn("pref-font-reset", "Reset", false)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.apply_font_size(DEFAULT_FONT_SIZE, cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Monospace Font Family"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("pref-font-input")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(px(9.0))
                                                    .py(px(5.0))
                                                    .rounded(px(5.0))
                                                    .bg(self.theme.bg_input)
                                                    .border_1()
                                                    .border_color(if font_editing {
                                                        self.theme.border_focus
                                                    } else {
                                                        self.theme.border_subtle
                                                    })
                                                    .font_family(mono_font_family())
                                                    .text_size(px(12.0))
                                                    .text_color(
                                                        if self.settings_font_draft.is_empty()
                                                            && !font_editing
                                                        {
                                                            self.theme.text_muted
                                                        } else {
                                                            self.theme.text_primary
                                                        },
                                                    )
                                                    .cursor(CursorStyle::IBeam)
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.settings_editing =
                                                            Some(SettingsField::FontFamily);
                                                        this.settings_focus.focus(window, cx);
                                                        cx.notify();
                                                    }))
                                                    .child(if font_editing {
                                                        format!("{}│", self.settings_font_draft)
                                                    } else if self.settings_font_draft.is_empty() {
                                                        format!("Default ({default_font})")
                                                    } else {
                                                        self.settings_font_draft.clone()
                                                    }),
                                            )
                                            .child(
                                                seg_btn("pref-font-apply", "Apply", font_editing)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let trimmed =
                                                            this.settings_font_draft.trim();
                                                        this.config.font_family =
                                                            (!trimmed.is_empty())
                                                                .then(|| trimmed.to_string());
                                                        this.settings_editing = None;
                                                        this.apply_config_change(cx);
                                                        this.show_toast(
                                                            "Font family updated",
                                                            false,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                seg_btn("pref-font-clear", "Clear", false)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.settings_font_draft.clear();
                                                        this.config.font_family = None;
                                                        this.settings_editing = None;
                                                        this.apply_config_change(cx);
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    // Terminal & Shell
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .pt(px(10.0))
                            .border_t_1()
                            .border_color(self.theme.border_subtle)
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(self.theme.text_muted)
                                    .child("TERMINAL & SHELL"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Default View Mode"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(6.0))
                                            .child(
                                                seg_btn(
                                                    "pref-mode-blocks",
                                                    "Blocks",
                                                    active_mode == DefaultViewMode::Blocks,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.default_mode =
                                                        DefaultViewMode::Blocks;
                                                    this.persist_config_bg(cx);
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                seg_btn(
                                                    "pref-mode-classic",
                                                    "Classic",
                                                    active_mode == DefaultViewMode::Classic,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.default_mode =
                                                        DefaultViewMode::Classic;
                                                    this.persist_config_bg(cx);
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(self.theme.text_primary)
                                                    .child("OSC 52 Clipboard"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .text_color(self.theme.text_muted)
                                                    .child("Allow terminal apps to write clipboard"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(6.0))
                                            .child(
                                                seg_btn(
                                                    "pref-osc-off",
                                                    "Off",
                                                    active_osc == Osc52Policy::Off,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.osc52_clipboard = Osc52Policy::Off;
                                                    this.apply_config_change(cx);
                                                })),
                                            )
                                            .child(
                                                seg_btn(
                                                    "pref-osc-write",
                                                    "Allow Write",
                                                    active_osc == Osc52Policy::WriteOnly,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.config.osc52_clipboard =
                                                        Osc52Policy::WriteOnly;
                                                    this.apply_config_change(cx);
                                                })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Shell Override (applies to new panes)"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("pref-shell-input")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(px(9.0))
                                                    .py(px(5.0))
                                                    .rounded(px(5.0))
                                                    .bg(self.theme.bg_input)
                                                    .border_1()
                                                    .border_color(if shell_editing {
                                                        self.theme.border_focus
                                                    } else {
                                                        self.theme.border_subtle
                                                    })
                                                    .font_family(mono_font_family())
                                                    .text_size(px(12.0))
                                                    .text_color(
                                                        if self.settings_shell_draft.is_empty()
                                                            && !shell_editing
                                                        {
                                                            self.theme.text_muted
                                                        } else {
                                                            self.theme.text_primary
                                                        },
                                                    )
                                                    .cursor(CursorStyle::IBeam)
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.settings_editing =
                                                            Some(SettingsField::Shell);
                                                        this.settings_focus.focus(window, cx);
                                                        cx.notify();
                                                    }))
                                                    .child(if shell_editing {
                                                        format!("{}│", self.settings_shell_draft)
                                                    } else if self.settings_shell_draft.is_empty() {
                                                        "System default shell".to_string()
                                                    } else {
                                                        self.settings_shell_draft.clone()
                                                    }),
                                            )
                                            .child(
                                                seg_btn("pref-shell-apply", "Apply", shell_editing)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let trimmed =
                                                            this.settings_shell_draft.trim();
                                                        this.config.shell = (!trimmed.is_empty())
                                                            .then(|| trimmed.to_string());
                                                        this.settings_editing = None;
                                                        this.apply_config_change(cx);
                                                        this.show_toast(
                                                            "Shell preference saved",
                                                            false,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                seg_btn("pref-shell-clear", "Clear", false)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.settings_shell_draft.clear();
                                                        this.config.shell = None;
                                                        this.settings_editing = None;
                                                        this.apply_config_change(cx);
                                                    })),
                                            ),
                                    ),
                            ),
                    )
                    // Workspace
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .pt(px(10.0))
                            .border_t_1()
                            .border_color(self.theme.border_subtle)
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(self.theme.text_muted)
                                    .child("WORKSPACE"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Show Hidden Files in Explorer"),
                                    )
                                    .child(
                                        seg_btn(
                                            "pref-hidden-toggle",
                                            if show_hidden { "Shown" } else { "Hidden" },
                                            show_hidden,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.config.show_hidden_files =
                                                !this.config.show_hidden_files;
                                            this.drive_dir_cache.clear();
                                            this.persist_config_bg(cx);
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(self.theme.text_primary)
                                            .child("Confirm Before Closing Window"),
                                    )
                                    .child(
                                        seg_btn(
                                            "pref-confirm-toggle",
                                            if confirm_close { "On" } else { "Off" },
                                            confirm_close,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.config.confirm_on_close =
                                                !this.config.confirm_on_close;
                                            this.persist_config_bg(cx);
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    ),
            );

        deferred(
            div()
                .id("settings-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000066))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        this.settings_editing = None;
                        cx.notify();
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }

    fn submit_drive_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.drive_modal.clone() else {
            return;
        };
        match modal {
            DriveModal::NewMarkdown { dir, filename } => {
                if self.create_markdown_file_named(&dir, &filename, cx) {
                    self.drive_modal = None;
                }
            }
            DriveModal::WorkflowForm {
                edit_id,
                name,
                command,
                description,
                ..
            } => {
                if command.trim().is_empty() {
                    self.show_toast("Command cannot be empty", true, cx);
                    return;
                }
                if let Some(id) = edit_id {
                    self.drive.update_workflow(id, name, command, description);
                    self.show_toast("Workflow updated", false, cx);
                } else {
                    self.drive.add_workflow(name, command, description);
                    self.show_toast("Workflow created", false, cx);
                }
                self.drive_modal = None;
                cx.notify();
            }
            DriveModal::NewNotebook { title } => {
                if let Some(id) = self.drive.add_notebook(title.clone()) {
                    self.open_notebook_id = Some(id);
                    self.show_toast(format!("Created notebook \"{}\"", title.trim()), false, cx);
                    self.drive_modal = None;
                    cx.notify();
                } else {
                    self.show_toast("Notebook title cannot be empty", true, cx);
                }
            }
            DriveModal::AddNotebookStep {
                notebook_id,
                heading,
                note,
                command,
                ..
            } => {
                if command.trim().is_empty() {
                    self.show_toast("Step command cannot be empty", true, cx);
                    return;
                }
                self.drive
                    .add_notebook_step(notebook_id, heading, note, command);
                self.show_toast("Step added", false, cx);
                self.drive_modal = None;
                cx.notify();
            }
        }
    }

    pub(super) fn render_drive_modal_overlay(
        &self,
        modal: DriveModal,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (title, fields): (&str, Vec<(&str, &str, String, bool)>) = match &modal {
            DriveModal::NewMarkdown { filename, .. } => (
                "New Markdown File",
                vec![("Filename", "notes.md", filename.clone(), true)],
            ),
            DriveModal::WorkflowForm {
                edit_id,
                name,
                command,
                description,
                active_field,
            } => (
                if edit_id.is_some() {
                    "Edit Workflow"
                } else {
                    "New Workflow"
                },
                vec![
                    ("Name", "Build Release", name.clone(), *active_field == 0),
                    (
                        "Command",
                        "cargo build --release",
                        command.clone(),
                        *active_field == 1,
                    ),
                    (
                        "Description",
                        "Optional short note",
                        description.clone(),
                        *active_field == 2,
                    ),
                ],
            ),
            DriveModal::NewNotebook { title } => (
                "New Notebook",
                vec![("Title", "Deploy Checklist", title.clone(), true)],
            ),
            DriveModal::AddNotebookStep {
                heading,
                note,
                command,
                active_field,
                ..
            } => (
                "Add Notebook Step",
                vec![
                    ("Heading", "1. Run tests", heading.clone(), *active_field == 0),
                    (
                        "Command",
                        "cargo test",
                        command.clone(),
                        *active_field == 1,
                    ),
                    (
                        "Note",
                        "Optional description",
                        note.clone(),
                        *active_field == 2,
                    ),
                ],
            ),
        };

        let mut fields_col = div().flex().flex_col().gap(px(10.0)).p(px(16.0));
        for (idx, (label, placeholder, value, is_active)) in fields.into_iter().enumerate() {
            fields_col = fields_col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(self.theme.text_secondary)
                            .child(label.to_string()),
                    )
                    .child(
                        div()
                            .id(("drive-modal-field", idx as u64))
                            .w_full()
                            .px(px(9.0))
                            .py(px(6.0))
                            .rounded(px(5.0))
                            .bg(self.theme.bg_input)
                            .border_1()
                            .border_color(if is_active {
                                self.theme.border_focus
                            } else {
                                self.theme.border_subtle
                            })
                            .font_family(mono_font_family())
                            .text_size(px(12.0))
                            .text_color(if value.is_empty() && !is_active {
                                self.theme.text_muted
                            } else {
                                self.theme.text_primary
                            })
                            .cursor(CursorStyle::IBeam)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                match &mut this.drive_modal {
                                    Some(DriveModal::WorkflowForm { active_field, .. })
                                    | Some(DriveModal::AddNotebookStep { active_field, .. }) => {
                                        *active_field = idx;
                                    }
                                    _ => {}
                                }
                                this.drive_modal_focus.focus(window, cx);
                                cx.notify();
                            }))
                            .child(if is_active {
                                format!("{value}│")
                            } else if value.is_empty() {
                                placeholder.to_string()
                            } else {
                                value
                            }),
                    ),
            );
        }

        let card = div()
            .id("drive-modal-card")
            .track_focus(&self.drive_modal_focus)
            .flex()
            .flex_col()
            .w(px(420.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(self.theme.bg_elevated)
            .border_1()
            .border_color(self.theme.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                let key = ks.key.as_str();
                if key.eq_ignore_ascii_case("escape") {
                    this.drive_modal = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
                    this.submit_drive_modal(cx);
                    cx.stop_propagation();
                    return;
                }
                if key.eq_ignore_ascii_case("tab") {
                    match &mut this.drive_modal {
                        Some(DriveModal::WorkflowForm { active_field, .. })
                        | Some(DriveModal::AddNotebookStep { active_field, .. }) => {
                            if ks.modifiers.shift {
                                *active_field = (*active_field + 2) % 3;
                            } else {
                                *active_field = (*active_field + 1) % 3;
                            }
                            cx.notify();
                        }
                        _ => {}
                    }
                    cx.stop_propagation();
                    return;
                }
                let target: Option<&mut String> = match &mut this.drive_modal {
                    Some(DriveModal::NewMarkdown { filename, .. }) => Some(filename),
                    Some(DriveModal::NewNotebook { title }) => Some(title),
                    Some(DriveModal::WorkflowForm {
                        name,
                        command,
                        description,
                        active_field,
                        ..
                    }) => Some(match *active_field {
                        0 => name,
                        1 => command,
                        _ => description,
                    }),
                    Some(DriveModal::AddNotebookStep {
                        heading,
                        command,
                        note,
                        active_field,
                        ..
                    }) => Some(match *active_field {
                        0 => heading,
                        1 => command,
                        _ => note,
                    }),
                    None => None,
                };
                if let Some(buf) = target {
                    if key.eq_ignore_ascii_case("backspace") {
                        buf.pop();
                        cx.stop_propagation();
                        cx.notify();
                    } else if (ks.modifiers.platform || ks.modifiers.control)
                        && key.eq_ignore_ascii_case("v")
                        && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                    {
                        buf.push_str(text.lines().next().unwrap_or(""));
                        cx.stop_propagation();
                        cx.notify();
                    } else if !ks.modifiers.control
                        && !ks.modifiers.platform
                        && !ks.modifiers.alt
                        && let Some(ch) = ks.key_char.as_deref()
                        && !ch.is_empty()
                    {
                        buf.push_str(ch);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .child(
                div()
                    .px(px(16.0))
                    .py(px(11.0))
                    .bg(self.theme.bg_surface)
                    .border_b_1()
                    .border_color(self.theme.border_subtle)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.theme.text_primary)
                    .child(title),
            )
            .child(fields_col)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(self.theme.bg_surface)
                    .border_t_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .id("drive-modal-cancel")
                            .px(px(11.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(self.theme.hover_overlay())
                            .text_size(px(12.0))
                            .text_color(self.theme.text_primary)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drive_modal = None;
                                cx.notify();
                            }))
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .id("drive-modal-submit")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(self.theme.accent)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::rgb(0xFFFFFF))
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_drive_modal(cx);
                            }))
                            .child("Save"),
                    ),
            );

        deferred(
            div()
                .id("drive-modal-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000077))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.drive_modal = None;
                        cx.notify();
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }

    pub(super) fn render_toast_overlay(&self, toast: &ToastMessage, cx: &mut Context<Self>) -> gpui::AnyElement {
        let border = if toast.is_error {
            self.theme.danger
        } else {
            self.theme.border_strong
        };
        let fg = if toast.is_error {
            self.theme.danger
        } else {
            self.theme.text_primary
        };
        deferred(
            div()
                .id(("toast-pill", toast.seq))
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .max_w(px(360.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(self.theme.bg_elevated)
                .border_1()
                .border_color(border)
                .shadow_lg()
                .text_size(px(12.0))
                .text_color(fg)
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toast = None;
                    cx.notify();
                }))
                .child(toast.message.clone()),
        )
        .into_any_element()
    }

    pub(super) fn render_unsaved_markdown_overlay(
        &self,
        action: PendingMarkdownAction,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let filename = match &action {
            PendingMarkdownAction::CloseTab(idx) => self
                .tabs
                .get(*idx)
                .and_then(|t| t.markdown.as_ref())
                .map(|md| md.read(cx).file_name()),
            _ => self.active_markdown().map(|md| md.read(cx).file_name()),
        }
        .unwrap_or_else(|| "file.md".to_string());
        let discard_action = action.clone();
        let save_action = action;

        let card = div()
            .id("unsaved-md-card")
            .track_focus(&self.unsaved_markdown_focus)
            .flex()
            .flex_col()
            .w(px(400.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(self.theme.bg_elevated)
            .border_1()
            .border_color(self.theme.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    this.unsaved_markdown_prompt = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(16.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child(format!("Save changes to {filename}?")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(self.theme.text_secondary)
                            .child("Your edits will be lost if you continue without saving."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(self.theme.bg_surface)
                    .border_t_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .id("unsaved-md-cancel")
                            .px(px(11.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(gpui::rgba(0xFFFFFF12))
                            .text_size(px(12.0))
                            .text_color(self.theme.text_primary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgba(0xFFFFFF24)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.unsaved_markdown_prompt = None;
                                cx.notify();
                            }))
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .id("unsaved-md-discard")
                            .px(px(11.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(gpui::rgba(0xEF444428))
                            .text_size(px(12.0))
                            .text_color(gpui::rgb(0xFCA5A5))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgb(0xB91C1C)).text_color(gpui::rgb(0xFFFFFF)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.unsaved_markdown_prompt = None;
                                this.perform_markdown_action(discard_action.clone(), cx);
                            }))
                            .child("Discard"),
                    )
                    .child(
                        div()
                            .id("unsaved-md-save")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(self.theme.accent)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::rgb(0xFFFFFF))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgb(0x2563EB)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let md_opt = match &save_action {
                                    PendingMarkdownAction::CloseTab(idx) => {
                                        this.tabs.get(*idx).and_then(|t| t.markdown.clone())
                                    }
                                    _ => this.active_markdown(),
                                };
                                let saved = if let Some(md) = md_opt {
                                    md.update(cx, |pane, cx| {
                                        pane.save_to_disk(cx);
                                        !pane.is_dirty()
                                    })
                                } else {
                                    true
                                };
                                if saved {
                                    this.unsaved_markdown_prompt = None;
                                    this.perform_markdown_action(save_action.clone(), cx);
                                } else {
                                    this.unsaved_markdown_prompt = None;
                                    cx.notify();
                                }
                            }))
                            .child("Save & Continue"),
                    ),
            );

        deferred(
            div()
                .id("unsaved-md-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000077))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.unsaved_markdown_prompt = None;
                        cx.notify();
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }

    pub(super) fn render_close_prompt_overlay(
        &self,
        prompt: ClosePrompt,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let tab_count = self.tabs.len();
        let pane_count: usize = self.tabs.iter().map(|t| t.root.pane_count()).sum();
        let tabs_word = if tab_count == 1 { "tab" } else { "tabs" };
        let summary = if pane_count > tab_count {
            format!("You will close {tab_count} {tabs_word} ({pane_count} panes).")
        } else {
            format!("You will close {tab_count} {tabs_word}.")
        };
        let dirty_md_files = self.dirty_markdown_files(cx);
        let dirty_md = (!dirty_md_files.is_empty()).then(|| dirty_md_files.join(", "));
        let cancel_selected = prompt.selected == ClosePromptChoice::Cancel;
        let confirm_selected = prompt.selected == ClosePromptChoice::Confirm;
        let action = prompt.action;

        let card = div()
            .id("close-prompt-card")
            .track_focus(&self.close_prompt_focus)
            .flex()
            .flex_col()
            .w(px(410.0))
            .max_w_full()
            .rounded(px(10.0))
            .bg(self.theme.bg_elevated)
            .border_1()
            .border_color(self.theme.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                let key = ev.keystroke.key.as_str();
                if key.eq_ignore_ascii_case("left") {
                    if let Some(p) = &mut this.close_prompt {
                        p.selected = ClosePromptChoice::Cancel;
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("right") {
                    if let Some(p) = &mut this.close_prompt {
                        p.selected = ClosePromptChoice::Confirm;
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("tab") {
                    if let Some(p) = &mut this.close_prompt {
                        p.selected = match p.selected {
                            ClosePromptChoice::Cancel => ClosePromptChoice::Confirm,
                            ClosePromptChoice::Confirm => ClosePromptChoice::Cancel,
                        };
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("escape") {
                    this.dismiss_close_prompt(window, cx);
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("enter")
                    || key.eq_ignore_ascii_case("return")
                    || key.eq_ignore_ascii_case("space")
                {
                    if let Some(p) = this.close_prompt {
                        match p.selected {
                            ClosePromptChoice::Cancel => this.dismiss_close_prompt(window, cx),
                            ClosePromptChoice::Confirm => this.confirm_close(p.action, window, cx),
                        }
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(16.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .child("Close Termite?"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(self.theme.text_primary)
                            .child(summary),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(self.theme.text_secondary)
                            .child("Your tabs, split panes, folders, and command blocks will be saved automatically."),
                    )
                    .when_some(dirty_md.clone(), |el, filename| {
                        el.child(
                            div()
                                .mt(px(4.0))
                                .px(px(9.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(gpui::rgba(0xF59E0B22))
                                .border_1()
                                .border_color(gpui::rgba(0xF59E0B66))
                                .text_size(px(11.5))
                                .text_color(gpui::rgb(0xFBBF24))
                                .child(format!("Unsaved changes in {filename} will be lost.")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(self.theme.bg_surface)
                    .border_t_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .id("close-prompt-cancel")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if cancel_selected {
                                gpui::rgba(0xFFFFFF24)
                            } else {
                                gpui::rgba(0xFFFFFF12)
                            })
                            .border_2()
                            .border_color(if cancel_selected {
                                gpui::rgba(0x93C5FDCC)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_size(px(12.0))
                            .text_color(self.theme.text_primary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgba(0xFFFFFF24)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_close_prompt(window, cx);
                            }))
                            .child("Cancel"),
                    )
                    .when(dirty_md.is_some(), |el| {
                        el.child(
                            div()
                                .id("close-prompt-save-and-close")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(self.theme.accent)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::rgb(0xFFFFFF))
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(gpui::rgb(0x2563EB)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.save_all_dirty_markdown(cx) {
                                        this.confirm_close(action, window, cx);
                                    } else {
                                        this.dismiss_close_prompt(window, cx);
                                    }
                                }))
                                .child("Save & Close"),
                        )
                    })
                    .child(
                        div()
                            .id("close-prompt-confirm")
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if confirm_selected {
                                gpui::rgb(0xEF4444)
                            } else {
                                gpui::rgb(0xB91C1C)
                            })
                            .border_2()
                            .border_color(if confirm_selected {
                                gpui::rgba(0xFCA5A5EE)
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::rgb(0xFFFFFF))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(gpui::rgb(0xEF4444)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_close(action, window, cx);
                            }))
                            .child(format!("Close {tab_count} {tabs_word}")),
                    ),
            );

        deferred(
            div()
                .id("close-prompt-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000077))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.dismiss_close_prompt(window, cx);
                    }),
                )
                .child(card),
        )
        .into_any_element()
    }
}

