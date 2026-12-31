//! Termite Drive sidebar view: Explorer tree, visited folders, scripts, workflows, and notebooks.

use super::*;
use super::sidebar::{explorer_file_icon_color, is_markdown_filename};

impl TermiteWorkspace {
    pub(super) fn render_drive_sidebar_body(
        &mut self,
        active_cwd: &str,
        active_branch: Option<String>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
                if let Some(nb_id) = self.open_notebook_id
                    && let Some(nb) = self.drive.notebooks.iter().find(|n| n.id == nb_id).cloned()
                {
                    let mut reader = div()
                        .id("sidebar-notebook-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .p(px(10.0))
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .id("nb-back")
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(self.theme.subtle_fill())
                                                .text_size(px(11.0))
                                                .text_color(self.theme.text_secondary)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.text_color(self.theme.text_primary))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_notebook_id = None;
                                                    cx.notify();
                                                }))
                                                .child("← Back"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(self.theme.text_primary)
                                                .truncate()
                                                .child(nb.title),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("nb-add-step")
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(self.theme.accent_fill())
                                                .text_size(px(10.5))
                                                .text_color(self.theme.accent_text)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| {
                                                    s.bg(self.theme.accent)
                                                        .text_color(gpui::rgb(0xFFFFFF))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.drive_modal =
                                                        Some(DriveModal::AddNotebookStep {
                                                            notebook_id: nb_id,
                                                            heading: String::new(),
                                                            note: String::new(),
                                                            command: String::new(),
                                                            active_field: 0,
                                                        });
                                                    this.pending_drive_modal_focus = true;
                                                    cx.notify();
                                                }))
                                                .child("+ Step"),
                                        )
                                        .child(
                                            div()
                                                .id("nb-delete")
                                                .px(px(5.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .text_size(px(10.5))
                                                .text_color(self.theme.text_muted)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| {
                                                    s.bg(self.theme.hover_overlay())
                                                        .text_color(self.theme.danger)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.drive.delete_notebook(nb_id);
                                                    this.open_notebook_id = None;
                                                    this.show_toast("Notebook deleted", false, cx);
                                                    cx.notify();
                                                }))
                                                .child("Delete"),
                                        ),
                                ),
                        );

                    for (idx, step) in nb.steps.into_iter().enumerate() {
                        let cmd_insert = step.command.clone();
                        let cmd_run = step.command.clone();
                        reader = reader.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .p(px(9.0))
                                .rounded(px(6.0))
                                .bg(self.theme.subtle_fill())
                                .border_1()
                                .border_color(self.theme.border_subtle)
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(self.theme.text_primary)
                                                .child(step.heading),
                                        )
                                        .child(
                                            div()
                                                .id(("nb-step-del", idx as u64))
                                                .px(px(4.0))
                                                .text_size(px(11.0))
                                                .text_color(self.theme.text_muted)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.text_color(self.theme.danger))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.drive.delete_notebook_step(nb_id, idx);
                                                    this.show_toast("Step removed", false, cx);
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        ),
                                )
                                .when(!step.note.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(self.theme.text_muted)
                                            .child(step.note),
                                    )
                                })
                                .child(
                                    div()
                                        .p(px(7.0))
                                        .rounded(px(5.0))
                                        .bg(self.theme.bg_surface)
                                        .font_family(mono_font_family())
                                        .text_size(px(11.0))
                                        .text_color(self.theme.syn_command)
                                        .child(step.command),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_end()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id(("nb-insert", idx as u64))
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(gpui::rgba(0xFFFFFF10))
                                                .text_size(px(10.5))
                                                .text_color(self.theme.text_secondary)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.text_color(self.theme.text_primary))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.insert_in_active_pane(&cmd_insert, cx);
                                                }))
                                                .child("Insert"),
                                        )
                                        .child(
                                            div()
                                                .id(("nb-run", idx as u64))
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(gpui::rgba(0x3B82F638))
                                                .text_size(px(10.5))
                                                .text_color(gpui::rgb(0xDBEAFE))
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.bg(self.theme.accent))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_in_active_pane(&cmd_run, cx);
                                                }))
                                                .child("Run >_"),
                                        ),
                                ),
                        );
                    }

                    reader.into_any_element()
                } else {
                    let proj_ctx = self.cached_project_context(active_cwd, cx);
                    let project_items = DriveStore::project_workflows(&proj_ctx);
                    let tree_rows: Vec<ExplorerTreeRow> = if !active_cwd.is_empty() && !self.drive_root_collapsed {
                        let expanded = self.drive_expanded_dirs.clone();
                        DriveStore::build_explorer_tree(active_cwd, &expanded, 4, 120, &mut |dir| {
                            self.cached_dir_entries(dir, cx)
                        })
                    } else {
                        Vec::new()
                    };
                    let recent_folders = self.drive.recent_folders.clone();
                    let personal_items = self.drive.workflows.clone();
                    let notebooks = self.drive.notebooks.clone();

                    let mut col = div()
                        .id("sidebar-drive-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .py(px(8.0))
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .px(px(12.0))
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(self.theme.text_muted)
                                        .child("EXPLORER"),
                                ),
                        );

                    // VS Code-style Explorer tree (updates automatically on `cd`)
                    if !active_cwd.is_empty() {
                        let short_cwd = shorten_home(active_cwd);
                        let root_title = if short_cwd == "~" {
                            "~".to_string()
                        } else {
                            folder_name(active_cwd).to_uppercase()
                        };
                        let root_chevron = if self.drive_root_collapsed {
                            CHEVRON_RIGHT_SVG
                        } else {
                            CHEVRON_DOWN_SVG
                        };

                        let mut explorer_sec = div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .child(
                                div()
                                    .id("explorer-root-row")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(26.0))
                                    .w_full()
                                    .px(px(8.0))
                                    .bg(gpui::rgba(0xFFFFFF06))
                                    .border_y_1()
                                    .border_color(self.theme.border_subtle)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF0D)))
                                    .tooltip(hint_tooltip("Toggle folder tree", None))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.drive_root_collapsed = !this.drive_root_collapsed;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(4.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                svg()
                                                    .data(root_chevron)
                                                    .size(px(12.0))
                                                    .text_color(self.theme.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(root_title),
                                            )
                                            .when_some(active_branch.clone(), |el, b| {
                                                el.child(
                                                    div()
                                                        .px(px(4.0))
                                                        .rounded(px(3.0))
                                                        .bg(gpui::rgba(0x3B82F620))
                                                        .font_family(mono_font_family())
                                                        .text_size(px(9.5))
                                                        .text_color(gpui::rgb(0x93C5FD))
                                                        .truncate()
                                                        .child(b),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .id("drive-toggle-hidden")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .px(px(4.0))
                                                    .h(px(20.0))
                                                    .rounded(px(4.0))
                                                    .bg(if self.config.show_hidden_files {
                                                        self.theme.accent_fill()
                                                    } else {
                                                        gpui::rgba(0x00000000)
                                                    })
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.0))
                                                    .text_color(if self.config.show_hidden_files {
                                                        self.theme.accent_text
                                                    } else {
                                                        self.theme.text_secondary
                                                    })
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(self.theme.hover_overlay()))
                                                    .tooltip(hint_tooltip(
                                                        if self.config.show_hidden_files {
                                                            "Hide Dotfiles"
                                                        } else {
                                                            "Show Dotfiles"
                                                        },
                                                        None,
                                                    ))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.config.show_hidden_files =
                                                            !this.config.show_hidden_files;
                                                        this.drive_dir_cache.clear();
                                                        this.persist_config_bg(cx);
                                                        cx.notify();
                                                    }))
                                                    .child(".*"),
                                            )
                                            .child(
                                                div()
                                                    .id("drive-new-md")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .px(px(5.0))
                                                    .h(px(20.0))
                                                    .rounded(px(4.0))
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.0))
                                                    .text_color(self.theme.accent_text)
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(self.theme.hover_overlay()))
                                                    .tooltip(hint_tooltip("New Markdown File", None))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener({
                                                        let dir = active_cwd.to_string();
                                                        move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.prompt_new_markdown_file(&dir, cx);
                                                        }
                                                    }))
                                                    .child("+.md"),
                                            )
                                            .child(
                                                div()
                                                    .id("drive-cd-up")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(20.0))
                                                    .rounded(px(4.0))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF18)))
                                                    .tooltip(hint_tooltip("Parent Folder (cd ..)", None))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.run_in_active_pane("cd ..", cx);
                                                    }))
                                                    .child(
                                                        svg()
                                                            .data(ARROW_UP_SVG)
                                                            .size(px(12.0))
                                                            .text_color(self.theme.text_secondary),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("drive-refresh")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(20.0))
                                                    .rounded(px(4.0))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(gpui::rgba(0xFFFFFF18)))
                                                    .tooltip(hint_tooltip("Refresh Explorer", None))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.drive_dir_cache.clear();
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        svg()
                                                            .data(REFRESH_SVG)
                                                            .size(px(12.0))
                                                            .text_color(self.theme.text_secondary),
                                                    ),
                                            ),
                                    ),
                            );

                        if !self.drive_root_collapsed {
                            let mut tree_col = div().flex().flex_col().w_full().py(px(2.0));
                            if tree_rows.is_empty() {
                                tree_col = tree_col.child(
                                    div()
                                        .px(px(24.0))
                                        .py(px(6.0))
                                        .text_size(px(11.0))
                                        .text_color(self.theme.text_muted)
                                        .child("Empty folder"),
                                );
                            }
                            for (idx, row) in tree_rows.into_iter().enumerate() {
                                let row_path = row.full_path.clone();
                                let row_path_click = row.full_path.clone();
                                let cd_cmd = shell_cd_command(&row.full_path);
                                let cd_cmd_btn = cd_cmd.clone();
                                let rel_path = Path::new(&row.full_path)
                                    .strip_prefix(active_cwd)
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .unwrap_or_else(|_| row.name.clone());
                                let insert_arg = escape_shell_arg(&rel_path);
                                let insert_arg_btn = insert_arg.clone();
                                let is_dir = row.is_dir;
                                let is_md = !is_dir && is_markdown_filename(&row.name);
                                let is_expanded = row.is_expanded;
                                let is_selected =
                                    self.drive_selected_path.as_deref() == Some(row_path.as_str());

                                let mut indent_guides =
                                    div().flex().flex_row().items_center().h_full();
                                for _ in 0..row.depth {
                                    indent_guides = indent_guides.child(
                                        div()
                                            .w(px(12.0))
                                            .h_full()
                                            .flex()
                                            .flex_row()
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h_full()
                                                    .ml(px(5.0))
                                                    .bg(gpui::rgba(0xFFFFFF16)),
                                            ),
                                    );
                                }

                                let chevron_slot = div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(16.0))
                                    .h_full()
                                    .when(is_dir, |el| {
                                        el.child(
                                            svg()
                                                .data(if is_expanded {
                                                    CHEVRON_DOWN_SVG
                                                } else {
                                                    CHEVRON_RIGHT_SVG
                                                })
                                                .size(px(11.0))
                                                .text_color(self.theme.text_muted),
                                        )
                                    });

                                let icon_slot = div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(16.0))
                                    .h_full()
                                    .mr(px(5.0))
                                    .child(if is_dir {
                                        svg()
                                            .data(if is_expanded {
                                                FOLDER_OPEN_SVG
                                            } else {
                                                FOLDER_SVG
                                            })
                                            .size(px(14.0))
                                            .text_color(if is_expanded {
                                                gpui::rgb(0x60A5FA)
                                            } else {
                                                gpui::rgb(0x7AA2F7)
                                            })
                                    } else {
                                        svg()
                                            .data(FILE_SVG)
                                            .size(px(13.0))
                                            .text_color(explorer_file_icon_color(&row.name, &self.theme))
                                    });

                                let group_name = SharedString::from(format!("explorer-row-{idx}"));
                                let mut row_el = div()
                                    .id(("drive-dir-entry", idx as u64))
                                    .group(group_name.clone())
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(22.0))
                                    .w_full()
                                    .pl(px(8.0))
                                    .pr(px(8.0))
                                    .bg(if is_selected {
                                        gpui::rgba(0x3B82F630)
                                    } else {
                                        gpui::rgba(0x00000000)
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| {
                                        if is_selected {
                                            s
                                        } else {
                                            s.bg(gpui::rgba(0xFFFFFF0D))
                                        }
                                    })
                                    .tooltip(hint_tooltip(
                                        if is_dir {
                                            "Click to expand · Double-click to cd"
                                        } else if is_md {
                                            "Click to open Markdown Reader & Editor"
                                        } else {
                                            "Click to insert path into prompt"
                                        },
                                        None,
                                    ))
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                        this.drive_selected_path = Some(row_path_click.clone());
                                        if is_dir {
                                            let is_double = matches!(
                                                ev,
                                                ClickEvent::Mouse(m) if m.down.click_count >= 2
                                            );
                                            if is_double {
                                                this.run_in_active_pane(&cd_cmd, cx);
                                            } else {
                                                if !this.drive_expanded_dirs.remove(&row_path_click) {
                                                    this.drive_expanded_dirs
                                                        .insert(row_path_click.clone());
                                                }
                                                cx.notify();
                                            }
                                        } else if is_md {
                                            this.open_markdown_file(
                                                PathBuf::from(&row_path_click),
                                                window,
                                                cx,
                                            );
                                        } else {
                                            this.insert_text_in_active_pane(&insert_arg, cx);
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .child(indent_guides)
                                            .child(chevron_slot)
                                            .child(icon_slot)
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(if is_dir || is_selected {
                                                        self.theme.text_primary
                                                    } else {
                                                        self.theme.text_secondary
                                                    })
                                                    .truncate()
                                                    .child(row.name),
                                            ),
                                    );

                                if is_dir {
                                    row_el = row_el.child(
                                        div()
                                            .id(("drive-row-cd", idx as u64))
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(gpui::rgba(0x3B82F62E))
                                            .font_family(mono_font_family())
                                            .text_size(px(9.5))
                                            .text_color(gpui::rgb(0x93C5FD))
                                            .opacity(0.0)
                                            .group_hover(group_name, |s| s.opacity(1.0))
                                            .hover(|s| {
                                                s.bg(self.theme.accent)
                                                    .text_color(gpui::rgb(0xFFFFFF))
                                            })
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.run_in_active_pane(&cd_cmd_btn, cx);
                                            }))
                                            .child("cd"),
                                    );
                                } else if is_md {
                                    row_el = row_el.child(
                                        div()
                                            .id(("drive-row-md-insert", idx as u64))
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(gpui::rgba(0xFFFFFF18))
                                            .font_family(mono_font_family())
                                            .text_size(px(9.5))
                                            .text_color(self.theme.text_secondary)
                                            .opacity(0.0)
                                            .group_hover(group_name, |s| s.opacity(1.0))
                                            .hover(|s| {
                                                s.bg(self.theme.accent)
                                                    .text_color(gpui::rgb(0xFFFFFF))
                                            })
                                            .tooltip(hint_tooltip("Insert Path into Prompt", None))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.insert_text_in_active_pane(&insert_arg_btn, cx);
                                                cx.notify();
                                            }))
                                            .child(">_"),
                                    );
                                }

                                tree_col = tree_col.child(row_el);
                            }
                            explorer_sec = explorer_sec.child(tree_col);
                        }

                        col = col.child(explorer_sec);
                    }

                    // Visited / Recent Folders (recorded automatically on `cd`)
                    if !recent_folders.is_empty() {
                        let rec_chevron = if self.drive_recent_collapsed {
                            CHEVRON_RIGHT_SVG
                        } else {
                            CHEVRON_DOWN_SVG
                        };
                        let mut rec_sec = div().flex().flex_col().px(px(10.0)).gap(px(2.0)).child(
                            div()
                                .id("drive-recent-toggle")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(4.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(self.theme.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.drive_recent_collapsed = !this.drive_recent_collapsed;
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .data(rec_chevron)
                                        .size(px(11.0))
                                        .text_color(self.theme.text_muted),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(self.theme.text_muted)
                                        .child("VISITED FOLDERS"),
                                ),
                        );

                        if !self.drive_recent_collapsed {
                            for (idx, path) in recent_folders.into_iter().take(8).enumerate() {
                                let is_current = path == active_cwd;
                                let name = folder_name(&path);
                                let short = shorten_home(&path);
                                let cd_cmd = shell_cd_command(&path);
                                let remove_path = path.clone();

                                rec_sec = rec_sec.child(
                                    div()
                                        .id(("drive-recent-dir", idx as u64))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .px(px(6.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(if is_current {
                                            self.theme.bg_tab_active
                                        } else {
                                            gpui::rgba(0x00000000)
                                        })
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(|s| s.bg(self.theme.bg_tab_hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !is_current {
                                                this.run_in_active_pane(&cd_cmd, cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .font_weight(if is_current {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if is_current {
                                                            self.theme.text_primary
                                                        } else {
                                                            self.theme.text_secondary
                                                        })
                                                        .truncate()
                                                        .child(name),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(mono_font_family())
                                                        .text_size(px(10.0))
                                                        .text_color(self.theme.text_muted)
                                                        .truncate()
                                                        .child(short),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("drive-recent-del", idx as u64))
                                                .px(px(4.0))
                                                .text_size(px(11.0))
                                                .text_color(self.theme.text_muted)
                                                .hover(|s| s.text_color(self.theme.danger))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.drive.remove_folder(&remove_path);
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        ),
                                );
                            }
                        }
                        col = col.child(rec_sec);
                    }

                    if !project_items.is_empty() {
                        let proj_chevron = if self.drive_scripts_collapsed {
                            CHEVRON_RIGHT_SVG
                        } else {
                            CHEVRON_DOWN_SVG
                        };
                        let mut proj_sec = div().flex().flex_col().px(px(10.0)).gap(px(3.0)).child(
                            div()
                                .id("drive-scripts-toggle")
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(4.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.bg(self.theme.hover_overlay()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.drive_scripts_collapsed = !this.drive_scripts_collapsed;
                                    cx.notify();
                                }))
                                .child(
                                    svg()
                                        .data(proj_chevron)
                                        .size(px(11.0))
                                        .text_color(self.theme.text_muted),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(self.theme.text_muted)
                                        .child("PROJECT SCRIPTS"),
                                ),
                        );

                        if !self.drive_scripts_collapsed {
                            for item in project_items.into_iter().take(8) {
                                let cmd_insert = item.command.clone();
                                let cmd_run = item.command.clone();
                                proj_sec = proj_sec.child(
                                    div()
                                        .id(("drive-proj", item.id))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .px(px(6.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .cursor(CursorStyle::PointingHand)
                                        .hover(|s| s.bg(self.theme.bg_tab_hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.insert_in_active_pane(&cmd_insert, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .font_family(mono_font_family())
                                                        .text_size(px(10.5))
                                                        .text_color(self.theme.syn_string)
                                                        .child("$_"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(self.theme.text_primary)
                                                        .truncate()
                                                        .child(item.name),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("drive-proj-run", item.id))
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(gpui::rgba(0xFFFFFF10))
                                                .text_size(px(10.0))
                                                .text_color(self.theme.text_secondary)
                                                .hover(|s| {
                                                    s.bg(self.theme.accent)
                                                        .text_color(gpui::rgb(0xFFFFFF))
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.run_in_active_pane(&cmd_run, cx);
                                                }))
                                                .child("▶"),
                                        ),
                                );
                            }
                        }
                        col = col.child(proj_sec);
                    }

                    // Personal Workflows
                    let wf_chevron = if self.drive_workflows_collapsed {
                        CHEVRON_RIGHT_SVG
                    } else {
                        CHEVRON_DOWN_SVG
                    };
                    let mut pers_sec = div().flex().flex_col().px(px(10.0)).gap(px(3.0)).child(
                        div()
                            .id("drive-workflows-toggle")
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.hover_overlay()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drive_workflows_collapsed = !this.drive_workflows_collapsed;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        svg()
                                            .data(wf_chevron)
                                            .size(px(11.0))
                                            .text_color(self.theme.text_muted),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(self.theme.text_muted)
                                            .child("WORKFLOWS"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .id("drive-save-current")
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(gpui::rgba(0x3B82F626))
                                            .text_size(px(10.0))
                                            .text_color(gpui::rgb(0x93C5FD))
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(|s| {
                                                s.bg(self.theme.accent)
                                                    .text_color(gpui::rgb(0xFFFFFF))
                                            })
                                            .tooltip(hint_tooltip(
                                                "Save current or last terminal command",
                                                None,
                                            ))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.save_active_workflow(cx);
                                            }))
                                            .child("+ Save"),
                                    )
                                    .child(
                                        div()
                                            .id("drive-wf-new")
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .text_size(px(10.0))
                                            .text_color(self.theme.accent_text)
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(|s| s.bg(self.theme.hover_overlay()))
                                            .tooltip(hint_tooltip("Create new workflow", None))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.drive_modal = Some(DriveModal::WorkflowForm {
                                                    edit_id: None,
                                                    name: String::new(),
                                                    command: String::new(),
                                                    description: String::new(),
                                                    active_field: 0,
                                                });
                                                this.pending_drive_modal_focus = true;
                                                cx.notify();
                                            }))
                                            .child("+ New"),
                                    ),
                            ),
                    );

                    if !self.drive_workflows_collapsed {
                        for item in personal_items {
                            let cmd_insert = item.command.clone();
                            let cmd_run = item.command.clone();
                            let edit_name = item.name.clone();
                            let edit_cmd = item.command.clone();
                            let edit_desc = item.description.clone();
                            let item_id = item.id;
                            let is_custom = !item.builtin;
                            pers_sec = pers_sec.child(
                                div()
                                    .id(("drive-wf", item_id))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .px(px(6.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.insert_in_active_pane(&cmd_insert, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.5))
                                                    .text_color(self.theme.syn_string)
                                                    .child("$_"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(item.name),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .id(("drive-wf-run", item_id))
                                                    .px(px(5.0))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(self.theme.subtle_fill())
                                                    .text_size(px(10.0))
                                                    .text_color(self.theme.text_secondary)
                                                    .hover(|s| {
                                                        s.bg(self.theme.accent)
                                                            .text_color(gpui::rgb(0xFFFFFF))
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.run_in_active_pane(&cmd_run, cx);
                                                    }))
                                                    .child("▶"),
                                            )
                                            .when(is_custom, |el| {
                                                el.child(
                                                    div()
                                                        .id(("drive-wf-edit", item_id))
                                                        .px(px(3.0))
                                                        .text_size(px(10.5))
                                                        .text_color(self.theme.text_muted)
                                                        .hover(|s| {
                                                            s.text_color(self.theme.accent_text)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.drive_modal = Some(
                                                                    DriveModal::WorkflowForm {
                                                                        edit_id: Some(item_id),
                                                                        name: edit_name.clone(),
                                                                        command: edit_cmd.clone(),
                                                                        description: edit_desc
                                                                            .clone(),
                                                                        active_field: 0,
                                                                    },
                                                                );
                                                                this.pending_drive_modal_focus =
                                                                    true;
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child("✎"),
                                                )
                                                .child(
                                                    div()
                                                        .id(("drive-wf-del", item_id))
                                                        .px(px(4.0))
                                                        .text_size(px(11.0))
                                                        .text_color(self.theme.text_muted)
                                                        .hover(|s| s.text_color(self.theme.danger))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.drive.delete_workflow(item_id);
                                                                this.show_toast(
                                                                    "Workflow deleted",
                                                                    false,
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child("×"),
                                                )
                                            }),
                                    ),
                            );
                        }
                    }
                    col = col.child(pers_sec);

                    // Notebooks
                    let nb_chevron = if self.drive_notebooks_collapsed {
                        CHEVRON_RIGHT_SVG
                    } else {
                        CHEVRON_DOWN_SVG
                    };
                    let mut nb_sec = div().flex().flex_col().px(px(10.0)).gap(px(3.0)).child(
                        div()
                            .id("drive-notebooks-toggle")
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.hover_overlay()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drive_notebooks_collapsed = !this.drive_notebooks_collapsed;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        svg()
                                            .data(nb_chevron)
                                            .size(px(11.0))
                                            .text_color(self.theme.text_muted),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(self.theme.text_muted)
                                            .child("NOTEBOOKS"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("drive-nb-new")
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .text_size(px(10.0))
                                    .text_color(self.theme.accent_text)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.hover_overlay()))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.drive_modal = Some(DriveModal::NewNotebook {
                                            title: String::new(),
                                        });
                                        this.pending_drive_modal_focus = true;
                                        cx.notify();
                                    }))
                                    .child("+ New"),
                            ),
                    );
                    if !self.drive_notebooks_collapsed {
                        for nb in notebooks {
                            let nb_id = nb.id;
                            nb_sec = nb_sec.child(
                                div()
                                    .id(("drive-nb", nb_id))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px(px(6.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_notebook_id = Some(nb_id);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .font_family(mono_font_family())
                                                    .text_size(px(10.5))
                                                    .text_color(gpui::rgb(0x93C5FD))
                                                    .child("≡"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(self.theme.text_primary)
                                                    .truncate()
                                                    .child(nb.title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(self.theme.text_muted)
                                            .child("›"),
                                    ),
                            );
                        }
                    }
                    col = col.child(nb_sec);
                    col.into_any_element()
                }
    }
}
