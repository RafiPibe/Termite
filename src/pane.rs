//! Single terminal pane view combining Blocks mode, raw GPU Classic/Alt-Screen mode,
//! automatic focus handoff, and the multi-line CommandInput editor.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use alacritty_terminal::grid::Scroll;
use gpui::{
    App, ClipboardItem, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable, Font,
    FontStyle, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    ScrollEvent, ScrollHandle, SharedString, StyledText, TextRun, UnderlineStyle, Window,
    anchored, deferred, div, font, prelude::*, px, svg,
};

use crate::assets::{
    CHECK_SVG, CHEVRON_DOWN_SVG, CHEVRON_RIGHT_SVG, COPY_SVG, PLAY_SVG, TERMINAL_SVG,
};
use crate::completions::ProjectContext;
use crate::input_editor::{CommandInput, CommandInputEvent};
use crate::key_encoding::encode_keystroke;
use crate::platform::shortcuts;
use crate::session::{MAX_SAVED_BLOCKS_PER_PANE, MAX_SAVED_LINES_PER_BLOCK, SavedBlock, SavedPane};
use crate::terminal_canvas::TerminalCanvas;
use crate::terminal_engine::{BlockStatus, CommandBlock, StyledLine, TerminalEngine};
use crate::theme::{
    Theme, folder_name, hint_tooltip, mono_font_family, read_git_branch, resolve_color,
    shorten_home,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneViewMode {
    Blocks,
    Classic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingFocus {
    Input,
    RawPty,
}

#[derive(Clone, Debug)]
pub enum PaneEvent {
    Focused,
    ToggleModeRequested,
    CwdChanged(String),
    StateChanged,
}

#[derive(Clone, Debug)]
struct BlockContextMenu {
    block_id: u64,
    position: Point<Pixels>,
    collapsed: bool,
    has_command: bool,
    has_output: bool,
}

struct CachedBlockText {
    font_bits: u32,
    text: SharedString,
    runs: Vec<TextRun>,
}

pub struct TerminalPane {
    pub id: u64,
    pub engine: Arc<TerminalEngine>,
    pub input: Entity<CommandInput>,
    raw_focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    pub mode: PaneViewMode,
    pub theme: Theme,
    pub font_size: f32,
    is_active: bool,
    pending_focus: Option<PendingFocus>,
    last_running: bool,
    last_alt_screen: bool,
    last_block_epoch: u64,
    cached_cwd: String,
    cached_git_branch: Option<String>,
    cached_branches: Vec<String>,
    branch_picker_open: bool,
    copied_badge: Option<(u64, &'static str)>,
    block_context_menu: Option<BlockContextMenu>,
    block_text_cache: HashMap<u64, CachedBlockText>,
    scroll_remainder_px: f32,
}

impl EventEmitter<PaneEvent> for TerminalPane {}

impl Focusable for TerminalPane {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.should_show_raw_canvas() {
            self.raw_focus_handle.clone()
        } else {
            self.input.read(cx).focus_handle(cx)
        }
    }
}

impl TerminalPane {
    pub fn new(
        id: u64,
        cwd: Option<&Path>,
        font_size: f32,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_state(id, cwd, PaneViewMode::Blocks, Vec::new(), font_size, theme, cx)
    }

    pub fn new_with_state(
        id: u64,
        cwd: Option<&Path>,
        mode: PaneViewMode,
        restored_blocks: Vec<CommandBlock>,
        font_size: f32,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let valid_cwd = cwd.filter(|p| p.is_dir());
        let engine = Arc::new(
            TerminalEngine::spawn(valid_cwd, 100, 30).expect("failed to spawn terminal PTY"),
        );
        let has_restored = !restored_blocks.is_empty();
        engine.restore_blocks(restored_blocks);
        let initial_epoch = engine.state.lock().block_epoch;
        let initial_cwd = engine.cwd();
        let initial_branch = read_git_branch(&initial_cwd);
        let initial_branches = ProjectContext::load(&initial_cwd).git_branches;

        let input = cx.new(|cx| CommandInput::new(&initial_cwd, font_size, theme, cx));
        cx.subscribe(&input, |this, _input, event: &CommandInputEvent, cx| {
            match event {
                CommandInputEvent::Submit(cmd) => {
                    this.engine.submit_command(cmd);
                    this.scroll_handle.scroll_to_bottom();
                    this.pending_focus = Some(PendingFocus::RawPty);
                    cx.notify();
                }
                CommandInputEvent::Clear => {
                    this.engine.clear_blocks();
                    cx.notify();
                }
                CommandInputEvent::Interrupt => {
                    this.engine.write_bytes(&[0x03]);
                }
            }
        })
        .detach();

        let wakeup_rx = engine.wakeup_rx.clone();
        let engine_for_task = engine.clone();
        cx.spawn(async move |this, cx| {
            while wakeup_rx.recv().await.is_ok() {
                let pending_clip = engine_for_task.state.lock().take_pending_clipboard();
                let updated = this.update(cx, |pane, cx| {
                    for clip in pending_clip {
                        cx.write_to_clipboard(ClipboardItem::new_string(clip));
                    }

                    let (running, alt, epoch, cwd) = {
                        let st = engine_for_task.state.lock();
                        (st.is_running(), st.is_alt_screen(), st.block_epoch, st.cwd.clone())
                    };

                    if cwd != pane.cached_cwd {
                        pane.cached_cwd = cwd.clone();
                        pane.cached_git_branch = read_git_branch(&cwd);
                        pane.cached_branches = ProjectContext::load(&cwd).git_branches;
                        pane.input.update(cx, |input, _| input.set_cwd(&cwd));
                        cx.emit(PaneEvent::CwdChanged(cwd));
                    }

                    let was_at_bottom = {
                        let offset = pane.scroll_handle.offset();
                        let max_off = pane.scroll_handle.max_offset();
                        f32::from(max_off.y) <= 1.0
                            || f32::from(offset.y) <= -(f32::from(max_off.y) - 24.0)
                    };

                    let alt_changed = alt != pane.last_alt_screen;
                    let running_changed = running != pane.last_running;
                    pane.last_alt_screen = alt;
                    pane.last_running = running;

                    if running_changed && !running {
                        pane.cached_git_branch = read_git_branch(&pane.cached_cwd);
                        pane.cached_branches = ProjectContext::load(&pane.cached_cwd).git_branches;
                        pane.input.update(cx, |input, _| input.set_cwd(&pane.cached_cwd));
                        cx.emit(PaneEvent::StateChanged);
                    }

                    if alt_changed {
                        if pane.is_active {
                            pane.pending_focus = Some(if alt || running || pane.mode == PaneViewMode::Classic {
                                PendingFocus::RawPty
                            } else {
                                PendingFocus::Input
                            });
                        }
                    } else if running_changed {
                        if pane.is_active && pane.mode == PaneViewMode::Blocks {
                            pane.pending_focus = Some(if running {
                                PendingFocus::RawPty
                            } else {
                                PendingFocus::Input
                            });
                        }
                        if was_at_bottom {
                            pane.scroll_handle.scroll_to_bottom();
                        }
                    }

                    if epoch != pane.last_block_epoch {
                        pane.last_block_epoch = epoch;
                        if was_at_bottom {
                            pane.scroll_handle.scroll_to_bottom();
                        }
                        cx.emit(PaneEvent::StateChanged);
                    } else if running && was_at_bottom {
                        pane.scroll_handle.scroll_to_bottom();
                    }

                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        let scroll_handle = ScrollHandle::new();
        if has_restored {
            scroll_handle.scroll_to_bottom();
        }

        Self {
            id,
            engine,
            input,
            raw_focus_handle: cx.focus_handle(),
            scroll_handle,
            mode,
            theme,
            font_size,
            is_active: false,
            pending_focus: None,
            last_running: false,
            last_alt_screen: false,
            last_block_epoch: initial_epoch,
            cached_cwd: initial_cwd,
            cached_git_branch: initial_branch,
            cached_branches: initial_branches,
            branch_picker_open: false,
            copied_badge: None,
            block_context_menu: None,
            block_text_cache: HashMap::new(),
            scroll_remainder_px: 0.0,
        }
    }

    pub fn export_saved_pane(&self) -> SavedPane {
        let blocks = self
            .engine
            .snapshot_blocks(MAX_SAVED_BLOCKS_PER_PANE)
            .iter()
            .map(|b| SavedBlock::from_command_block(b, MAX_SAVED_LINES_PER_BLOCK))
            .collect();
        SavedPane {
            id: self.id,
            cwd: self.cwd(),
            is_classic: self.mode == PaneViewMode::Classic,
            blocks,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.is_active == active {
            return;
        }
        self.is_active = active;
        if active {
            self.request_focus();
        }
        cx.notify();
    }

    pub fn request_focus(&mut self) {
        self.pending_focus = Some(if self.should_show_raw_canvas() || self.engine.is_running_command() {
            PendingFocus::RawPty
        } else {
            PendingFocus::Input
        });
    }

    pub fn set_font_size(&mut self, font_size: f32, cx: &mut Context<Self>) {
        self.font_size = font_size;
        self.block_text_cache.clear();
        self.input.update(cx, |input, cx| {
            input.set_font_size(font_size);
            cx.notify();
        });
        cx.notify();
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        self.mode = match self.mode {
            PaneViewMode::Blocks => PaneViewMode::Classic,
            PaneViewMode::Classic => PaneViewMode::Blocks,
        };
        if self.is_active {
            self.request_focus();
        }
        cx.emit(PaneEvent::StateChanged);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.engine.clear_blocks();
        self.block_text_cache.clear();
        cx.notify();
    }

    pub fn cwd(&self) -> String {
        self.engine.cwd()
    }

    pub fn git_branch(&self) -> Option<String> {
        self.cached_git_branch.clone()
    }

    pub fn git_branches(&self) -> &[String] {
        &self.cached_branches
    }

    pub fn last_command(&self) -> Option<String> {
        self.engine
            .state
            .lock()
            .blocks
            .iter()
            .rev()
            .find(|b| !b.command.trim().is_empty())
            .map(|b| b.command.clone())
    }

    pub fn current_draft(&self, cx: &App) -> String {
        self.input.read(cx).current_content()
    }

    pub fn insert_command(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.branch_picker_open = false;
        if self.mode == PaneViewMode::Classic {
            self.mode = PaneViewMode::Blocks;
        }
        self.input.update(cx, |input, cx| {
            input.set_content(cmd, None, cx);
        });
        self.pending_focus = Some(PendingFocus::Input);
        cx.notify();
    }

    pub fn run_command(&mut self, cmd: &str, cx: &mut Context<Self>) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return;
        }
        self.branch_picker_open = false;
        self.engine.submit_command(trimmed);
        self.scroll_handle.scroll_to_bottom();
        self.pending_focus = Some(PendingFocus::RawPty);
        cx.notify();
    }

    pub fn tab_title(&self) -> String {
        let st = self.engine.state.lock();
        if !st.cwd.is_empty() {
            folder_name(&st.cwd)
        } else if !st.title.is_empty() {
            st.title.clone()
        } else {
            st.shell_name.clone()
        }
    }

    fn should_show_raw_canvas(&self) -> bool {
        self.mode == PaneViewMode::Classic || self.engine.is_alt_screen()
    }

    fn on_raw_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        // Support paste directly in raw PTY mode without intercepting plain Ctrl+V / Ctrl+C.
        let is_paste = {
            #[cfg(target_os = "macos")]
            {
                ks.modifiers.platform && ks.key.eq_ignore_ascii_case("v")
            }
            #[cfg(not(target_os = "macos"))]
            {
                (ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("v"))
                    || (ks.modifiers.shift && ks.key.eq_ignore_ascii_case("insert"))
            }
        };
        if is_paste {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.engine.paste_text(&text);
                cx.stop_propagation();
            }
            return;
        }

        let app_cursor = self.engine.state.lock().app_cursor_mode();
        if let Some(bytes) = encode_keystroke(ks, app_cursor) {
            self.engine.write_bytes(&bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn on_raw_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = px((self.font_size * 1.4).ceil());
        let delta_y = f32::from(event.delta.pixel_delta(line_height).y);
        self.scroll_remainder_px += delta_y;
        let step = f32::from(line_height);
        let lines = (self.scroll_remainder_px / step) as i32;
        if lines != 0 {
            self.scroll_remainder_px -= lines as f32 * step;
            self.engine
                .state
                .lock()
                .main_term
                .scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    fn copy_block_command(&mut self, block_id: u64, cx: &mut Context<Self>) {
        if let Some(cmd) = self.engine.block_command(block_id) {
            cx.write_to_clipboard(ClipboardItem::new_string(cmd));
            self.show_copied_feedback(block_id, "cmd", cx);
        }
    }

    fn copy_block_output(&mut self, block_id: u64, cx: &mut Context<Self>) {
        if let Some(out) = self.engine.block_plain_text(block_id) {
            cx.write_to_clipboard(ClipboardItem::new_string(out));
            self.show_copied_feedback(block_id, "out", cx);
        }
    }

    fn show_copied_feedback(&mut self, block_id: u64, kind: &'static str, cx: &mut Context<Self>) {
        self.copied_badge = Some((block_id, kind));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1200))
                .await;
            let _ = this.update(cx, |pane, cx| {
                if pane.copied_badge == Some((block_id, kind)) {
                    pane.copied_badge = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn render_raw_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let alt_screen = self.engine.is_alt_screen();
        let focused = self.raw_focus_handle.is_focused(window);
        let short_cwd = shorten_home(&self.cached_cwd);
        let branch = self.cached_git_branch.clone();

        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(self.theme.bg_pane)
            .track_focus(&self.raw_focus_handle)
            .on_key_down(cx.listener(Self::on_raw_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.raw_focus_handle.focus(window, cx);
                    cx.emit(PaneEvent::Focused);
                }),
            )
            .on_scroll(cx.listener(Self::on_raw_scroll_wheel))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(TerminalCanvas {
                        engine: self.engine.clone(),
                        font_size: self.font_size,
                        theme: self.theme,
                        focused,
                    }),
            );

        // Show subtle context bar only in manual Classic mode (never steal rows from vim/htop).
        if !alt_screen {
            root = root.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(5.0))
                    .bg(self.theme.bg_window)
                    .border_t_1()
                    .border_color(self.theme.border_subtle)
                    .text_size(px(11.0))
                    .text_color(self.theme.text_secondary)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(short_cwd)
                            .when_some(branch, |el, b| {
                                el.child(
                                    div()
                                        .text_color(self.theme.accent)
                                        .child(format!("⎇ {b}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(("mode-toggle-classic", self.id))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(self.theme.bg_block)
                            .border_1()
                            .border_color(self.theme.border_subtle)
                            .text_color(self.theme.text_secondary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.border_color(self.theme.border_focus).text_color(self.theme.text_primary))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(PaneEvent::ToggleModeRequested);
                            }))
                            .child(shortcuts::CLASSIC_BADGE),
                    ),
            );
        }

        root
    }

    fn render_blocks_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let base_font = font(mono_font_family());
        let (running, exited, shell_name, blocks_snapshot, running_live) = {
            let mut st = self.engine.state.lock();
            let running = st.is_running();
            let exited = st.exited;
            let shell_name = st.shell_name.clone();
            let blocks: Vec<BlockView> = st.blocks.iter().map(BlockView::from_block).collect();
            let live = if running {
                Some(st.running_block_snapshot())
            } else {
                None
            };
            (running, exited, shell_name, blocks, live)
        };

        let short_cwd = shorten_home(&self.cached_cwd);
        let branch = self.cached_git_branch.clone();
        let has_blocks = !blocks_snapshot.is_empty();
        let raw_focused = self.raw_focus_handle.is_focused(window);

        let mut list = div()
            .id(("blocks-scroll", self.id))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle);

        if !has_blocks {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(16.0))
                    .py(px(14.0))
                    .border_b_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .font_family(mono_font_family())
                            .text_size(px(12.0))
                            .text_color(self.theme.text_secondary)
                            .child(format!("Termite · {shell_name} · {short_cwd}")),
                    )
                    .child(
                        div()
                            .font_family(mono_font_family())
                            .text_size(px(11.5))
                            .text_color(self.theme.text_muted)
                            .child(shortcuts::EMPTY_HINTS),
                    ),
            );
        } else {
            let last_idx = blocks_snapshot.len() - 1;
            for (idx, block) in blocks_snapshot.into_iter().enumerate() {
                let is_latest = idx == last_idx;
                let (lines, truncated) = if is_latest && matches!(block.status, BlockStatus::Running) {
                    running_live.clone().unwrap_or_default()
                } else {
                    (block.lines, block.truncated_lines)
                };
                list = list.child(self.render_block_card(
                    block.id,
                    block.command,
                    block.cwd,
                    block.status,
                    block.collapsed,
                    block.used_alt_screen,
                    is_latest,
                    lines,
                    truncated,
                    &base_font,
                    cx,
                ));
            }
        }

        if exited {
            list = list.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(self.theme.bg_block)
                    .border_1()
                    .border_color(self.theme.danger)
                    .text_size(px(12.0))
                    .text_color(self.theme.danger)
                    .child(shortcuts::EXITED_HINT),
            );
        }

        let suggestion_popup = if running || self.branch_picker_open {
            None
        } else {
            self.input
                .update(cx, |input, cx| input.render_suggestion_popup(window, cx))
        };

        let branch_popup = if !running && self.branch_picker_open && !self.cached_branches.is_empty()
        {
            Some(self.render_branch_picker(cx).into_any_element())
        } else {
            None
        };
        let floating_popup = branch_popup.or(suggestion_popup);

        let footer = if running {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(self.theme.bg_input)
                .border_1()
                .border_color(if raw_focused {
                    self.theme.border_focus
                } else {
                    self.theme.border_subtle
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .bg(self.theme.accent),
                        )
                        .child(
                            div()
                                .font_family(mono_font_family())
                                .text_size(px(12.0))
                                .text_color(self.theme.text_secondary)
                                .child("Running · Ctrl+C to interrupt · type for interactive input"),
                        ),
                )
                .child(
                    div()
                        .id(("mode-toggle-run", self.id))
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(self.theme.bg_block)
                        .border_1()
                        .border_color(self.theme.border_subtle)
                        .text_size(px(11.0))
                        .text_color(self.theme.text_secondary)
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(PaneEvent::ToggleModeRequested);
                        }))
                        .child("View Raw"),
                )
                .into_any_element()
        } else {
            self.input.clone().into_any_element()
        };

        let context_menu = self
            .block_context_menu
            .clone()
            .map(|menu| self.render_block_context_menu(menu, cx));

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(self.theme.bg_pane)
            .track_focus(&self.raw_focus_handle)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.block_context_menu.is_some()
                    && event.keystroke.key.eq_ignore_ascii_case("escape")
                {
                    this.block_context_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // Only forward keystrokes straight to PTY when a command is running.
                if this.engine.is_running_command() {
                    this.on_raw_key_down(event, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.emit(PaneEvent::Focused);
                    if this.block_context_menu.take().is_some() {
                        cx.notify();
                    }
                    if this.engine.is_running_command() {
                        this.raw_focus_handle.focus(window, cx);
                    }
                }),
            )
            .child(list)
            .children(context_menu)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(self.theme.border_subtle)
                    .bg(self.theme.bg_input)
                    .when_some(floating_popup, |el, popup| {
                        el.child(deferred(
                            div()
                                .absolute()
                                .left(px(12.0))
                                .right(px(12.0))
                                .bottom_full()
                                .mb(px(6.0))
                                .child(popup),
                        ))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .text_size(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font_family(mono_font_family())
                                            .text_color(self.theme.ansi[5])
                                            .child(short_cwd),
                                    )
                                    .when_some(branch, |el, b| {
                                        el.child(
                                            div()
                                                .id(("branch-picker-btn", self.id))
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .font_family(mono_font_family())
                                                .text_color(self.theme.syn_command)
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.bg(self.theme.bg_tab_hover))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.branch_picker_open = !this.branch_picker_open;
                                                        cx.notify();
                                                    }),
                                                )
                                                .tooltip(hint_tooltip("Switch Git Branch", None))
                                                .child(format!("⎇ {b} ▾")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id(("mode-toggle-blocks", self.id))
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(4.0))
                                    .text_size(px(11.0))
                                    .text_color(self.theme.text_secondary)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| {
                                        s.bg(self.theme.bg_tab_hover)
                                            .text_color(self.theme.text_primary)
                                    })
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(PaneEvent::ToggleModeRequested);
                                    }))
                                    .tooltip(hint_tooltip(
                                        "Toggle Blocks / Classic View",
                                        Some(shortcuts::TOGGLE_MODE),
                                    ))
                                    .child(shortcuts::BLOCKS_BADGE),
                            ),
                    )
                    .child(footer),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_block_card(
        &mut self,
        block_id: u64,
        command: String,
        cwd: String,
        status: BlockStatus,
        collapsed: bool,
        used_alt_screen: bool,
        is_latest: bool,
        lines: Arc<[StyledLine]>,
        truncated_lines: usize,
        base_font: &Font,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_running_block = matches!(status, BlockStatus::Running);
        let (status_text, status_color, duration_text) = match status {
            BlockStatus::Running => ("running".to_string(), self.theme.accent, None),
            BlockStatus::Completed {
                exit_code,
                duration_ms,
            } => {
                let dur = format!("({})", format_duration(duration_ms));
                match exit_code {
                    Some(0) => (String::new(), self.theme.success, Some(dur)),
                    Some(code) => (format!("✗ {code}"), self.theme.danger, Some(dur)),
                    None => (String::new(), self.theme.text_muted, Some(dur)),
                }
            }
        };

        let cmd_copied = self.copied_badge == Some((block_id, "cmd"));
        let out_copied = self.copied_badge == Some((block_id, "out"));
        let has_command = !command.trim().is_empty();
        let has_output = truncated_lines > 0
            || lines.iter().any(|line| {
                line.spans
                    .iter()
                    .any(|span| !span.text.trim().is_empty())
            });
        let short_cwd = shorten_home(&cwd);
        let cmd_display = if command.is_empty() {
            "(command)".to_string()
        } else {
            command
        };

        let mut block = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .px(px(16.0))
            .py(px(10.0))
            .gap(px(4.0))
            .border_b_1()
            .border_color(self.theme.border_subtle)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(PaneEvent::Focused);
                    this.block_context_menu = Some(BlockContextMenu {
                        block_id,
                        position: ev.position,
                        collapsed,
                        has_command,
                        has_output,
                    });
                    cx.notify();
                }),
            );

        if is_latest {
            block = block.bg(self.theme.bg_block_header).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.5))
                    .bg(self.theme.accent),
            );
        }

        block = block
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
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
                                    .font_family(mono_font_family())
                                    .text_size(px(11.5))
                                    .text_color(self.theme.text_secondary)
                                    .truncate()
                                    .child(short_cwd),
                            )
                            .when_some(duration_text, |el, dur| {
                                el.child(
                                    div()
                                        .font_family(mono_font_family())
                                        .text_size(px(11.5))
                                        .text_color(self.theme.text_secondary)
                                        .child(dur),
                                )
                            })
                            .when(!status_text.is_empty(), |el| {
                                el.child(
                                    div()
                                        .font_family(mono_font_family())
                                        .text_size(px(11.5))
                                        .text_color(status_color)
                                        .child(status_text),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(11.0))
                            .child(
                                div()
                                    .id(("copy-cmd", block_id))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22.0))
                                    .rounded(px(4.0))
                                    .bg(gpui::rgba(0xFFFFFF0D))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_active))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_block_command(block_id, cx);
                                    }))
                                    .tooltip(hint_tooltip("Copy Command", None))
                                    .child(
                                        svg()
                                            .data(if cmd_copied { CHECK_SVG } else { TERMINAL_SVG })
                                            .size(px(12.5))
                                            .text_color(if cmd_copied {
                                                self.theme.success
                                            } else {
                                                self.theme.text_secondary
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("copy-out", block_id))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22.0))
                                    .rounded(px(4.0))
                                    .bg(gpui::rgba(0xFFFFFF0D))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_active))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.copy_block_output(block_id, cx);
                                    }))
                                    .tooltip(hint_tooltip("Copy Output", None))
                                    .child(
                                        svg()
                                            .data(if out_copied { CHECK_SVG } else { COPY_SVG })
                                            .size(px(12.5))
                                            .text_color(if out_copied {
                                                self.theme.success
                                            } else {
                                                self.theme.text_secondary
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("collapse-block", block_id))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(22.0))
                                    .rounded(px(4.0))
                                    .bg(gpui::rgba(0xFFFFFF0D))
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(|s| s.bg(self.theme.bg_tab_active))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.engine.toggle_block_collapsed(block_id);
                                        cx.notify();
                                    }))
                                    .tooltip(hint_tooltip("Collapse / Expand Output", None))
                                    .child(
                                        svg()
                                            .data(if collapsed {
                                                CHEVRON_RIGHT_SVG
                                            } else {
                                                CHEVRON_DOWN_SVG
                                            })
                                            .size(px(12.0))
                                            .text_color(self.theme.text_secondary),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .font_family(mono_font_family())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(self.font_size))
                    .text_color(self.theme.text_primary)
                    .child(cmd_display),
            );

        if !collapsed {
            if lines.is_empty() && used_alt_screen {
                block = block.child(
                    div()
                        .pt(px(4.0))
                        .font_family(mono_font_family())
                        .text_size(px(12.0))
                        .text_color(self.theme.text_muted)
                        .child("Interactive session completed"),
                );
            } else if !lines.is_empty() || truncated_lines > 0 {
                let mut body = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .pt(px(6.0))
                    .font_family(mono_font_family())
                    .text_size(px(self.font_size))
                    .line_height(px((self.font_size * 1.45).ceil()));

                if truncated_lines > 0 {
                    body = body.child(
                        div()
                            .pb(px(4.0))
                            .text_size(px(11.0))
                            .text_color(self.theme.text_muted)
                            .child(format!("... {truncated_lines} earlier lines truncated ...")),
                    );
                }

                let font_bits = self.font_size.to_bits();
                let (text, runs) = if !is_running_block
                    && let Some(cached) = self
                        .block_text_cache
                        .get(&block_id)
                        .filter(|c| c.font_bits == font_bits)
                {
                    (cached.text.clone(), cached.runs.clone())
                } else {
                    let (built_text, built_runs) =
                        styled_block_to_gpui(&lines, base_font, &self.theme);
                    let shared = SharedString::from(built_text);
                    if !is_running_block {
                        if self.block_text_cache.len() > 250 {
                            self.block_text_cache.clear();
                        }
                        self.block_text_cache.insert(
                            block_id,
                            CachedBlockText {
                                font_bits,
                                text: shared.clone(),
                                runs: built_runs.clone(),
                            },
                        );
                    }
                    (shared, built_runs)
                };

                if text.is_empty() {
                    body = body.child(div().h(px((self.font_size * 1.45).ceil())));
                } else {
                    body = body.child(StyledText::new(text).with_runs(runs));
                }

                block = block.child(body);
            }
        }

        block
    }

    fn render_block_context_menu(
        &self,
        menu: BlockContextMenu,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let block_id = menu.block_id;
        let collapsed = menu.collapsed;
        let has_cmd = menu.has_command;
        let has_out = menu.has_output;
        let is_running = self.engine.is_running_command();

        let item_row = |id: (&'static str, u64),
                        icon: &'static [u8],
                        label: &'static str,
                        enabled: bool| {
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(26.0))
                .w_full()
                .px(px(8.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .text_color(if enabled {
                    self.theme.text_primary
                } else {
                    self.theme.text_muted
                })
                .when(enabled, |el| {
                    el.cursor(CursorStyle::PointingHand)
                        .hover(|s| s.bg(self.theme.accent).text_color(gpui::rgb(0xFFFFFF)))
                })
                .child(
                    svg()
                        .data(icon)
                        .size(px(13.0))
                        .text_color(if enabled {
                            self.theme.text_secondary
                        } else {
                            self.theme.text_muted
                        }),
                )
                .child(label)
        };

        let card = div()
            .id(("block-ctx-menu", block_id))
            .flex()
            .flex_col()
            .w(px(190.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .bg(gpui::rgb(0x181C24))
            .border_1()
            .border_color(gpui::rgb(0x303746))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.block_context_menu = None;
                cx.notify();
            }))
            .child(
                item_row(("ctx-copy-cmd", block_id), TERMINAL_SVG, "Copy Command", has_cmd).when(
                    has_cmd,
                    |el| {
                        el.on_click(cx.listener(move |this, _, _, cx| {
                            this.block_context_menu = None;
                            this.copy_block_command(block_id, cx);
                        }))
                    },
                ),
            )
            .child(
                item_row(
                    ("ctx-copy-out", block_id),
                    COPY_SVG,
                    if has_out {
                        "Copy Output"
                    } else {
                        "Copy Output (empty)"
                    },
                    has_out,
                )
                .when(has_out, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.block_context_menu = None;
                        this.copy_block_output(block_id, cx);
                    }))
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(1.0))
                    .my(px(3.0))
                    .bg(self.theme.border_subtle),
            )
            .child(
                item_row(
                    ("ctx-insert-cmd", block_id),
                    TERMINAL_SVG,
                    "Insert into Prompt",
                    has_cmd,
                )
                .when(has_cmd, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.block_context_menu = None;
                        if let Some(cmd) = this.engine.block_command(block_id) {
                            this.insert_command(&cmd, cx);
                        }
                    }))
                }),
            )
            .child(
                item_row(
                    ("ctx-rerun-cmd", block_id),
                    PLAY_SVG,
                    "Re-run Command",
                    has_cmd && !is_running,
                )
                .when(has_cmd && !is_running, |el| {
                    el.on_click(cx.listener(move |this, _, _, cx| {
                        this.block_context_menu = None;
                        if let Some(cmd) = this.engine.block_command(block_id) {
                            this.run_command(&cmd, cx);
                        }
                    }))
                }),
            )
            .child(
                item_row(
                    ("ctx-toggle-collapse", block_id),
                    if collapsed {
                        CHEVRON_DOWN_SVG
                    } else {
                        CHEVRON_RIGHT_SVG
                    },
                    if collapsed {
                        "Expand Output"
                    } else {
                        "Collapse Output"
                    },
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.block_context_menu = None;
                    this.engine.toggle_block_collapsed(block_id);
                    cx.notify();
                })),
            );

        deferred(anchored().position(menu.position).child(card)).into_any_element()
    }

    fn render_branch_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.cached_git_branch.as_deref();
        let branches = self.cached_branches.clone();

        let mut card = div()
            .flex()
            .flex_col()
            .w(px(340.0))
            .max_w_full()
            .rounded(px(8.0))
            .bg(self.theme.bg_block)
            .border_1()
            .border_color(gpui::rgb(0x303746))
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(gpui::rgb(0x151820))
                    .border_b_1()
                    .border_color(gpui::rgb(0x2B313E))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_secondary)
                            .child("Switch Git Branch"),
                    )
                    .child(
                        div()
                            .id(("branch-picker-close", self.id))
                            .px(px(4.0))
                            .text_size(px(11.0))
                            .text_color(self.theme.text_muted)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.text_color(self.theme.text_primary))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.branch_picker_open = false;
                                    cx.notify();
                                }),
                            )
                            .child("×"),
                    ),
            );

        for (idx, branch) in branches.into_iter().take(10).enumerate() {
            let is_current = current == Some(branch.as_str());
            let branch_for_cmd = branch.clone();
            card = card.child(
                div()
                    .id(("branch-opt", self.id * 100 + idx as u64))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(if is_current {
                        self.theme.accent
                    } else {
                        self.theme.bg_block
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| {
                        if is_current {
                            s
                        } else {
                            s.bg(gpui::rgb(0x242A36))
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.branch_picker_open = false;
                            if !is_current {
                                this.run_command(&format!("git switch {branch_for_cmd}"), cx);
                            } else {
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .font_family(mono_font_family())
                                    .text_size(px(12.0))
                                    .text_color(if is_current {
                                        gpui::rgb(0xFFFFFF)
                                    } else {
                                        self.theme.text_primary
                                    })
                                    .truncate()
                                    .child(format!("⎇ {branch}")),
                            ),
                    )
                    .when(is_current, |el| {
                        el.child(
                            div()
                                .text_size(px(10.5))
                                .text_color(gpui::rgb(0xE0EEFF))
                                .child("current"),
                        )
                    }),
            );
        }

        card
    }
}

struct BlockView {
    id: u64,
    command: String,
    cwd: String,
    status: BlockStatus,
    collapsed: bool,
    lines: Arc<[StyledLine]>,
    truncated_lines: usize,
    used_alt_screen: bool,
}

impl BlockView {
    fn from_block(block: &CommandBlock) -> Self {
        Self {
            id: block.id,
            command: block.command.clone(),
            cwd: block.cwd.clone(),
            status: block.status.clone(),
            collapsed: block.collapsed,
            lines: Arc::clone(&block.lines),
            truncated_lines: block.truncated_lines,
            used_alt_screen: block.used_alt_screen,
        }
    }
}

fn styled_block_to_gpui(
    lines: &[StyledLine],
    base_font: &Font,
    theme: &Theme,
) -> (String, Vec<TextRun>) {
    let total_bytes: usize = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.text.len()).sum::<usize>() + 1)
        .sum();
    let total_runs: usize = lines.iter().map(|l| l.spans.len() + 1).sum();
    let mut text = String::with_capacity(total_bytes);
    let mut runs = Vec::with_capacity(total_runs);
    let newline_color: Hsla = theme.text_primary.into();

    for (idx, line) in lines.iter().enumerate() {
        for span in &line.spans {
            if span.text.is_empty() {
                continue;
            }
            let mut f = base_font.clone();
            if span.bold {
                f.weight = FontWeight::BOLD;
            }
            if span.italic {
                f.style = FontStyle::Italic;
            }
            let fg: Hsla = resolve_color(span.fg, true, theme);
            let bg: Option<Hsla> = span.bg.map(|c| resolve_color(c, false, theme));
            text.push_str(&span.text);
            runs.push(TextRun {
                len: span.text.len(),
                font: f,
                color: fg,
                background_color: bg,
                underline: span.underline.then_some(UnderlineStyle {
                    color: Some(fg),
                    thickness: px(1.0),
                    wavy: false,
                }),
                strikethrough: None,
            });
        }
        if idx + 1 < lines.len() {
            text.push('\n');
            runs.push(TextRun {
                len: 1,
                font: base_font.clone(),
                color: newline_color,
                ..Default::default()
            });
        }
    }

    (text, runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_engine::StyledSpan;
    use alacritty_terminal::vte::ansi::{Color, NamedColor};

    #[test]
    fn styled_block_to_gpui_preserves_exact_run_byte_lengths() {
        let theme = Theme::default();
        let base_font = font(mono_font_family());
        let lines = vec![
            StyledLine {
                spans: vec![StyledSpan {
                    text: "hello".to_string(),
                    fg: Color::Named(NamedColor::Foreground),
                    bg: None,
                    bold: true,
                    italic: false,
                    underline: false,
                }],
            },
            StyledLine { spans: Vec::new() },
            StyledLine {
                spans: vec![StyledSpan {
                    text: "world".to_string(),
                    fg: Color::Named(NamedColor::Green),
                    bg: None,
                    bold: false,
                    italic: false,
                    underline: false,
                }],
            },
        ];
        let (text, runs) = styled_block_to_gpui(&lines, &base_font, &theme);
        assert_eq!(text, "hello\n\nworld");
        let run_bytes: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(run_bytes, text.len());
    }
}

fn format_duration(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1_000.0)
    } else {
        let mins = ms / 60_000;
        let secs = (ms % 60_000) / 1_000;
        format!("{mins}m {secs}s")
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(target) = self.pending_focus.take() {
            match target {
                PendingFocus::Input => {
                    let handle = self.input.read(cx).focus_handle(cx);
                    handle.focus(window, cx);
                }
                PendingFocus::RawPty => {
                    self.raw_focus_handle.focus(window, cx);
                }
            }
        }

        if self.should_show_raw_canvas() {
            self.render_raw_view(window, cx).into_any_element()
        } else {
            self.render_blocks_view(window, cx).into_any_element()
        }
    }
}
