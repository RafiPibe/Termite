//! Left sidebar shell, Sessions/Tabs view, directory & project context caches, and keyboard nav.

use super::*;

pub(super) fn explorer_file_icon_color(name: &str, theme: &Theme) -> Rgba {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => gpui::rgb(0xFB923C),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => gpui::rgb(0x38BDF8),
        Some("json" | "toml" | "yaml" | "yml") => gpui::rgb(0xEAB308),
        Some("md" | "txt") => gpui::rgb(0x60A5FA),
        Some("sh" | "zsh" | "bash" | "ps1" | "bat" | "cmd") => gpui::rgb(0x4ADE80),
        Some("css" | "scss" | "html") => gpui::rgb(0xF472B6),
        _ => theme.text_secondary,
    }
}

pub(super) fn is_markdown_filename(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}


impl TermiteWorkspace {
    pub(super) fn cached_dir_entries(&mut self, dir: &str, cx: &mut Context<Self>) -> Vec<DirEntryItem> {
        const TTL: Duration = Duration::from_secs(2);
        let stale = if let Some((fetched_at, items)) = self.drive_dir_cache.get(dir) {
            if fetched_at.elapsed() < TTL {
                return items.clone();
            }
            items.clone()
        } else {
            Vec::new()
        };
        if self.drive_dir_inflight.insert(dir.to_string()) {
            let dir_key = dir.to_string();
            let dir_bg = dir_key.clone();
            let show_hidden = self.config.show_hidden_files;
            cx.spawn(async move |this, cx| {
                let items = cx
                    .background_executor()
                    .spawn(async move { DriveStore::list_dir_entries(&dir_bg, 50, show_hidden) })
                    .await;
                let _ = this.update(cx, |ws, cx| {
                    ws.drive_dir_inflight.remove(&dir_key);
                    ws.drive_dir_cache
                        .insert(dir_key, (Instant::now(), items));
                    cx.notify();
                });
            })
            .detach();
        }
        stale
    }

    pub(super) fn cached_project_context(&mut self, cwd: &str, cx: &mut Context<Self>) -> ProjectContext {
        const TTL: Duration = Duration::from_secs(2);
        let stale = if let Some((cached_cwd, fetched_at, ctx)) = &self.project_ctx_cache
            && cached_cwd == cwd
        {
            if fetched_at.elapsed() < TTL {
                return ctx.clone();
            }
            ctx.clone()
        } else {
            ProjectContext {
                cwd: cwd.to_string(),
                ..Default::default()
            }
        };
        if !cwd.is_empty() && self.project_ctx_inflight.as_deref() != Some(cwd) {
            let cwd_key = cwd.to_string();
            let cwd_bg = cwd_key.clone();
            self.project_ctx_inflight = Some(cwd_key.clone());
            cx.spawn(async move |this, cx| {
                let ctx = cx
                    .background_executor()
                    .spawn(async move { ProjectContext::load(&cwd_bg) })
                    .await;
                let _ = this.update(cx, |ws, cx| {
                    if ws.project_ctx_inflight.as_deref() == Some(cwd_key.as_str()) {
                        ws.project_ctx_inflight = None;
                    }
                    ws.project_ctx_cache = Some((cwd_key, Instant::now(), ctx));
                    cx.notify();
                });
            })
            .detach();
        }
        stale
    }

    pub(super) fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let sidebar_width = self.visible_sidebar_width(window);
        let left_pad = if cfg!(target_os = "macos") {
            px(76.0)
        } else {
            px(10.0)
        };

        let active_pane = self.active_pane_entity();
        let (active_cwd, active_branch, branches) = if let Some(p) = &active_pane {
            let pane_ref = p.read(cx);
            (
                pane_ref.cwd(),
                pane_ref.git_branch(),
                pane_ref.git_branches().to_vec(),
            )
        } else {
            (String::new(), None, Vec::new())
        };

