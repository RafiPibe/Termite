//! Interactive Markdown reader, live split preview, and full multi-line editor (`MarkdownPane`).

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, InteractiveText, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PaintQuad, Pixels, Point, Render,
    ScrollHandle, ShapedLine, SharedString, Style, StyledText, TextRun, UTF16Selection, Window,
    div, fill, font, img, point, prelude::*, px, relative, size, svg,
};

use crate::assets::{CHECK_SVG, COPY_SVG, FILE_SVG, PLAY_SVG};
use crate::text_buffer::{
    advance_chars, compute_marked_selection_utf8, cursor_offset as buf_cursor_offset,
    line_end_offset, line_start_offset, next_grapheme, next_word_boundary, normalize_line_endings,
    previous_grapheme, previous_word_boundary, select_to_offset, utf8_offset_to_utf16,
    utf8_range_from_utf16, utf8_range_to_utf16,
};
use crate::markdown::{MdBlock, MdCalloutKind, MdInline, heading_slug, inlines_to_styled_text, parse_markdown};
use crate::pane::{find_case_insensitive_ranges, overlay_run_backgrounds};
use crate::platform::shortcuts;
use crate::theme::{Theme, hint_tooltip, mono_font_family, shorten_home, ui_font_family};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdViewMode {
    Preview,
    Split,
    Edit,
}

#[derive(Clone, Debug)]
pub enum MarkdownPaneEvent {
    CloseRequested,
    RunCommand(String),
    InsertCommand(String),
    InsertPath(String),
    OpenFile(PathBuf),
    ToggleSideBySide,
    Saved,
}

struct ShapedEditorLine {
    byte_start: usize,
    text: SharedString,
    shaped: ShapedLine,
}

pub struct MarkdownPane {
    path: PathBuf,
    content: String,
    saved_content: String,
    mode: MdViewMode,
    focus_handle: FocusHandle,
    editor_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    is_selecting: bool,
    last_bounds: Option<Bounds<Pixels>>,
    last_lines: Vec<ShapedEditorLine>,
    last_line_height: Pixels,
    theme: Theme,
    font_size: f32,
    copied_code_idx: Option<usize>,
    saved_flash: bool,
    save_error: Option<String>,
    read_error: Option<String>,
    find_open: bool,
    find_query: String,
    find_focus: FocusHandle,
    find_match_idx: usize,
    side_by_side: bool,
    content_epoch: u64,
    cached_blocks: (u64, Vec<MdBlock>),
    line_shape_cache: HashMap<(u64, u32), ShapedLine>,
}

impl EventEmitter<MarkdownPaneEvent> for MarkdownPane {}

impl Focusable for MarkdownPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MarkdownPane {
    pub fn open(path: PathBuf, theme: Theme, font_size: f32, cx: &mut Context<Self>) -> Self {
        let (content, read_error) = match std::fs::read_to_string(&path) {
            Ok(text) => (text, None),
            Err(err) => (String::new(), Some(err.to_string())),
        };
        let initial_mode = if read_error.is_none() && content.trim().is_empty() {
            MdViewMode::Edit
        } else {
            MdViewMode::Preview
        };
        let initial_blocks = if read_error.is_none() {
            parse_markdown(&content)
        } else {
            Vec::new()
        };
        Self {
            path,
            saved_content: content.clone(),
            content,
            mode: initial_mode,
            focus_handle: cx.focus_handle(),
            editor_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            is_selecting: false,
            last_bounds: None,
            last_lines: Vec::new(),
            last_line_height: px((font_size * 1.45).ceil()),
            theme,
            font_size,
            copied_code_idx: None,
            saved_flash: false,
            save_error: None,
            read_error,
            find_open: false,
            find_query: String::new(),
            find_focus: cx.focus_handle(),
            find_match_idx: 0,
            side_by_side: true,
            content_epoch: 1,
            cached_blocks: (1, initial_blocks),
            line_shape_cache: HashMap::new(),
        }
    }

    pub fn set_side_by_side(&mut self, side: bool, cx: &mut Context<Self>) {
        if self.side_by_side != side {
            self.side_by_side = side;
            cx.notify();
        }
    }

    pub fn set_font_size(&mut self, font_size: f32, cx: &mut Context<Self>) {
        if (self.font_size - font_size).abs() > 0.01 {
            self.line_shape_cache.clear();
        }
        self.font_size = font_size;
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.line_shape_cache.clear();
        cx.notify();
    }

    pub fn invalidate_font_cache(&mut self, cx: &mut Context<Self>) {
        self.line_shape_cache.clear();
        cx.notify();
    }

    fn handle_link_click(&mut self, url: &str, cx: &mut Context<Self>) {
        if url.starts_with("https://") || url.starts_with("http://") {
            cx.open_url(url);
            return;
        }
        if let Some(slug) = url.strip_prefix('#') {
            let target = slug.to_ascii_lowercase();
            let blocks = if self.cached_blocks.0 == self.content_epoch {
                &self.cached_blocks.1
            } else {
                self.cached_blocks = (self.content_epoch, parse_markdown(&self.content));
                &self.cached_blocks.1
            };
            let mut y = 0.0f32;
            for block in blocks {
                if let MdBlock::Heading { level, inlines, .. } = block {
                    if heading_slug(inlines) == target {
                        self.preview_scroll.set_offset(point(px(0.0), px(-y)));
                        cx.notify();
                        return;
                    }
                    y += match level {
                        1 => 46.0,
                        2 => 40.0,
                        _ => 32.0,
                    };
                } else {
                    y += 42.0;
                }
            }
            return;
        }
        let rel = url.split('#').next().unwrap_or(url);
        let p = PathBuf::from(rel);
        let candidate = if p.is_absolute() {
            p
        } else {
            self.path
                .parent()
                .map(|parent| parent.join(&p))
                .unwrap_or(p)
        };
        if candidate.is_file()
            && candidate
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
        {
            cx.emit(MarkdownPaneEvent::OpenFile(candidate));
        }
    }

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = true;
        self.find_focus.focus(window, cx);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn jump_to_find_match(&mut self) {
        let matches = find_case_insensitive_ranges(&self.content, &self.find_query);
        if matches.is_empty() {
            self.find_match_idx = 0;
            return;
        }
        let idx = self.find_match_idx % matches.len();
        self.find_match_idx = idx;
        if self.mode != MdViewMode::Preview {
            let r = matches[idx].clone();
            self.selected_range = r;
            self.selection_reversed = false;
        }
    }

    fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = find_case_insensitive_ranges(&self.content, &self.find_query).len();
        if count == 0 {
            self.find_match_idx = 0;
            return;
        }
        self.find_match_idx = if forward {
            (self.find_match_idx + 1) % count
        } else {
            (self.find_match_idx + count - 1) % count
        };
        self.jump_to_find_match();
        cx.notify();
    }

    fn on_find_key_down(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();
        let primary = if cfg!(target_os = "macos") {
            ks.modifiers.platform
        } else {
            ks.modifiers.control
        };

        if key.eq_ignore_ascii_case("escape") {
            self.close_find(window, cx);
            cx.stop_propagation();
            return;
        }
        if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
            self.step_find(!ks.modifiers.shift, cx);
            cx.stop_propagation();
            return;
        }
        if key.eq_ignore_ascii_case("backspace") {
            self.find_query.pop();
            self.find_match_idx = 0;
            self.jump_to_find_match();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if primary && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                self.find_query.push_str(&text.replace(['\r', '\n'], " "));
                self.find_match_idx = 0;
                self.jump_to_find_match();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if !ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.alt
            && let Some(ch) = ks.key_char.as_deref()
            && !ch.is_empty()
        {
            self.find_query.push_str(ch);
            self.find_match_idx = 0;
            self.jump_to_find_match();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn render_find_bar(&self, match_count: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let status_label = if self.find_query.is_empty() {
            String::new()
        } else if match_count == 0 {
            "No matches".to_string()
        } else {
            format!(
                "{} / {}",
                (self.find_match_idx % match_count) + 1,
                match_count
            )
        };
        div()
            .id("md-find-bar")
            .track_focus(&self.find_focus)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .px(px(12.0))
            .py(px(6.0))
            .bg(self.theme.bg_elevated)
            .border_b_1()
            .border_color(self.theme.border_focus)
            .on_key_down(cx.listener(Self::on_find_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.find_focus.focus(window, cx);
            }))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.theme.accent_text)
                    .child("Find:"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(self.theme.bg_input)
                    .border_1()
                    .border_color(self.theme.border_subtle)
                    .font_family(mono_font_family())
                    .text_size(px(12.0))
                    .text_color(self.theme.text_primary)
                    .child(if self.find_query.is_empty() {
                        "Type to search…".to_string()
                    } else {
                        format!("{}│", self.find_query)
                    }),
            )
            .when(!status_label.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(self.theme.text_secondary)
                        .child(status_label),
                )
            })
            .child(
                div()
                    .id("md-find-prev")
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(gpui::rgba(0xFFFFFF10))
                    .text_size(px(11.0))
                    .text_color(self.theme.text_secondary)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_active).text_color(self.theme.text_primary))
                    .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx)))
                    .child("↑"),
            )
            .child(
                div()
                    .id("md-find-next")
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(gpui::rgba(0xFFFFFF10))
                    .text_size(px(11.0))
                    .text_color(self.theme.text_secondary)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(self.theme.bg_tab_active).text_color(self.theme.text_primary))
                    .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx)))
                    .child("↓"),
            )
            .child(
                div()
                    .id("md-find-close")
                    .px(px(5.0))
                    .text_size(px(13.0))
                    .text_color(self.theme.text_muted)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.text_color(self.theme.text_primary))
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx)))
                    .child("×"),
            )
            .into_any_element()
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("markdown.md")
            .to_string()
    }

    pub fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => {
                self.read_error = None;
                self.save_error = None;
                self.saved_content = text.clone();
                self.content = text;
                self.selected_range = 0..0;
                self.selection_reversed = false;
                self.marked_range = None;
                self.content_epoch += 1;
                self.mode = if self.content.trim().is_empty() {
                    MdViewMode::Edit
                } else {
                    MdViewMode::Preview
                };
            }
            Err(err) => {
                self.read_error = Some(err.to_string());
            }
        }
        cx.notify();
    }

    pub fn is_dirty(&self) -> bool {
        self.read_error.is_none() && self.content != self.saved_content
    }

    pub fn set_mode(&mut self, mode: MdViewMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_error.is_some() && mode != MdViewMode::Preview {
            return;
        }
        self.mode = mode;
        if mode != MdViewMode::Preview {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub fn save_to_disk(&mut self, cx: &mut Context<Self>) {
        if self.read_error.is_some() {
            return;
        }
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&self.path, &self.content) {
            Ok(()) => {
                self.saved_content = self.content.clone();
                self.save_error = None;
                self.saved_flash = true;
                cx.emit(MarkdownPaneEvent::Saved);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1400))
                        .await;
                    let _ = this.update(cx, |pane, cx| {
                        pane.saved_flash = false;
                        cx.notify();
                    });
                })
                .detach();
            }
            Err(err) => {
                self.save_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    fn cursor_offset(&self) -> usize {
        buf_cursor_offset(&self.selected_range, self.selection_reversed)
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let clamped = offset.min(self.content.len());
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let clamped = offset.min(self.content.len());
        let (range, reversed) =
            select_to_offset(&self.selected_range, self.selection_reversed, clamped);
        self.selected_range = range;
        self.selection_reversed = reversed;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn line_above_offset(&self, cur: usize) -> Option<usize> {
        let cur_line_start = line_start_offset(&self.content, cur);
        if cur_line_start == 0 {
            return None;
        }
        let col = self.content[cur_line_start..cur].chars().count();
        let prev_end = cur_line_start - 1;
        let prev_start = line_start_offset(&self.content, prev_end);
        Some(advance_chars(&self.content, prev_start, prev_end, col))
    }

    fn line_below_offset(&self, cur: usize) -> Option<usize> {
        let cur_line_end = line_end_offset(&self.content, cur);
        if cur_line_end >= self.content.len() {
            return None;
        }
        let cur_line_start = line_start_offset(&self.content, cur);
        let col = self.content[cur_line_start..cur].chars().count();
        let next_start = cur_line_end + 1;
        let next_end = line_end_offset(&self.content, next_start);
        Some(advance_chars(&self.content, next_start, next_end, col))
    }

    fn on_editor_key_down(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();
        let cmd = ks.modifiers.platform;
        let alt = ks.modifiers.alt;
        let shift = ks.modifiers.shift;
        let ctrl = ks.modifiers.control;
        let primary = if cfg!(target_os = "macos") {
            cmd
        } else {
            ctrl
        };

        if primary && !alt && key.eq_ignore_ascii_case("s") {
            self.save_to_disk(cx);
            cx.stop_propagation();
            return;
        }
        if primary && !alt && key.eq_ignore_ascii_case("a") {
            self.move_to(0, window, cx);
            self.select_to(self.content.len(), window, cx);
            cx.stop_propagation();
            return;
        }
        if primary && !alt && key.eq_ignore_ascii_case("c") {
            if !self.selected_range.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.content[self.selected_range.clone()].to_string(),
                ));
            }
            cx.stop_propagation();
            return;
        }
        if primary && !alt && key.eq_ignore_ascii_case("x") {
            if !self.selected_range.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    self.content[self.selected_range.clone()].to_string(),
                ));
                self.replace_text_in_range(None, "", window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if primary && !alt && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                let normalized = normalize_line_endings(&text);
                self.replace_text_in_range(None, &normalized, window, cx);
            }
            cx.stop_propagation();
            return;
        }

        if cfg!(not(target_os = "macos")) && ctrl && !alt && !cmd {
            match key {
                "left" => {
                    let target = previous_word_boundary(&self.content, self.cursor_offset());
                    if shift {
                        self.select_to(target, window, cx);
                    } else {
                        self.move_to(target, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "right" => {
                    let target = next_word_boundary(&self.content, self.cursor_offset());
                    if shift {
                        self.select_to(target, window, cx);
                    } else {
                        self.move_to(target, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "home" => {
                    if shift {
                        self.select_to(0, window, cx);
                    } else {
                        self.move_to(0, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "end" => {
                    if shift {
                        self.select_to(self.content.len(), window, cx);
                    } else {
                        self.move_to(self.content.len(), window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    if self.selected_range.is_empty() {
                        let prev = previous_word_boundary(&self.content, self.cursor_offset());
                        self.select_to(prev, window, cx);
                    }
                    self.replace_text_in_range(None, "", window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
            return;
        }

        if cmd && !alt && !ctrl {
            match key {
                "left" => {
                    let target = line_start_offset(&self.content, self.cursor_offset());
                    if shift {
                        self.select_to(target, window, cx);
                    } else {
                        self.move_to(target, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "right" => {
                    let target = line_end_offset(&self.content, self.cursor_offset());
                    if shift {
                        self.select_to(target, window, cx);
                    } else {
                        self.move_to(target, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "up" => {
                    if shift {
                        self.select_to(0, window, cx);
                    } else {
                        self.move_to(0, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "down" => {
                    if shift {
                        self.select_to(self.content.len(), window, cx);
                    } else {
                        self.move_to(self.content.len(), window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    let cur = self.cursor_offset();
                    let line_start = line_start_offset(&self.content, cur);
                    if self.selected_range.is_empty() && cur > line_start {
                        self.selected_range = line_start..cur;
                    }
                    self.replace_text_in_range(None, "", window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
            return;
        }

        if ctrl {
            return;
        }

        match key {
            "left" => {
                let target = if alt {
                    previous_word_boundary(&self.content, self.cursor_offset())
                } else if !shift && !self.selected_range.is_empty() {
                    self.selected_range.start
                } else {
                    previous_grapheme(&self.content, self.cursor_offset())
                };
                if shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "right" => {
                let target = if alt {
                    next_word_boundary(&self.content, self.cursor_offset())
                } else if !shift && !self.selected_range.is_empty() {
                    self.selected_range.end
                } else {
                    next_grapheme(&self.content, self.cursor_offset())
                };
                if shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "up" => {
                let target = self.line_above_offset(self.cursor_offset()).unwrap_or(0);
                if shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "down" => {
                let target = self
                    .line_below_offset(self.cursor_offset())
                    .unwrap_or(self.content.len());
                if shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "home" => {
                let target = line_start_offset(&self.content, self.cursor_offset());
                if shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "end" => {
                let target = line_end_offset(&self.content, self.cursor_offset());
                if shift {
                    self.select_to(target, window, cx);
                } else {
                    self.move_to(target, window, cx);
                }
                cx.stop_propagation();
            }
            "backspace" => {
                if self.selected_range.is_empty() {
                    let prev = if alt {
                        previous_word_boundary(&self.content, self.cursor_offset())
                    } else {
                        previous_grapheme(&self.content, self.cursor_offset())
                    };
                    self.select_to(prev, window, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
                cx.stop_propagation();
            }
            "delete" => {
                if self.selected_range.is_empty() {
                    let next = next_grapheme(&self.content, self.cursor_offset());
                    self.select_to(next, window, cx);
                }
                self.replace_text_in_range(None, "", window, cx);
                cx.stop_propagation();
            }
            "enter" | "return" => {
                self.replace_text_in_range(None, "\n", window, cx);
                cx.stop_propagation();
            }
            "tab" => {
                self.replace_text_in_range(None, "  ", window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() || self.last_lines.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        let row = ((f32::from(position.y - bounds.top())) / f32::from(self.last_line_height))
            .floor()
            .max(0.0) as usize;
        let Some(line) = self.last_lines.get(row) else {
            return self.content.len();
        };
        let rel_x = (position.x - bounds.left()).max(px(0.0));
        let idx = line.shaped.closest_index_for_x(rel_x);
        (line.byte_start + idx).min(line.byte_start + line.text.len())
    }

    fn on_editor_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.is_selecting = true;
        let offset = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
    }

    fn on_editor_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            let offset = self.index_for_mouse_position(event.position);
            self.select_to(offset, window, cx);
        }
    }

    fn on_editor_mouse_up(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.is_selecting = false;
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        utf8_offset_to_utf16(&self.content, offset)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        utf8_range_from_utf16(&self.content, range_utf16)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        utf8_range_to_utf16(&self.content, range)
    }

    fn point_for_offset(&self, offset: usize) -> Option<(usize, Pixels)> {
        let target = offset.min(self.content.len());
        for (row, line) in self.last_lines.iter().enumerate() {
            let end = line.byte_start + line.text.len();
            if target >= line.byte_start && target <= end {
                return Some((row, line.shaped.x_for_index(target - line.byte_start)));
            }
        }
        self.last_lines
            .last()
            .map(|l| (self.last_lines.len() - 1, l.shaped.width))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inlines_element(
        &self,
        id: ElementId,
        inlines: &[MdInline],
        base_font: &Font,
        mono_font: &Font,
        base_color: Hsla,
        bold_base: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let (text, runs, links) =
            inlines_to_styled_text(inlines, base_font, mono_font, base_color, bold_base, &self.theme);
        if text.is_empty() {
            return div().into_any_element();
        }
        let final_runs = if self.find_open && !self.find_query.is_empty() {
            let match_ranges = find_case_insensitive_ranges(&text, &self.find_query);
            if match_ranges.is_empty() {
                runs
            } else {
                let overlays: Vec<(Range<usize>, Hsla)> = match_ranges
                    .into_iter()
                    .map(|r| (r, gpui::rgba(0xF59E0B55).into()))
                    .collect();
                overlay_run_backgrounds(&runs, &overlays)
            }
        } else {
            runs
        };
        let styled = StyledText::new(SharedString::from(text)).with_runs(final_runs);
        if links.is_empty() {
            return styled.into_any_element();
        }
        let ranges: Vec<Range<usize>> = links.iter().map(|l| l.byte_start..l.byte_end).collect();
        let urls: Vec<String> = links.into_iter().map(|l| l.url).collect();
        let pane_weak = cx.entity().downgrade();
        InteractiveText::new(id, styled)
            .on_click(ranges, move |idx, _, cx| {
                if let Some(url) = urls.get(idx) {
                    let url = url.clone();
                    let _ = pane_weak.update(cx, |pane, cx| {
                        pane.handle_link_click(&url, cx);
                    });
                }
            })
            .into_any_element()
    }

    fn render_md_blocks(
        &self,
        blocks: &[MdBlock],
        prefix_id: u64,
        base_font: &Font,
        mono_font: &Font,
        code_counter: &mut usize,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let scale = (self.font_size / 13.5).clamp(0.75, 1.8);
        let mut out = Vec::new();
        for (idx, block) in blocks.iter().enumerate() {
            let block_id = prefix_id * 1000 + idx as u64;
            match block {
                MdBlock::Heading {
                    level,
                    centered,
                    inlines,
                } => {
                    let size_px = match level {
                        1 => 22.0,
                        2 => 17.5,
                        3 => 15.0,
                        4 => 13.5,
                        _ => 12.5,
                    } * scale;
                    let mut h_font = base_font.clone();
                    h_font.weight = FontWeight::BOLD;
                    let el = div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .when(*centered, |d| d.items_center())
                        .pt(if *level == 1 { px(4.0) } else { px(10.0) })
                        .pb(if *level <= 2 { px(6.0) } else { px(2.0) })
                        .when(*level <= 2, |d| {
                            d.border_b_1().border_color(self.theme.border_subtle)
                        })
                        .text_size(px(size_px))
                        .line_height(px((size_px * 1.35).ceil()))
                        .child(self.render_inlines_element(
                            ("md-h", block_id).into(),
                            inlines,
                            &h_font,
                            mono_font,
                            self.theme.text_primary.into(),
                            true,
                            cx,
                        ));
                    out.push(el.into_any_element());
                }
                MdBlock::Paragraph { centered, inlines } => {
                    let size_px = 13.5 * scale;
                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .when(*centered, |d| d.items_center())
                            .text_size(px(size_px))
                            .line_height(px((size_px * 1.55).ceil()))
                            .child(self.render_inlines_element(
                                ("md-p", block_id).into(),
                                inlines,
                                base_font,
                                mono_font,
                                self.theme.text_primary.into(),
                                false,
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
                MdBlock::Image {
                    src,
                    alt,
                    width,
                    centered,
                } => {
                    let resolved = if src.starts_with("http://") || src.starts_with("https://") {
                        None
                    } else {
                        let p = PathBuf::from(src);
                        let candidate = if p.is_absolute() {
                            p
                        } else {
                            self.path
                                .parent()
                                .map(|parent| parent.join(p))
                                .unwrap_or_else(|| PathBuf::from(src))
                        };
                        candidate.is_file().then_some(candidate)
                    };
                    let content: gpui::AnyElement = if let Some(img_path) = resolved {
                        if let Some(w) = width {
                            img(img_path)
                                .w(px(w.clamp(24.0, 640.0)))
                                .object_fit(ObjectFit::Contain)
                                .rounded(px(8.0))
                                .into_any_element()
                        } else {
                            img(img_path)
                                .max_w(px(640.0))
                                .max_h(px(480.0))
                                .object_fit(ObjectFit::Contain)
                                .rounded(px(8.0))
                                .into_any_element()
                        }
                    } else {
                        let label = if alt.is_empty() {
                            src.clone()
                        } else {
                            format!("[image: {alt}]")
                        };
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(gpui::rgba(0xFFFFFF0D))
                            .text_size(px(12.0 * scale))
                            .text_color(self.theme.text_muted)
                            .child(label)
                            .into_any_element()
                    };
                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .py(px(6.0))
                            .when(*centered, |d| d.items_center())
                            .child(content)
                            .into_any_element(),
                    );
                }
                MdBlock::CodeBlock { lang, code } => {
                    let code_idx = *code_counter;
                    *code_counter += 1;
                    let is_copied = self.copied_code_idx == Some(code_idx);
                    let code_copy = code.clone();
                    let code_run = code.clone();
                    let code_insert = code.clone();
                    let is_shell = lang.as_deref().is_some_and(|l| {
                        matches!(
                            l.to_ascii_lowercase().as_str(),
                            "sh" | "bash" | "zsh" | "shell" | "ps1" | "powershell" | "pwsh" | "cmd" | "bat"
                        )
                    });
                    let lang_label = lang.clone().unwrap_or_else(|| "code".to_string());

                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .rounded(px(7.0))
                            .bg(self.theme.bg_surface)
                            .border_1()
                            .border_color(self.theme.border_subtle)
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .bg(self.theme.subtle_fill())
                                    .border_b_1()
                                    .border_color(self.theme.border_subtle)
                                    .child(
                                        div()
                                            .font_family(mono_font_family())
                                            .text_size(px(10.5))
                                            .text_color(self.theme.text_muted)
                                            .child(lang_label),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(4.0))
                                            .when(is_shell && !code.trim().is_empty(), |el| {
                                                el.child(
                                                    div()
                                                        .id(("md-code-insert", code_idx as u64))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(gpui::rgba(0xFFFFFF10))
                                                        .text_size(px(10.5))
                                                        .text_color(self.theme.text_secondary)
                                                        .cursor(CursorStyle::PointingHand)
                                                        .hover(|s| {
                                                            s.bg(self.theme.bg_tab_active)
                                                                .text_color(self.theme.text_primary)
                                                        })
                                                        .tooltip(hint_tooltip("Insert into Prompt", None))
                                                        .on_click(cx.listener(move |_, _, _, cx| {
                                                            cx.emit(MarkdownPaneEvent::InsertCommand(
                                                                code_insert.clone(),
                                                            ));
                                                        }))
                                                        .child("Insert"),
                                                )
                                                .child(
                                                    div()
                                                        .id(("md-code-run", code_idx as u64))
                                                        .flex()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(gpui::rgba(0x3B82F626))
                                                        .text_size(px(10.5))
                                                        .text_color(gpui::rgb(0x93C5FD))
                                                        .cursor(CursorStyle::PointingHand)
                                                        .hover(|s| {
                                                            s.bg(self.theme.accent)
                                                                .text_color(gpui::rgb(0xFFFFFF))
                                                        })
                                                        .on_click(cx.listener(move |_, _, _, cx| {
                                                            cx.emit(MarkdownPaneEvent::RunCommand(
                                                                code_run.clone(),
                                                            ));
                                                        }))
                                                        .child(
                                                            svg()
                                                                .data(PLAY_SVG)
                                                                .size(px(10.0))
                                                                .text_color(gpui::rgb(0x93C5FD)),
                                                        )
                                                        .child("Run"),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(("md-code-copy", code_idx as u64))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(22.0))
                                                    .rounded(px(4.0))
                                                    .bg(gpui::rgba(0xFFFFFF0D))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .hover(|s| s.bg(self.theme.bg_tab_active))
                                                    .tooltip(hint_tooltip("Copy Code", None))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                code_copy.clone(),
                                                            ),
                                                        );
                                                        this.copied_code_idx = Some(code_idx);
                                                        cx.notify();
                                                        cx.spawn(async move |this, cx| {
                                                            cx.background_executor()
                                                                .timer(std::time::Duration::from_millis(
                                                                    1200,
                                                                ))
                                                                .await;
                                                            let _ = this.update(cx, |pane, cx| {
                                                                if pane.copied_code_idx
                                                                    == Some(code_idx)
                                                                {
                                                                    pane.copied_code_idx = None;
                                                                    cx.notify();
                                                                }
                                                            });
                                                        })
                                                        .detach();
                                                    }))
                                                    .child(
                                                        svg()
                                                            .data(if is_copied {
                                                                CHECK_SVG
                                                            } else {
                                                                COPY_SVG
                                                            })
                                                            .size(px(12.0))
                                                            .text_color(if is_copied {
                                                                self.theme.success
                                                            } else {
                                                                self.theme.text_secondary
                                                            }),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .p(px(10.0))
                                    .font_family(mono_font_family())
                                    .text_size(px(12.5 * scale))
                                    .line_height(px((18.5 * scale).ceil()))
                                    .text_color(self.theme.text_primary)
                                    .child(code.clone()),
                            )
                            .into_any_element(),
                    );
                }
                MdBlock::Blockquote(inner) => {
                    let children = self.render_md_blocks(
                        inner,
                        block_id,
                        base_font,
                        mono_font,
                        code_counter,
                        cx,
                    );
                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .w_full()
                            .pl(px(12.0))
                            .pr(px(10.0))
                            .py(px(6.0))
                            .rounded_r(px(6.0))
                            .bg(gpui::rgba(0x3B82F610))
                            .border_l_2()
                            .border_color(self.theme.accent)
                            .children(children)
                            .into_any_element(),
                    );
                }
                MdBlock::Callout { kind, blocks: inner } => {
                    let (border_c, bg_c, title_c) = match kind {
                        MdCalloutKind::Note => (
                            gpui::rgb(0x3B82F6),
                            gpui::rgba(0x3B82F618),
                            gpui::rgb(0x93C5FD),
                        ),
                        MdCalloutKind::Tip => (
                            gpui::rgb(0x22C55E),
                            gpui::rgba(0x22C55E18),
                            gpui::rgb(0x86EFAC),
                        ),
                        MdCalloutKind::Important => (
                            gpui::rgb(0xA855F7),
                            gpui::rgba(0xA855F718),
                            gpui::rgb(0xD8B4FE),
                        ),
                        MdCalloutKind::Warning => (
                            gpui::rgb(0xF59E0B),
                            gpui::rgba(0xF59E0B18),
                            gpui::rgb(0xFCD34D),
                        ),
                        MdCalloutKind::Caution => (
                            gpui::rgb(0xEF4444),
                            gpui::rgba(0xEF444418),
                            gpui::rgb(0xFCA5A5),
                        ),
                    };
                    let children = self.render_md_blocks(
                        inner,
                        block_id,
                        base_font,
                        mono_font,
                        code_counter,
                        cx,
                    );
                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .w_full()
                            .pl(px(12.0))
                            .pr(px(10.0))
                            .py(px(8.0))
                            .rounded_r(px(6.0))
                            .bg(bg_c)
                            .border_l_2()
                            .border_color(border_c)
                            .child(
                                div()
                                    .text_size(px(10.5 * scale))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(title_c)
                                    .child(kind.label()),
                            )
                            .children(children)
                            .into_any_element(),
                    );
                }
                MdBlock::List { ordered, items } => {
                    let size_px = 13.5 * scale;
                    let mut list_col = div().flex().flex_col().gap(px(4.0)).w_full();
                    for (item_idx, item) in items.iter().enumerate() {
                        let indent_px = (item.indent as f32) * 16.0;
                        let marker = match item.checked {
                            Some(true) => "☑".to_string(),
                            Some(false) => "☐".to_string(),
                            None if *ordered => format!("{}.", item_idx + 1),
                            None => "•".to_string(),
                        };
                        let marker_color = match item.checked {
                            Some(true) => self.theme.success,
                            Some(false) => self.theme.text_muted,
                            None => self.theme.accent,
                        };
                        list_col = list_col.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_start()
                                .gap(px(8.0))
                                .pl(px(indent_px + 4.0))
                                .text_size(px(size_px))
                                .line_height(px((size_px * 1.48).ceil()))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .w(px(18.0))
                                        .text_color(marker_color)
                                        .child(marker),
                                )
                                .child(
                                    div().flex_1().min_w_0().child(self.render_inlines_element(
                                        ("md-li", block_id * 100 + item_idx as u64).into(),
                                        &item.inlines,
                                        base_font,
                                        mono_font,
                                        self.theme.text_primary.into(),
                                        false,
                                        cx,
                                    )),
                                ),
                        );
                    }
                    out.push(list_col.into_any_element());
                }
                MdBlock::Table { headers, rows } => {
                    let mut h_font = base_font.clone();
                    h_font.weight = FontWeight::SEMIBOLD;

                    let mut header_row = div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .bg(gpui::rgba(0xFFFFFF0A))
                        .border_b_1()
                        .border_color(self.theme.border_subtle);
                    for (c_idx, cell) in headers.iter().enumerate() {
                        header_row = header_row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(6.0))
                                .text_size(px(12.5 * scale))
                                .when(c_idx > 0, |d| {
                                    d.border_l_1().border_color(self.theme.border_subtle)
                                })
                                .child(self.render_inlines_element(
                                    ("md-th", block_id * 100 + c_idx as u64).into(),
                                    cell,
                                    &h_font,
                                    mono_font,
                                    self.theme.text_primary.into(),
                                    true,
                                    cx,
                                )),
                        );
                    }

                    let mut table = div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(self.theme.border_subtle)
                        .overflow_hidden()
                        .child(header_row);

                    for (r_idx, row) in rows.iter().enumerate() {
                        let mut r_el = div()
                            .flex()
                            .flex_row()
                            .w_full()
                            .when(r_idx % 2 == 1, |d| d.bg(gpui::rgba(0xFFFFFF04)))
                            .when(r_idx + 1 < rows.len(), |d| {
                                d.border_b_1().border_color(self.theme.border_subtle)
                            });
                        for (c_idx, cell) in row.iter().enumerate() {
                            r_el = r_el.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .text_size(px(12.5 * scale))
                                    .when(c_idx > 0, |d| {
                                        d.border_l_1().border_color(self.theme.border_subtle)
                                    })
                                    .child(self.render_inlines_element(
                                        (
                                            "md-td",
                                            block_id * 10_000 + (r_idx * 100 + c_idx) as u64,
                                        )
                                            .into(),
                                        cell,
                                        base_font,
                                        mono_font,
                                        self.theme.text_secondary.into(),
                                        false,
                                        cx,
                                    )),
                            );
                        }
                        table = table.child(r_el);
                    }

                    out.push(table.into_any_element());
                }
                MdBlock::ThematicBreak => {
                    out.push(
                        div()
                            .w_full()
                            .h(px(1.0))
                            .my(px(6.0))
                            .bg(self.theme.border_subtle)
                            .into_any_element(),
                    );
                }
            }
        }
        out
    }

    fn render_preview(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let base_font = font(ui_font_family());
        let mono_font = font(mono_font_family());
        if self.cached_blocks.0 != self.content_epoch {
            self.cached_blocks = (self.content_epoch, parse_markdown(&self.content));
        }
        let blocks = self.cached_blocks.1.clone();
        let mut code_counter = 0usize;
        let rendered_blocks =
            self.render_md_blocks(&blocks, 1, &base_font, &mono_font, &mut code_counter, cx);

        div()
            .id("md-preview-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .px(px(24.0))
            .py(px(18.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(760.0))
                    .gap(px(10.0))
                    .when(rendered_blocks.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(13.0))
                                .text_color(self.theme.text_muted)
                                .child("Empty Markdown file — switch to Edit or Split to start writing."),
                        )
                    })
                    .children(rendered_blocks),
            )
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("md-editor-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.editor_scroll)
            .bg(gpui::rgba(0x00000024))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_editor_mouse_down))
            .on_mouse_move(cx.listener(Self::on_editor_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_editor_mouse_up))
            .p(px(16.0))
            .child(MdEditorElement { pane: cx.entity() })
    }
}

impl EntityInputHandler for MarkdownPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        self.content = format!(
            "{}{new_text}{}",
            &self.content[..range.start],
            &self.content[range.end..],
        );
        self.content_epoch += 1;
        let cursor = range.start + new_text.len();
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.save_error = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        self.content = format!(
            "{}{new_text}{}",
            &self.content[..range.start],
            &self.content[range.end..],
        );
        self.content_epoch += 1;
        self.marked_range = (!new_text.is_empty()).then_some(range.start..range.start + new_text.len());
        self.selected_range = compute_marked_selection_utf8(
            &self.content,
            range.start,
            new_text,
            new_selected_range_utf16,
        );
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.content.is_empty() {
            return Some(Bounds::new(
                bounds.origin,
                size(px(0.0), self.last_line_height),
            ));
        }
        let range = self.range_from_utf16(&range_utf16);
        let (s_row, s_x) = self.point_for_offset(range.start)?;
        let (e_row, e_x) = self.point_for_offset(range.end)?;
        Some(Bounds::from_corners(
            point(
                bounds.left() + s_x,
                bounds.top() + self.last_line_height * s_row as f32,
            ),
            point(
                bounds.left() + e_x,
                bounds.top() + self.last_line_height * (e_row + 1) as f32,
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.index_for_mouse_position(pt);
        Some(self.offset_to_utf16(offset))
    }
}

const MAX_MD_LINE_CACHE: usize = 8_000;

fn md_line_cache_key(color_kind: u8, raw_line: &str, font_size: f32) -> (u64, u32) {
    let mut hasher = DefaultHasher::new();
    color_kind.hash(&mut hasher);
    raw_line.hash(&mut hasher);
    (hasher.finish(), font_size.to_bits())
}

struct MdEditorElement {
    pane: Entity<MarkdownPane>,
}

struct MdEditorPrepaint {
    lines: Vec<ShapedEditorLine>,
    newly_shaped: Vec<((u64, u32), ShapedLine)>,
    selection_quads: Vec<PaintQuad>,
    cursor_quad: Option<PaintQuad>,
    line_height: Pixels,
}

impl Element for MdEditorElement {
    type RequestLayoutState = ();
    type PrepaintState = MdEditorPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let pane = self.pane.read(cx);
        let line_count = pane.content.split('\n').count().max(1);
        let line_height = px((pane.font_size * 1.45).ceil());
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = (line_height * line_count as f32 + px(80.0)).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let pane = self.pane.read(cx);
        let font_size = px(pane.font_size);
        let line_height = px((pane.font_size * 1.45).ceil());
        let base_font = font(mono_font_family());
        let selected = pane.selected_range.clone();
        let cursor = pane.cursor_offset();
        let sel_color: Hsla = pane.theme.selection.into();
        let cursor_color: Hsla = pane.theme.cursor.into();

        let mut shaped_lines = Vec::new();
        let mut newly_shaped = Vec::new();
        let mut offset = 0usize;
        for raw_line in pane.content.split('\n') {
            let trimmed = raw_line.trim_start();
            let (color_kind, color): (u8, Hsla) = if trimmed.starts_with('#') {
                (1, gpui::rgb(0x93C5FD).into())
            } else if trimmed.starts_with('>') {
                (2, pane.theme.text_secondary.into())
            } else if trimmed.starts_with("```") {
                (3, pane.theme.syn_string.into())
            } else {
                (0, pane.theme.text_primary.into())
            };
            let key = md_line_cache_key(color_kind, raw_line, pane.font_size);
            let text = SharedString::from(raw_line.to_string());
            let shaped = if let Some(cached) = pane.line_shape_cache.get(&key) {
                cached.clone()
            } else {
                let runs = vec![TextRun {
                    len: raw_line.len(),
                    font: base_font.clone(),
                    color,
                    ..Default::default()
                }];
                let line = window
                    .text_system()
                    .shape_line(text.clone(), font_size, &runs, None);
                newly_shaped.push((key, line.clone()));
                line
            };
            shaped_lines.push(ShapedEditorLine {
                byte_start: offset,
                text,
                shaped,
            });
            offset += raw_line.len() + 1;
        }

        let mut selection_quads = Vec::new();
        let mut cursor_quad = None;

        if pane.find_open && !pane.find_query.is_empty() {
            let match_bg: Hsla = gpui::rgba(0xF59E0B44).into();
            let active_match_bg: Hsla = gpui::rgba(0xF59E0B99).into();
            let doc_matches = find_case_insensitive_ranges(&pane.content, &pane.find_query);
            let active_idx = if doc_matches.is_empty() {
                None
            } else {
                Some(pane.find_match_idx % doc_matches.len())
            };
            for (m_idx, m_range) in doc_matches.into_iter().enumerate() {
                let color = if active_idx == Some(m_idx) {
                    active_match_bg
                } else {
                    match_bg
                };
                for (row, line) in shaped_lines.iter().enumerate() {
                    let line_start = line.byte_start;
                    let line_end = line_start + line.text.len();
                    if m_range.end > line_start && m_range.start < line_end {
                        let s = m_range.start.saturating_sub(line_start).min(line.text.len());
                        let e = (m_range.end - line_start).min(line.text.len());
                        let x1 = line.shaped.x_for_index(s);
                        let x2 = line.shaped.x_for_index(e);
                        if x2 > x1 {
                            selection_quads.push(fill(
                                Bounds::new(
                                    point(bounds.left() + x1, bounds.top() + line_height * row as f32),
                                    size(x2 - x1, line_height),
                                ),
                                color,
                            ));
                        }
                    }
                }
            }
        }

        if selected.is_empty() {
            for (row, line) in shaped_lines.iter().enumerate() {
                let line_end = line.byte_start + line.text.len();
                if cursor >= line.byte_start && cursor <= line_end {
                    let x = line.shaped.x_for_index(cursor - line.byte_start);
                    cursor_quad = Some(fill(
                        Bounds::new(
                            point(
                                bounds.left() + x,
                                bounds.top() + line_height * row as f32 + px(2.0),
                            ),
                            size(px(2.0), line_height - px(4.0)),
                        ),
                        cursor_color,
                    ));
                    break;
                }
            }
        } else {
            for (row, line) in shaped_lines.iter().enumerate() {
                let line_start = line.byte_start;
                let line_end = line_start + line.text.len();
                if selected.end > line_start && selected.start <= line_end {
                    let s = selected.start.saturating_sub(line_start).min(line.text.len());
                    let e = (selected.end - line_start).min(line.text.len());
                    let x1 = line.shaped.x_for_index(s);
                    let mut x2 = line.shaped.x_for_index(e);
                    if selected.end > line_end && e == line.text.len() {
                        x2 += px(6.0);
                    }
                    if x2 > x1 {
                        selection_quads.push(fill(
                            Bounds::new(
                                point(bounds.left() + x1, bounds.top() + line_height * row as f32),
                                size(x2 - x1, line_height),
                            ),
                            sel_color,
                        ));
                    }
                }
            }
        }

        MdEditorPrepaint {
            lines: shaped_lines,
            newly_shaped,
            selection_quads,
            cursor_quad,
            line_height,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.pane.clone()),
            cx,
        );

        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }

        let mask = window.content_mask().bounds;
        let vis_top = mask.top() - prepaint.line_height;
        let vis_bottom = mask.bottom() + prepaint.line_height;
        for (row, line) in prepaint.lines.iter().enumerate() {
            let y = bounds.top() + prepaint.line_height * row as f32;
            if y + prepaint.line_height < vis_top || y > vis_bottom {
                continue;
            }
            let origin = point(bounds.left(), y);
            let _ = line
                .shaped
                .paint(origin, prepaint.line_height, gpui::TextAlign::Left, None, window, cx);
        }

        if focus_handle.is_focused(window)
            && let Some(quad) = prepaint.cursor_quad.take()
        {
            window.paint_quad(quad);
        }

        let lines = std::mem::take(&mut prepaint.lines);
        let newly_shaped = std::mem::take(&mut prepaint.newly_shaped);
        let line_height = prepaint.line_height;
        self.pane.update(cx, |pane, _| {
            if !newly_shaped.is_empty() {
                if pane.line_shape_cache.len() + newly_shaped.len() > MAX_MD_LINE_CACHE {
                    pane.line_shape_cache.clear();
                }
                for (k, v) in newly_shaped {
                    pane.line_shape_cache.insert(k, v);
                }
            }
            pane.last_bounds = Some(bounds);
            pane.last_lines = lines;
            pane.last_line_height = line_height;
        });
    }
}

impl Render for MarkdownPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("markdown.md")
            .to_string();
        let short_path = shorten_home(&self.path.to_string_lossy());
        let dirty = self.is_dirty();
        let path_str = self.path.to_string_lossy().into_owned();

        let mode_btn = |id: &'static str, label: &'static str, target: MdViewMode| {
            let active = self.mode == target;
            div()
                .id(id)
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .cursor(CursorStyle::PointingHand)
                .bg(if active {
                    self.theme.bg_tab_active
                } else {
                    gpui::rgba(0x00000000)
                })
                .text_color(if active {
                    self.theme.text_primary
                } else {
                    self.theme.text_muted
                })
                .hover(|s| s.text_color(self.theme.text_primary))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_mode(target, window, cx);
                }))
                .child(label)
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .h(px(38.0))
            .w_full()
            .px(px(14.0))
            .bg(gpui::rgba(0xFFFFFF04))
            .border_b_1()
            .border_color(self.theme.border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        svg()
                            .data(FILE_SVG)
                            .size(px(14.0))
                            .text_color(gpui::rgb(0x60A5FA)),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_primary)
                            .truncate()
                            .child(file_name),
                    )
                    .when(dirty, |el| {
                        el.child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(gpui::rgba(0xF59E0B26))
                                .text_size(px(10.0))
                                .text_color(gpui::rgb(0xFBBF24))
                                .child("Unsaved"),
                        )
                    })
                    .when(self.saved_flash && !dirty, |el| {
                        el.child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(gpui::rgba(0x22C55E26))
                                .text_size(px(10.0))
                                .text_color(self.theme.success)
                                .child("Saved ✓"),
                        )
                    })
                    .child(
                        div()
                            .font_family(mono_font_family())
                            .text_size(px(10.5))
                            .text_color(self.theme.text_muted)
                            .truncate()
                            .child(short_path),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(2.0))
                            .p(px(2.0))
                            .rounded(px(6.0))
                            .bg(gpui::rgba(0x00000033))
                            .child(mode_btn("md-mode-read", "Read", MdViewMode::Preview))
                            .child(mode_btn("md-mode-split", "Split", MdViewMode::Split))
                            .child(mode_btn("md-mode-edit", "Edit", MdViewMode::Edit)),
                    )
                    .child(
                        div()
                            .id("md-side-toggle")
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(gpui::rgba(0xFFFFFF10))
                            .text_size(px(11.0))
                            .text_color(self.theme.text_secondary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.bg_tab_hover).text_color(self.theme.text_primary))
                            .tooltip(hint_tooltip("Toggle Side-by-Side / Full View", None))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(MarkdownPaneEvent::ToggleSideBySide);
                            }))
                            .child(if self.side_by_side { "Full" } else { "Side" }),
                    )
                    .child(
                        div()
                            .id("md-save-btn")
                            .px(px(9.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(if dirty {
                                self.theme.accent
                            } else {
                                gpui::rgba(0xFFFFFF10)
                            })
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if dirty {
                                gpui::rgb(0xFFFFFF)
                            } else {
                                self.theme.text_secondary
                            })
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.accent).text_color(gpui::rgb(0xFFFFFF)))
                            .tooltip(hint_tooltip("Save Markdown File", Some(shortcuts::SAVE)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_to_disk(cx);
                            }))
                            .child("Save"),
                    )
                    .child(
                        div()
                            .id("md-insert-path")
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(gpui::rgba(0xFFFFFF10))
                            .text_size(px(11.0))
                            .text_color(self.theme.text_secondary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.bg_tab_hover).text_color(self.theme.text_primary))
                            .tooltip(hint_tooltip("Insert Path into Terminal", None))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(MarkdownPaneEvent::InsertPath(path_str.clone()));
                            }))
                            .child(">_"),
                    )
                    .child(
                        div()
                            .id("md-close-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.0))
                            .rounded(px(5.0))
                            .text_size(px(14.0))
                            .text_color(self.theme.text_secondary)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| {
                                s.bg(self.theme.bg_tab_hover)
                                    .text_color(self.theme.text_primary)
                            })
                            .tooltip(hint_tooltip("Back to Terminal", None))
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(MarkdownPaneEvent::CloseRequested);
                            }))
                            .child("×"),
                    ),
            );

        let body: gpui::AnyElement = if let Some(err) = self.read_error.clone() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .flex_1()
                .gap(px(10.0))
                .p(px(24.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(self.theme.danger)
                        .child("Unable to read file"),
                )
                .child(
                    div()
                        .max_w(px(520.0))
                        .p(px(10.0))
                        .rounded(px(6.0))
                        .bg(self.theme.bg_block)
                        .border_1()
                        .border_color(self.theme.border_subtle)
                        .font_family(mono_font_family())
                        .text_size(px(12.0))
                        .text_color(self.theme.text_secondary)
                        .child(err),
                )
                .child(
                    div()
                        .id("md-retry-read")
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(self.theme.accent)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui::rgb(0xFFFFFF))
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reload_from_disk(cx);
                        }))
                        .child("Retry"),
                )
                .into_any_element()
        } else {
            match self.mode {
                MdViewMode::Preview => self.render_preview(cx).into_any_element(),
                MdViewMode::Edit => self.render_editor(cx).into_any_element(),
                MdViewMode::Split => div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_editor(cx))
                    .child(
                        div()
                            .w(px(1.0))
                            .h_full()
                            .bg(self.theme.border_subtle),
                    )
                    .child(self.render_preview(cx))
                    .into_any_element(),
            }
        };

        let find_bar = self.find_open.then(|| {
            let count = find_case_insensitive_ranges(&self.content, &self.find_query).len();
            self.render_find_bar(count, cx)
        });

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(self.theme.bg_pane)
            .key_context("MarkdownEditor")
            .track_focus(&self.focus_handle)
            .on_drop::<gpui::ExternalPaths>(cx.listener(|_this, paths: &gpui::ExternalPaths, _, cx| {
                if let Some(p) = paths.paths().iter().find(|p| {
                    p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
                    })
                }) {
                    cx.emit(MarkdownPaneEvent::OpenFile(p.clone()));
                }
            }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key.eq_ignore_ascii_case("escape") {
                    if this.find_open {
                        this.close_find(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if this.mode == MdViewMode::Preview {
                        cx.emit(MarkdownPaneEvent::CloseRequested);
                        cx.stop_propagation();
                        return;
                    }
                }
                if this.mode != MdViewMode::Preview && this.read_error.is_none() {
                    this.on_editor_key_down(ev, window, cx);
                }
            }))
            .child(header)
            .children(find_bar)
            .when_some(self.save_error.clone(), |el, err| {
                el.child(
                    div()
                        .px(px(14.0))
                        .py(px(6.0))
                        .bg(gpui::rgba(0xEF444424))
                        .text_size(px(11.5))
                        .text_color(self.theme.danger)
                        .child(format!("Save failed: {err}")),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_marked_selection_safely_after_multibyte_utf8() {
        let content = "🚀 日本語 café 你好 world";
        let range_start = "🚀 日本語 café ".len();
        let new_text = "你好";
        // UTF-16 length of "你好" is 2; place cursor after first char (1).
        let sel = compute_marked_selection_utf8(content, range_start, new_text, Some(1..2));
        assert!(content.is_char_boundary(sel.start));
        assert!(content.is_char_boundary(sel.end));
        assert_eq!(&content[sel], "好");

        // Also clamp out-of-bounds UTF-16 selection without panicking.
        let clamped = compute_marked_selection_utf8(content, range_start, new_text, Some(0..999));
        assert!(content.is_char_boundary(clamped.start));
        assert!(content.is_char_boundary(clamped.end));
        assert_eq!(&content[clamped], "你好");
    }
}
