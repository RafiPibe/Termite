//! Interactive Markdown reader, live split preview, and full multi-line editor (`MarkdownPane`).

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
use crate::input_editor::{
    advance_chars, line_end_offset, line_start_offset, next_grapheme, next_word_boundary,
    previous_grapheme, previous_word_boundary,
};
use crate::markdown::{MdBlock, MdInline, inlines_to_styled_text, parse_markdown};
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
    InsertPath(String),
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
    content_epoch: u64,
    cached_blocks: (u64, Vec<MdBlock>),
}

impl EventEmitter<MarkdownPaneEvent> for MarkdownPane {}

impl Focusable for MarkdownPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MarkdownPane {
    pub fn open(path: PathBuf, theme: Theme, font_size: f32, cx: &mut Context<Self>) -> Self {
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let initial_mode = if content.trim().is_empty() {
            MdViewMode::Edit
        } else {
            MdViewMode::Preview
        };
        let initial_blocks = parse_markdown(&content);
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
            content_epoch: 1,
            cached_blocks: (1, initial_blocks),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.content != self.saved_content
    }

    pub fn set_mode(&mut self, mode: MdViewMode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        if mode != MdViewMode::Preview {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    pub fn save_to_disk(&mut self, cx: &mut Context<Self>) {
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
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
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
        if self.selection_reversed {
            self.selected_range.start = clamped;
        } else {
            self.selected_range.end = clamped;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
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
                self.replace_text_in_range(None, &text, window, cx);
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

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let clamped = offset.min(self.content.len());
        self.content[..clamped]
            .chars()
            .map(char::len_utf16)
            .sum()
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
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

    fn render_inlines_element(
        &self,
        id: ElementId,
        inlines: &[MdInline],
        base_font: &Font,
        mono_font: &Font,
        base_color: Hsla,
        bold_base: bool,
    ) -> gpui::AnyElement {
        let (text, runs, links) =
            inlines_to_styled_text(inlines, base_font, mono_font, base_color, bold_base, &self.theme);
        if text.is_empty() {
            return div().into_any_element();
        }
        let styled = StyledText::new(SharedString::from(text)).with_runs(runs);
        if links.is_empty() {
            return styled.into_any_element();
        }
        let ranges: Vec<Range<usize>> = links.iter().map(|l| l.byte_start..l.byte_end).collect();
        let urls: Vec<String> = links.into_iter().map(|l| l.url).collect();
        InteractiveText::new(id, styled)
            .on_click(ranges, move |idx, _, cx| {
                if let Some(url) = urls.get(idx)
                    && (url.starts_with("https://") || url.starts_with("http://"))
                {
                    cx.open_url(url);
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
                    };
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
                        ));
                    out.push(el.into_any_element());
                }
                MdBlock::Paragraph { centered, inlines } => {
                    out.push(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .when(*centered, |d| d.items_center())
                            .text_size(px(13.5))
                            .line_height(px(21.0))
                            .child(self.render_inlines_element(
                                ("md-p", block_id).into(),
                                inlines,
                                base_font,
                                mono_font,
                                self.theme.text_primary.into(),
                                false,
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
                    let size_px = width.unwrap_or(220.0).clamp(24.0, 640.0);
                    let content: gpui::AnyElement = if let Some(img_path) = resolved {
                        img(img_path)
                            .w(px(size_px))
                            .h(px(size_px))
                            .object_fit(ObjectFit::Contain)
                            .rounded(px(12.0))
                            .into_any_element()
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
                            .text_size(px(12.0))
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
                            .bg(gpui::rgb(0x13161E))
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
                                    .bg(gpui::rgba(0xFFFFFF06))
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
                                    .text_size(px(12.5))
                                    .line_height(px(18.5))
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
                MdBlock::List { ordered, items } => {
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
                                .text_size(px(13.5))
                                .line_height(px(20.0))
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
                                .text_size(px(12.5))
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
                                    .text_size(px(12.5))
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
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|r| (range.start + r.start)..(range.start + r.end))
            .unwrap_or_else(|| {
                let end = range.start + new_text.len();
                end..end
            });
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

struct MdEditorElement {
    pane: Entity<MarkdownPane>,
}

struct MdEditorPrepaint {
    lines: Vec<ShapedEditorLine>,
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
        let mut offset = 0usize;
        for raw_line in pane.content.split('\n') {
            let text = SharedString::from(raw_line.to_string());
            let runs = vec![TextRun {
                len: raw_line.len(),
                font: base_font.clone(),
                color: if raw_line.trim_start().starts_with('#') {
                    gpui::rgb(0x93C5FD).into()
                } else if raw_line.trim_start().starts_with('>') {
                    pane.theme.text_secondary.into()
                } else if raw_line.trim_start().starts_with("```") {
                    pane.theme.syn_string.into()
                } else {
                    pane.theme.text_primary.into()
                },
                ..Default::default()
            }];
            let shaped = window
                .text_system()
                .shape_line(text.clone(), font_size, &runs, None);
            shaped_lines.push(ShapedEditorLine {
                byte_start: offset,
                text,
                shaped,
            });
            offset += raw_line.len() + 1;
        }

        let mut selection_quads = Vec::new();
        let mut cursor_quad = None;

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

        for (row, line) in prepaint.lines.iter().enumerate() {
            let origin = point(bounds.left(), bounds.top() + prepaint.line_height * row as f32);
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
        let line_height = prepaint.line_height;
        self.pane.update(cx, |pane, _| {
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

        let body: gpui::AnyElement = match self.mode {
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
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(self.theme.bg_pane)
            .key_context("MarkdownEditor")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if this.mode == MdViewMode::Preview
                    && ev.keystroke.key.eq_ignore_ascii_case("escape")
                {
                    cx.emit(MarkdownPaneEvent::CloseRequested);
                    cx.stop_propagation();
                    return;
                }
                if this.mode != MdViewMode::Preview {
                    this.on_editor_key_down(ev, window, cx);
                }
            }))
            .child(header)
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