        struct SidebarTabRow {
            idx: usize,
            tab_id: u64,
            title: String,
            branch: Option<String>,
            pane_count: usize,
            is_running: bool,
            is_failed: bool,
            dirty_md: bool,
        }
        let tabs_info: Vec<SidebarTabRow> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (branch, is_running, is_failed) = t
                    .panes
                    .get(&t.active_pane)
                    .map(|p| {
                        let pr = p.read(cx);
                        (pr.git_branch(), pr.is_running(), pr.latest_exit_failed())
                    })
                    .unwrap_or((None, false, false));
                let dirty_md = t.markdown.as_ref().is_some_and(|m| m.read(cx).is_dirty());
                SidebarTabRow {
                    idx: i,
                    tab_id: t.id,
                    title: t.title(cx),
                    branch,
                    pane_count: t.root.pane_count(),
                    is_running,
                    is_failed,
                    dirty_md,
                }
            })
            .collect();
        let tab_count = tabs_info.len();
        let active_tab = self.active_tab;

        let sidebar_drag = div().flex_1().h_full();
        #[cfg(target_os = "windows")]
        let sidebar_drag = sidebar_drag.window_control_area(WindowControlArea::Drag);
        #[cfg(not(target_os = "windows"))]
        let sidebar_drag =
            sidebar_drag.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let sidebar_drag =
            sidebar_drag.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);

        #[cfg(target_os = "linux")]
        let left_linux_controls = self.render_linux_caption_buttons(true, window, cx);
        #[cfg(not(target_os = "linux"))]
        let left_linux_controls: Option<gpui::AnyElement> = {
            let _ = window;
            None
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(TAB_BAR_HEIGHT))
            .w_full()
            .pl(if left_linux_controls.is_some() {
                px(0.0)
            } else {
                left_pad
            })
            .pr(px(8.0))
            .border_b_1()
            .border_color(self.theme.border_subtle);
        #[cfg(not(target_os = "windows"))]
        let header = header.on_mouse_down(MouseButton::Left, handle_titlebar_drag_mouse_down);
        #[cfg(target_os = "linux")]
        let header = header.on_mouse_down(MouseButton::Right, handle_titlebar_right_click);

        let header = header
            .children(left_linux_controls)
            .child(self.render_sidebar_toggle_btn(cx))
            .child(sidebar_drag)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .p(px(2.0))
                    .rounded(px(6.0))
                    .bg(gpui::rgba(0x00000033))
                    .child(
                        div()
                            .id("sidebar-tab-sessions")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .bg(if self.sidebar_section == SidebarSection::Sessions {
                                self.theme.bg_tab_active
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_color(if self.sidebar_section == SidebarSection::Sessions {
                                self.theme.text_primary
                            } else {
                                self.theme.text_muted
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.sidebar_section != SidebarSection::Sessions {
                                    this.sidebar_section = SidebarSection::Sessions;
                                    this.schedule_save_session(cx);
                                    cx.notify();
                                }
                            }))
                            .child("Tabs"),
                    )
                    .child(
                        div()
                            .id("sidebar-tab-drive")
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor(CursorStyle::PointingHand)
                            .bg(if self.sidebar_section == SidebarSection::Drive {
                                self.theme.bg_tab_active
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .text_color(if self.sidebar_section == SidebarSection::Drive {
                                self.theme.text_primary
                            } else {
                                self.theme.text_muted
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.sidebar_section != SidebarSection::Drive {
                                    this.sidebar_section = SidebarSection::Drive;
                                    this.schedule_save_session(cx);
                                    cx.notify();
                                }
                            }))
                            .child("Drive"),
                    ),
            );

        let body = match self.sidebar_section {
            SidebarSection::Sessions => {
                let mut content = div()
                    .id("sidebar-sessions-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .p(px(10.0))
                    .gap(px(12.0));

                // Open Tabs section
                let mut tabs_col = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(4.0))
                            .pb(px(2.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(self.theme.text_muted)
                                    .child("SESSIONS"),
                            )
                            .child(
                                div()
                                    .id("sidebar-new-tab")
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .text_size(px(13.0))
                                    .text_color(self.theme.text_secondary)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| {
                                        s.bg(self.theme.bg_tab_hover)
                                            .text_color(self.theme.text_primary)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let cwd = this.active_cwd(cx);
                                        this.add_tab(cwd, cx);
                                    }))
                                    .child("+"),
                            ),
                    );

                for SidebarTabRow {
                    idx,
                    tab_id,
                    title,
                    branch,
                    pane_count,
                    is_running,
                    is_failed,
                    dirty_md,
                } in tabs_info
                {
                    let is_active = idx == active_tab;
                    let status_dot_color = if dirty_md {
                        Some(gpui::rgb(0xF59E0B))
                    } else if is_running {
                        Some(self.theme.accent)
                    } else if is_failed {
                        Some(self.theme.danger)
                    } else {
                        None
                    };
                    tabs_col = tabs_col.child(
                        div()
                            .id(("sidebar-tab-item", tab_id))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .w_full()
                            .px(px(8.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .bg(if is_active {
                                self.theme.bg_tab_active
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .border_1()
                            .border_color(if is_active {
                                self.theme.border_subtle
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| {
                                if is_active {
                                    s
                                } else {
                                    s.bg(self.theme.bg_tab_hover)
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_tab(idx, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(22.0))
                                            .rounded(px(5.0))
                                            .flex_shrink_0()
                                            .bg(self.theme.hover_overlay())
                                            .font_family(mono_font_family())
                                            .text_size(px(10.5))
                                            .text_color(if is_active {
                                                self.theme.accent
                                            } else {
                                                self.theme.text_secondary
                                            })
                                            .child(">_"),
                                    )
                                    .when_some(status_dot_color, |el, col| {
                                        el.child(
                                            div()
                                                .size(px(6.0))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(col),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .font_weight(if is_active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(title),
                                            )
                                            .when_some(branch, |el, b| {
                                                el.child(
                                                    div()
                                                        .font_family(mono_font_family())
                                                        .text_size(px(10.5))
                                                        .text_color(self.theme.text_muted)
                                                        .truncate()
                                                        .child(format!("⎇ {b}")),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .when(pane_count > 1, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.0))
                                                .rounded(px(3.0))
                                                .bg(gpui::rgba(0x3B82F626))
                                                .text_size(px(10.0))
                                                .text_color(self.theme.accent)
                                                .child(pane_count.to_string()),
                                        )
                                    })
                                    .when(tab_count > 1, |el| {
                                        el.child(
                                            div()
                                                .id(("sidebar-tab-close", tab_id))
                                                .px(px(4.0))
                                                .rounded(px(3.0))
                                                .text_size(px(12.0))
                                                .text_color(self.theme.text_muted)
                                                .hover(|s| s.text_color(self.theme.danger))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.close_tab_at(idx, window, cx);
                                                }))
                                                .child("×"),
                                        )
                                    }),
                            ),
                    );
                }

                content = content.child(tabs_col);

                // Git Branches section (if inside a git repo)
                if !branches.is_empty() {
                    let mut br_col = div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(self.theme.border_subtle)
                        .child(
                            div()
                                .px(px(4.0))
                                .pb(px(4.0))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(self.theme.text_muted)
                                .child("GIT BRANCHES"),
                        );

                    for (idx, branch) in branches.into_iter().take(14).enumerate() {
                        let is_current = active_branch.as_deref() == Some(branch.as_str());
                        let branch_cmd = format!("git switch -- {}", escape_shell_arg(&branch));
                        br_col = br_col.child(
                            div()
                                .id(("sidebar-branch", idx as u64))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(if is_current {
                                    gpui::rgba(0x3B82F626)
                                } else {
                                    gpui::rgba(0x00000000)
                                })
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| {
                                    if is_current {
                                        s
                                    } else {
                                        s.bg(self.theme.bg_tab_hover)
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !is_current {
                                        this.run_in_active_pane(&branch_cmd, cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .font_family(mono_font_family())
                                        .text_size(px(11.5))
                                        .text_color(if is_current {
                                            gpui::rgb(0x93C5FD)
                                        } else {
                                            self.theme.text_secondary
                                        })
                                        .truncate()
                                        .child(format!("⎇ {branch}")),
                                )
                                .when(is_current, |el| {
                                    el.child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(self.theme.accent)
                                            .child("●"),
                                    )
                                }),
                        );
                    }

                    content = content.child(br_col);
                }

                content.into_any_element()
            }
            SidebarSection::Drive => {
                self.render_drive_sidebar_body(&active_cwd, active_branch, cx)
            }
        };

        let resize_handle = div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(5.0))
            .cursor(CursorStyle::ResizeLeftRight)
            .when(self.sidebar_drag_offset.is_some(), |el| {
                el.bg(self.theme.border_focus)
            })
            .hover(|s| s.bg(self.theme.border_focus))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.sidebar_drag_offset =
                        Some(this.visible_sidebar_width(window) - f32::from(ev.position.x));
                    cx.notify();
                }),
            );

        div()
            .id("sidebar-root")
            .track_focus(&self.sidebar_focus)
            .relative()
            .flex()
            .flex_col()
            .w(px(sidebar_width))
            .h_full()
            .flex_shrink_0()
            .bg(self.theme.bg_window)
            .border_r_1()
            .border_color(self.theme.border_subtle)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                let ks = &ev.keystroke;
                let key = ks.key.as_str();
                match this.sidebar_section {
                    SidebarSection::Sessions => {
                        if key.eq_ignore_ascii_case("down") && !this.tabs.is_empty() {
                            let next = (this.active_tab + 1) % this.tabs.len();
                            this.select_tab(next, cx);
                            cx.stop_propagation();
                        } else if key.eq_ignore_ascii_case("up") && !this.tabs.is_empty() {
                            let prev = (this.active_tab + this.tabs.len() - 1) % this.tabs.len();
                            this.select_tab(prev, cx);
                            cx.stop_propagation();
                        }
                    }
                    SidebarSection::Drive => {
                        if this.open_notebook_id.is_some() {
                            return;
                        }
                        let cwd = this.active_cwd(cx).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                        if cwd.is_empty() {
                            return;
                        }
                        let expanded = this.drive_expanded_dirs.clone();
                        let cache = &this.drive_dir_cache;
                        let rows = DriveStore::build_explorer_tree(&cwd, &expanded, 4, 120, &mut |dir| {
                            cache.get(dir).map(|(_, items)| items.clone()).unwrap_or_default()
                        });
                        if rows.is_empty() {
                            return;
                        }
                        let cur_idx = this
                            .drive_selected_path
                            .as_deref()
                            .and_then(|sel| rows.iter().position(|r| r.full_path == sel));
                        if key.eq_ignore_ascii_case("down") {
                            let next = cur_idx.map(|i| (i + 1).min(rows.len() - 1)).unwrap_or(0);
                            this.drive_selected_path = Some(rows[next].full_path.clone());
                            cx.stop_propagation();
                            cx.notify();
                        } else if key.eq_ignore_ascii_case("up") {
                            let prev = cur_idx.map(|i| i.saturating_sub(1)).unwrap_or(0);
                            this.drive_selected_path = Some(rows[prev].full_path.clone());
                            cx.stop_propagation();
                            cx.notify();
                        } else if key.eq_ignore_ascii_case("right")
                            && let Some(i) = cur_idx
                            && rows[i].is_dir
                        {
                            this.drive_expanded_dirs.insert(rows[i].full_path.clone());
                            cx.stop_propagation();
                            cx.notify();
                        } else if key.eq_ignore_ascii_case("left")
                            && let Some(i) = cur_idx
                        {
                            if rows[i].is_dir && this.drive_expanded_dirs.remove(&rows[i].full_path) {
                                cx.stop_propagation();
                                cx.notify();
                            } else if let Some(parent) = Path::new(&rows[i].full_path).parent() {
                                let p_str = parent.to_string_lossy().into_owned();
                                if rows.iter().any(|r| r.full_path == p_str) {
                                    this.drive_selected_path = Some(p_str);
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            }
                        } else if (key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return"))
                            && let Some(i) = cur_idx
                        {
                            let row = &rows[i];
                            if row.is_dir {
                                if ks.modifiers.shift {
                                    let cmd = shell_cd_command(&row.full_path);
                                    this.run_in_active_pane(&cmd, cx);
                                } else if !this.drive_expanded_dirs.remove(&row.full_path) {
                                    this.drive_expanded_dirs.insert(row.full_path.clone());
                                }
                            } else if is_markdown_filename(&row.name) {
                                let p = PathBuf::from(&row.full_path);
                                if this.active_markdown().is_some() {
                                    this.request_leave_markdown(PendingMarkdownAction::OpenFile(p), cx);
                                } else {
                                    this.open_markdown_file_now(p, cx);
                                }
                            } else {
                                let rel = Path::new(&row.full_path)
                                    .strip_prefix(&cwd)
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .unwrap_or_else(|_| row.name.clone());
                                this.insert_text_in_active_pane(&escape_shell_arg(&rel), cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }
            }))
            .child(header)
            .child(body)
            .child(resize_handle)
            .into_any_element()
    }
}
