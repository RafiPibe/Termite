//! Multi-line command input editor with syntax highlighting,
//! context-aware autocomplete + inline ghost text, mouse selection, IME, and shell history.

use std::ops::Range;
use std::path::PathBuf;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Render, ShapedLine, SharedString,
    Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill, font,
    point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::completions::{CompletionItem, CompletionKind, ProjectContext, ghost_suffix, suggest};
use crate::theme::{Theme, mono_font_family};

const MAX_HISTORY: usize = 500;
const MAX_SUGGESTIONS: usize = 6;

actions!(
    command_input,
    [
        AcceptSuggestion,
        NextSuggestion,
        PrevSuggestion,
        DismissSuggestions,
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteToLineStart,
        Left,
        Right,
        Up,
        Down,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectToLineStart,
        SelectToLineEnd,
        SelectUp,
        SelectDown,
        SelectToStart,
        SelectToEnd,
        SelectAll,
        Home,
        End,
        MoveToStart,
        MoveToEnd,
        Paste,
        Cut,
        Copy,
        Submit,
        Newline,
        Interrupt,
        Clear,
    ]
);

#[derive(Clone, Debug)]
pub enum CommandInputEvent {
    Submit(String),
    Clear,
    Interrupt,
}

#[derive(Clone, Debug)]
struct ShapedInputLine {
    byte_start: usize,
    text: SharedString,
    shaped: ShapedLine,
}

pub struct CommandInput {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_lines: Vec<ShapedInputLine>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    is_selecting: bool,
    history: Vec<String>,
    history_index: Option<usize>,
    draft_before_history: String,
    project_ctx: ProjectContext,
    suggestions: Vec<CompletionItem>,
    selected_suggestion: usize,
    suggestions_dismissed: bool,
    suggestion_navigated: bool,
    pub font_size: f32,
    pub theme: Theme,
}

impl EventEmitter<CommandInputEvent> for CommandInput {}

impl Focusable for CommandInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CommandInput {
    pub fn new(initial_cwd: &str, font_size: f32, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: SharedString::from("Enter a command..."),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_bounds: None,
            last_line_height: px((font_size * 1.45).ceil()),
            is_selecting: false,
            history: load_shell_history(MAX_HISTORY),
            history_index: None,
            draft_before_history: String::new(),
            project_ctx: ProjectContext::load(initial_cwd),
            suggestions: Vec::new(),
            selected_suggestion: 0,
            suggestions_dismissed: false,
            suggestion_navigated: false,
            font_size,
            theme,
        }
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        self.font_size = font_size;
    }

    pub fn set_cwd(&mut self, cwd: &str) {
        if cwd != self.project_ctx.cwd {
            self.project_ctx = ProjectContext::load(cwd);
            self.refresh_suggestions();
        }
    }

    pub fn current_content(&self) -> String {
        self.content.clone()
    }

    pub fn set_content(&mut self, text: &str, window: Option<&Window>, cx: &mut Context<Self>) {
        self.content = text.to_string();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.history_index = None;
        self.suggestions_dismissed = false;
        self.selected_suggestion = 0;
        self.suggestion_navigated = false;
        self.refresh_suggestions();
        if let Some(win) = window {
            win.notify_text_input_changed(&self.focus_handle);
        }
        cx.notify();
    }

    fn has_visible_suggestions(&self) -> bool {
        !self.suggestions_dismissed && !self.suggestions.is_empty() && !self.content.is_empty()
    }

    fn refresh_suggestions(&mut self) {
        if self.content.is_empty() || self.content.contains('\n') {
            self.suggestions.clear();
            self.selected_suggestion = 0;
            self.suggestion_navigated = false;
            return;
        }
        self.suggestions = suggest(&self.content, &self.project_ctx, &self.history, MAX_SUGGESTIONS);
        if self.selected_suggestion >= self.suggestions.len() {
            self.selected_suggestion = 0;
        }
    }

    fn active_ghost_suffix(&self) -> Option<&str> {
        if self.suggestions_dismissed
            || self.content.is_empty()
            || self.content.contains('\n')
            || !self.selected_range.is_empty()
            || self.cursor_offset() != self.content.len()
        {
            return None;
        }
        let item = self.suggestions.get(self.selected_suggestion)?;
        ghost_suffix(&self.content, item)
    }

    fn apply_suggestion_index(&mut self, idx: usize, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.suggestions.get(idx).cloned() else {
            return false;
        };
        self.content = item.full_command;
        let cursor = self.content.len().saturating_sub(item.cursor_back);
        self.selected_range = cursor..cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.history_index = None;
        self.suggestions_dismissed = false;
        self.selected_suggestion = 0;
        self.suggestion_navigated = false;
        self.refresh_suggestions();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
        true
    }

    fn accept_suggestion(
        &mut self,
        _: &AcceptSuggestion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_visible_suggestions() {
            self.apply_suggestion_index(self.selected_suggestion, window, cx);
        }
    }

    fn next_suggestion(
        &mut self,
        _: &NextSuggestion,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.suggestions.is_empty() {
            self.suggestions_dismissed = false;
            self.suggestion_navigated = true;
            self.selected_suggestion = (self.selected_suggestion + 1) % self.suggestions.len();
            cx.notify();
        }
    }

    fn prev_suggestion(
        &mut self,
        _: &PrevSuggestion,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.suggestions.is_empty() {
            self.suggestions_dismissed = false;
            self.suggestion_navigated = true;
            self.selected_suggestion =
                (self.selected_suggestion + self.suggestions.len() - 1) % self.suggestions.len();
            cx.notify();
        }
    }

    fn dismiss_suggestions(
        &mut self,
        _: &DismissSuggestions,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.suggestions.is_empty() && !self.suggestions_dismissed {
            self.suggestions_dismissed = true;
            self.suggestion_navigated = false;
            cx.notify();
        }
    }

    fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content.clear();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.history_index = None;
        self.draft_before_history.clear();
        self.suggestions.clear();
        self.selected_suggestion = 0;
        self.suggestions_dismissed = false;
        self.suggestion_navigated = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn push_history(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.last().is_some_and(|last| last == trimmed) {
            return;
        }
        self.history.push(trimmed.to_string());
        if self.history.len() > MAX_HISTORY {
            let excess = self.history.len() - MAX_HISTORY;
            self.history.drain(0..excess);
        }
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.suggestion_navigated && self.has_visible_suggestions() {
            self.apply_suggestion_index(self.selected_suggestion, window, cx);
            return;
        }
        let cmd = self.content.clone();
        self.push_history(&cmd);
        self.reset(window, cx);
        cx.emit(CommandInputEvent::Submit(cmd));
    }

    fn insert_newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn interrupt(&mut self, _: &Interrupt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.content.is_empty() {
            self.reset(window, cx);
        } else {
            cx.emit(CommandInputEvent::Interrupt);
        }
    }

    fn clear_action(&mut self, _: &Clear, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(CommandInputEvent::Clear);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(previous_grapheme(&self.content, self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx);
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        // Smart Right arrow: accept inline ghost suggestion when cursor is at the end.
        if self.selected_range.is_empty()
            && self.cursor_offset() == self.content.len()
            && self.active_ghost_suffix().is_some()
        {
            self.apply_suggestion_index(self.selected_suggestion, window, cx);
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(next_grapheme(&self.content, self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx);
        }
    }

    fn word_left(&mut self, _: &WordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(previous_word_boundary(&self.content, self.cursor_offset()), window, cx);
    }

    fn word_right(&mut self, _: &WordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(next_word_boundary(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_grapheme(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_grapheme(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(previous_word_boundary(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(next_word_boundary(&self.content, self.cursor_offset()), window, cx);
    }

    fn select_to_line_start(
        &mut self,
        _: &SelectToLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = line_start_offset(&self.content, self.cursor_offset());
        self.select_to(pos, window, cx);
    }

    fn select_to_line_end(
        &mut self,
        _: &SelectToLineEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = line_end_offset(&self.content, self.cursor_offset());
        self.select_to(pos, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.line_above_offset(self.cursor_offset()).unwrap_or(0);
        self.select_to(target, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .line_below_offset(self.cursor_offset())
            .unwrap_or(self.content.len());
        self.select_to(target, window, cx);
    }

    fn select_to_start(&mut self, _: &SelectToStart, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_to_end(&mut self, _: &SelectToEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let pos = line_start_offset(&self.content, self.cursor_offset());
        self.move_to(pos, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let pos = line_end_offset(&self.content, self.cursor_offset());
        self.move_to(pos, window, cx);
    }

    fn move_to_start(&mut self, _: &MoveToStart, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn move_to_end(&mut self, _: &MoveToEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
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

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.line_above_offset(self.cursor_offset()) {
            self.move_to(target, window, cx);
        } else if self.has_visible_suggestions() {
            self.suggestion_navigated = true;
            self.selected_suggestion =
                (self.selected_suggestion + self.suggestions.len() - 1) % self.suggestions.len();
            cx.notify();
        } else if self.content.is_empty() || self.history_index.is_some() {
            self.history_prev(window, cx);
        }
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.line_below_offset(self.cursor_offset()) {
            self.move_to(target, window, cx);
        } else if self.has_visible_suggestions() {
            self.suggestion_navigated = true;
            self.selected_suggestion = (self.selected_suggestion + 1) % self.suggestions.len();
            cx.notify();
        } else if self.history_index.is_some() {
            self.history_next(window, cx);
        }
    }

    fn history_prev(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.history.is_empty() {
            return;
        }
        let next_idx = match self.history_index {
            None => {
                self.draft_before_history = self.content.clone();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.history_index = Some(next_idx);
        self.content = self.history[next_idx].clone();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.suggestions_dismissed = false;
        self.suggestion_navigated = false;
        self.refresh_suggestions();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn history_next(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(idx) = self.history_index else {
            return;
        };
        if idx + 1 >= self.history.len() {
            self.history_index = None;
            self.content = std::mem::take(&mut self.draft_before_history);
        } else {
            let next_idx = idx + 1;
            self.history_index = Some(next_idx);
            self.content = self.history[next_idx].clone();
        }
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.suggestions_dismissed = false;
        self.suggestion_navigated = false;
        self.refresh_suggestions();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = previous_grapheme(&self.content, self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = next_grapheme(&self.content, self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let prev = previous_word_boundary(&self.content, self.cursor_offset());
            if prev == self.cursor_offset() {
                return;
            }
            self.select_to(prev, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_to_line_start(
        &mut self,
        _: &DeleteToLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_range.is_empty() {
            let start = line_start_offset(&self.content, self.cursor_offset());
            if start == self.cursor_offset() {
                return;
            }
            self.select_to(start, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace("\r\n", "\n"), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.is_selecting = true;
        let offset = self.index_for_mouse_position(event.position);
        if event.click_count >= 2 {
            let start = previous_word_boundary(&self.content, offset);
            let end = next_word_boundary(&self.content, offset);
            self.selected_range = start..end;
            self.selection_reversed = false;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        } else if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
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
        let line_idx = row.min(self.last_lines.len() - 1);
        let line = &self.last_lines[line_idx];
        let local_x = (position.x - bounds.left()).max(px(0.0));
        let rel = line.shaped.closest_index_for_x(local_x).min(line.text.len());
        (line.byte_start + rel).min(self.content.len())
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
        let mut utf16 = 0;
        let mut utf8 = 0;
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn line_runs(
        &self,
        line_text: &str,
        byte_start: usize,
        base_font: &Font,
        is_placeholder: bool,
    ) -> Vec<TextRun> {
        if line_text.is_empty() {
            return Vec::new();
        }
        if is_placeholder {
            return vec![TextRun {
                len: line_text.len(),
                font: base_font.clone(),
                color: self.theme.text_muted.into(),
                ..Default::default()
            }];
        }

        let tokens = highlight_shell_line(line_text, &self.theme);
        let mut runs = Vec::with_capacity(tokens.len());
        let mut pos = 0usize;
        for (len, color) in tokens {
            let token_start = byte_start + pos;
            let token_end = token_start + len;
            pos += len;

            if let Some(marked) = &self.marked_range
                && marked.start < token_end
                && marked.end > token_start
            {
                let m_start = marked.start.max(token_start);
                let m_end = marked.end.min(token_end);
                if m_start > token_start {
                    runs.push(TextRun {
                        len: m_start - token_start,
                        font: base_font.clone(),
                        color,
                        ..Default::default()
                    });
                }
                runs.push(TextRun {
                    len: m_end - m_start,
                    font: base_font.clone(),
                    color,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..Default::default()
                });
                if m_end < token_end {
                    runs.push(TextRun {
                        len: token_end - m_end,
                        font: base_font.clone(),
                        color,
                        ..Default::default()
                    });
                }
            } else {
                runs.push(TextRun {
                    len,
                    font: base_font.clone(),
                    color,
                    ..Default::default()
                });
            }
        }
        runs
    }

    fn point_for_offset(&self, offset: usize) -> Option<(usize, Pixels)> {
        let clamped = offset.min(self.content.len());
        for (row, line) in self.last_lines.iter().enumerate() {
            let line_end = line.byte_start + line.text.len();
            if clamped >= line.byte_start && clamped <= line_end {
                let rel = clamped - line.byte_start;
                return Some((row, line.shaped.x_for_index(rel)));
            }
        }
        self.last_lines.last().map(|last| {
            let row = self.last_lines.len() - 1;
            (row, last.shaped.x_for_index(last.text.len()))
        })
    }

    pub fn render_suggestion_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let focused = self.focus_handle.is_focused(window);
        if focused && !self.suggestions_dismissed && !self.suggestions.is_empty() {
            Some(self.render_suggestion_bar(cx).into_any_element())
        } else {
            None
        }
    }

    fn render_suggestion_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.suggestions.clone();
        let selected = self.selected_suggestion;

        let mut list = div()
            .flex()
            .flex_col()
            .w_full()
            .rounded(px(8.0))
            .bg(self.theme.bg_block)
            .border_1()
            .border_color(gpui::rgb(0x303746))
            .shadow_lg()
            .overflow_hidden();

        for (idx, item) in items.into_iter().enumerate() {
            let is_selected = idx == selected;
            let row_bg = if is_selected {
                gpui::rgb(0x242A36)
            } else {
                self.theme.bg_block
            };
            let stripe = if is_selected {
                self.theme.accent
            } else {
                self.theme.bg_block
            };
            let (badge_bg, badge_fg) = match item.kind {
                CompletionKind::Script | CompletionKind::Flag => {
                    (gpui::rgba(0x3B82F62E), gpui::rgb(0x93C5FD))
                }
                _ => (gpui::rgba(0xFFFFFF12), self.theme.text_secondary),
            };

            list = list.child(
                div()
                    .id(("suggest-row", idx as u64))
                    .flex()
                    .flex_row()
                    .items_center()
                    .w_full()
                    .h(px(27.0))
                    .bg(row_bg)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(gpui::rgb(0x242A36)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.apply_suggestion_index(idx, window, cx);
                            this.focus_handle.focus(window, cx);
                        }),
                    )
                    .child(div().w(px(2.5)).h_full().flex_shrink_0().bg(stripe))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .flex_1()
                            .min_w_0()
                            .px(px(9.0))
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
                                            .font_weight(if is_selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_size(px(12.0))
                                            .text_color(if is_selected {
                                                self.theme.text_primary
                                            } else {
                                                self.theme.text_secondary
                                            })
                                            .truncate()
                                            .child(item.label),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(badge_bg)
                                            .text_size(px(9.5))
                                            .text_color(badge_fg)
                                            .child(item.kind.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(mono_font_family())
                                    .text_size(px(11.0))
                                    .text_color(self.theme.text_muted)
                                    .truncate()
                                    .max_w(px(280.0))
                                    .child(item.description),
                            ),
                    ),
            );
        }

        list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .px(px(10.0))
                .py(px(4.0))
                .bg(gpui::rgb(0x151820))
                .border_t_1()
                .border_color(gpui::rgb(0x2B313E))
                .text_size(px(10.5))
                .text_color(self.theme.text_muted)
                .child("↑ / ↓ pick · Tab / → / ↵ accept · Esc hide"),
        )
    }
}

impl EntityInputHandler for CommandInput {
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
            "{}{}{}",
            &self.content[..range.start],
            new_text,
            &self.content[range.end..]
        );
        let new_cursor = range.start + new_text.len();
        self.selected_range = new_cursor..new_cursor;
        self.selection_reversed = false;
        self.marked_range = None;
        self.history_index = None;
        self.suggestions_dismissed = false;
        self.selected_suggestion = 0;
        self.suggestion_navigated = false;
        self.refresh_suggestions();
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
            "{}{}{}",
            &self.content[..range.start],
            new_text,
            &self.content[range.end..]
        );
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_len_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|sel| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + sel.start.min(inserted_len_utf16)
                        ..insertion_start_utf16 + sel.end.min(inserted_len_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        self.suggestions_dismissed = false;
        self.suggestion_navigated = false;
        self.refresh_suggestions();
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

struct InputElement {
    input: Entity<CommandInput>,
}

struct InputPrepaint {
    lines: Vec<ShapedInputLine>,
    selection_quads: Vec<PaintQuad>,
    cursor_quad: Option<PaintQuad>,
    line_height: Pixels,
    is_placeholder: bool,
}

impl Element for InputElement {
    type RequestLayoutState = ();
    type PrepaintState = InputPrepaint;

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
        let input = self.input.read(cx);
        let line_count = input.content.split('\n').count().clamp(1, 8);
        let line_height = px((input.font_size * 1.45).ceil());
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = (line_height * line_count as f32).into();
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
        let input = self.input.read(cx);
        let font_size = px(input.font_size);
        let line_height = px((input.font_size * 1.45).ceil());
        let base_font = font(mono_font_family());
        let is_placeholder = input.content.is_empty();
        let selected = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let sel_color: Hsla = input.theme.selection.into();
        let cursor_color: Hsla = input.theme.cursor.into();
        let ghost = input.active_ghost_suffix().map(ToString::to_string);

        let mut shaped_lines = Vec::new();
        if is_placeholder {
            let text = input.placeholder.clone();
            let runs = input.line_runs(&text, 0, &base_font, true);
            let shaped = window
                .text_system()
                .shape_line(text.clone(), font_size, &runs, None);
            shaped_lines.push(ShapedInputLine {
                byte_start: 0,
                text,
                shaped,
            });
        } else {
            let mut offset = 0usize;
            for raw_line in input.content.split('\n') {
                let text = SharedString::from(raw_line.to_string());
                let mut runs = input.line_runs(raw_line, offset, &base_font, false);
                let display_text = if let Some(suffix) = &ghost {
                    runs.push(TextRun {
                        len: suffix.len(),
                        font: base_font.clone(),
                        color: input.theme.text_muted.into(),
                        ..Default::default()
                    });
                    SharedString::from(format!("{raw_line}{suffix}"))
                } else {
                    text.clone()
                };
                let shaped = window
                    .text_system()
                    .shape_line(display_text, font_size, &runs, None);
                shaped_lines.push(ShapedInputLine {
                    byte_start: offset,
                    text,
                    shaped,
                });
                offset += raw_line.len() + 1;
            }
        }

        let mut selection_quads = Vec::new();
        let mut cursor_quad = None;

        if selected.is_empty() {
            let target = if is_placeholder { 0 } else { cursor };
            for (row, line) in shaped_lines.iter().enumerate() {
                let line_end = line.byte_start + line.text.len();
                if is_placeholder || (target >= line.byte_start && target <= line_end) {
                    let x = if is_placeholder {
                        px(0.0)
                    } else {
                        line.shaped.x_for_index(target - line.byte_start)
                    };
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
        } else if !is_placeholder {
            for (row, line) in shaped_lines.iter().enumerate() {
                let line_start = line.byte_start;
                let line_end = line_start + line.text.len();
                if selected.end <= line_start || selected.start > line_end {
                    continue;
                }
                let s = selected.start.max(line_start) - line_start;
                let e = selected.end.min(line_end) - line_start;
                let sx = line.shaped.x_for_index(s);
                let mut ex = line.shaped.x_for_index(e);
                if selected.end > line_end && ex == sx {
                    ex += px(6.0);
                }
                if ex > sx {
                    selection_quads.push(fill(
                        Bounds::new(
                            point(bounds.left() + sx, bounds.top() + line_height * row as f32),
                            size(ex - sx, line_height),
                        ),
                        sel_color,
                    ));
                }
            }
        }

        InputPrepaint {
            lines: shaped_lines,
            selection_quads,
            cursor_quad,
            line_height,
            is_placeholder,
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
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }

        let lh = prepaint.line_height;
        for (row, line) in prepaint.lines.iter().enumerate() {
            if !line.shaped.text.is_empty() {
                let _ = line.shaped.paint(
                    point(bounds.left(), bounds.top() + lh * row as f32),
                    lh,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor_quad.take()
        {
            window.paint_quad(cursor);
        }

        let stored_lines = if prepaint.is_placeholder {
            Vec::new()
        } else {
            std::mem::take(&mut prepaint.lines)
        };
        let lh = prepaint.line_height;
        self.input.update(cx, |input, _| {
            input.last_lines = stored_lines;
            input.last_bounds = Some(bounds);
            input.last_line_height = lh;
        });
    }
}

impl Render for CommandInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_start()
            .w_full()
            .py(px(2.0))
            .overflow_hidden()
            .key_context("CommandInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::accept_suggestion))
            .on_action(cx.listener(Self::next_suggestion))
            .on_action(cx.listener(Self::prev_suggestion))
            .on_action(cx.listener(Self::dismiss_suggestions))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_to_line_start))
            .on_action(cx.listener(Self::select_to_line_end))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_to_start))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::move_to_start))
            .on_action(cx.listener(Self::move_to_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::insert_newline))
            .on_action(cx.listener(Self::interrupt))
            .on_action(cx.listener(Self::clear_action))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(InputElement { input: cx.entity() }),
            )
    }
}

/// Pure shell line tokenizer returning `(byte_len, color)` spans covering the full line.
pub fn highlight_shell_line(line: &str, theme: &Theme) -> Vec<(usize, Hsla)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut expect_command = true;

    while i < bytes.len() {
        let b = bytes[i];

        if b.is_ascii_whitespace() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push((i - start, theme.text_primary.into()));
            continue;
        }

        if b == b'#' {
            out.push((bytes.len() - i, theme.syn_comment.into()));
            break;
        }

        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' && quote == b'"' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((i - start, theme.syn_string.into()));
            expect_command = false;
            continue;
        }

        if matches!(b, b'|' | b'&' | b';' | b'>' | b'<') {
            let start = i;
            let is_pipe_or_sep = matches!(b, b'|' | b';');
            i += 1;
            if i < bytes.len() && bytes[i] == b {
                i += 1;
            }
            let is_and = b == b'&' && i - start == 2;
            out.push((i - start, theme.syn_operator.into()));
            if is_pipe_or_sep || is_and {
                expect_command = true;
            }
            continue;
        }

        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'|' | b'&' | b';' | b'>' | b'<' | b'"' | b'\'')
        {
            i += 1;
        }
        let token = &line[start..i];
        let color: Hsla = if expect_command {
            expect_command = false;
            theme.syn_command.into()
        } else if token.starts_with('-') {
            theme.syn_flag.into()
        } else {
            theme.text_primary.into()
        };
        out.push((i - start, color));
    }

    out
}

pub fn parse_zsh_history(raw: &str, max_entries: usize) -> Vec<String> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let cmd = if let Some(rest) = line.strip_prefix(": ") {
            rest.split_once(';').map(|(_, c)| c).unwrap_or(line)
        } else {
            line
        };
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            continue;
        }
        if entries.last().is_some_and(|last: &String| last == trimmed) {
            continue;
        }
        entries.push(trimmed.to_string());
    }
    if entries.len() > max_entries {
        let excess = entries.len() - max_entries;
        entries.drain(0..excess);
    }
    entries
}

pub fn parse_bash_history(raw: &str, max_entries: usize) -> Vec<String> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#')
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        if entries.last().is_some_and(|last: &String| last == trimmed) {
            continue;
        }
        entries.push(trimmed.to_string());
    }
    if entries.len() > max_entries {
        let excess = entries.len() - max_entries;
        entries.drain(0..excess);
    }
    entries
}

pub fn parse_fish_history(raw: &str, max_entries: usize) -> Vec<String> {
    let mut entries = Vec::new();
    for line in raw.lines() {
        let Some(rest) = line.strip_prefix("- cmd: ") else {
            continue;
        };
        let mut cmd = String::with_capacity(rest.len());
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => cmd.push('\n'),
                    Some('\\') => cmd.push('\\'),
                    Some(other) => {
                        cmd.push('\\');
                        cmd.push(other);
                    }
                    None => cmd.push('\\'),
                }
            } else {
                cmd.push(ch);
            }
        }
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            continue;
        }
        if entries.last().is_some_and(|last: &String| last == trimmed) {
            continue;
        }
        entries.push(trimmed.to_string());
    }
    if entries.len() > max_entries {
        let excess = entries.len() - max_entries;
        entries.drain(0..excess);
    }
    entries
}

fn load_history_file(path: &PathBuf, parser: fn(&str, usize) -> Vec<String>, max_entries: usize) -> Option<Vec<String>> {
    let bytes = std::fs::read(path).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    let parsed = parser(&raw, max_entries);
    (!parsed.is_empty()).then_some(parsed)
}

fn load_shell_history(max_entries: usize) -> Vec<String> {
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            let ps_hist = PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("PowerShell")
                .join("PSReadLine")
                .join("ConsoleHost_history.txt");
            if let Some(entries) = load_history_file(&ps_hist, parse_bash_history, max_entries) {
                return entries;
            }
        }
        if let Some(home) = crate::platform::home_dir() {
            for (rel, parser) in [
                (".bash_history", parse_bash_history as fn(&str, usize) -> Vec<String>),
                (".zsh_history", parse_zsh_history),
            ] {
                if let Some(entries) = load_history_file(&home.join(rel), parser, max_entries) {
                    return entries;
                }
            }
        }
        Vec::new()
    }

    #[cfg(not(windows))]
    {
        let Some(home) = crate::platform::home_dir() else {
            return Vec::new();
        };
        let zsh = (home.join(".zsh_history"), parse_zsh_history as fn(&str, usize) -> Vec<String>);
        let bash = (home.join(".bash_history"), parse_bash_history as fn(&str, usize) -> Vec<String>);
        let fish = (
            home.join(".local").join("share").join("fish").join("fish_history"),
            parse_fish_history as fn(&str, usize) -> Vec<String>,
        );

        let shell = crate::shell_integration::default_shell();
        let ordered = match crate::shell_integration::detect_shell_kind(&shell) {
            crate::shell_integration::ShellKind::Bash => [bash, zsh, fish],
            crate::shell_integration::ShellKind::Fish => [fish, zsh, bash],
            _ => [zsh, bash, fish],
        };
        for (path, parser) in ordered {
            if let Some(entries) = load_history_file(&path, parser, max_entries) {
                return entries;
            }
        }
        Vec::new()
    }
}

pub(crate) fn previous_grapheme(s: &str, offset: usize) -> usize {
    s.grapheme_indices(true)
        .rev()
        .find_map(|(idx, _)| (idx < offset).then_some(idx))
        .unwrap_or(0)
}

pub(crate) fn next_grapheme(s: &str, offset: usize) -> usize {
    s.grapheme_indices(true)
        .find_map(|(idx, _)| (idx > offset).then_some(idx))
        .unwrap_or(s.len())
}

pub fn previous_word_boundary(s: &str, offset: usize) -> usize {
    let mut i = offset.min(s.len());
    let before = &s[..i];
    let mut seen_word = false;
    for (idx, ch) in before.char_indices().rev() {
        let is_word = ch.is_alphanumeric() || ch == '_' || ch == '-';
        if !seen_word {
            if is_word {
                seen_word = true;
            }
            i = idx;
        } else if is_word {
            i = idx;
        } else {
            break;
        }
    }
    i
}

pub fn next_word_boundary(s: &str, offset: usize) -> usize {
    let start = offset.min(s.len());
    let after = &s[start..];
    let mut seen_word = false;
    for (idx, ch) in after.char_indices() {
        let is_word = ch.is_alphanumeric() || ch == '_' || ch == '-';
        if !seen_word {
            if is_word {
                seen_word = true;
            }
        } else if !is_word {
            return start + idx;
        }
    }
    s.len()
}

pub(crate) fn line_start_offset(s: &str, offset: usize) -> usize {
    s[..offset.min(s.len())]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0)
}

pub(crate) fn line_end_offset(s: &str, offset: usize) -> usize {
    let start = offset.min(s.len());
    s[start..]
        .find('\n')
        .map(|i| start + i)
        .unwrap_or(s.len())
}

pub(crate) fn advance_chars(s: &str, line_start: usize, line_end: usize, col: usize) -> usize {
    s[line_start..line_end]
        .char_indices()
        .nth(col)
        .map(|(i, _)| line_start + i)
        .unwrap_or(line_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zsh_extended_and_plain_history() {
        let raw = "\
: 1700000001:0;git status
: 1700000002:0;git status
echo hi
: 1700000003:0;ls -la
";
        assert_eq!(
            parse_zsh_history(raw, 10),
            vec!["git status", "echo hi", "ls -la"]
        );
        assert_eq!(parse_zsh_history(raw, 2), vec!["echo hi", "ls -la"]);
    }

    #[test]
    fn parses_bash_history_skipping_timestamps() {
        let raw = "\
#1700000001
git status
#1700000002
git status
#1700000003
echo hi
# not a timestamp
";
        assert_eq!(
            parse_bash_history(raw, 10),
            vec!["git status", "echo hi", "# not a timestamp"]
        );
        assert_eq!(
            parse_bash_history(raw, 2),
            vec!["echo hi", "# not a timestamp"]
        );
    }

    #[test]
    fn parses_fish_history_entries() {
        let raw = "\
- cmd: git status
  when: 1700000001
- cmd: git status
  when: 1700000002
- cmd: printf 'a\\\\nb'\\necho done
  when: 1700000003
";
        assert_eq!(
            parse_fish_history(raw, 10),
            vec!["git status", "printf 'a\\nb'\necho done"]
        );
    }

    #[test]
    fn highlights_shell_tokens_covering_full_line() {
        let theme = Theme::default();
        let line = "git commit -m \"init\" && echo ok # comment";
        let spans = highlight_shell_line(line, &theme);
        let total_len: usize = spans.iter().map(|(l, _)| *l).sum();
        assert_eq!(total_len, line.len());
        assert_eq!(spans[0].1, Hsla::from(theme.syn_command));
        assert_eq!(spans.last().unwrap().1, Hsla::from(theme.syn_comment));
    }

    #[test]
    fn word_boundaries_navigate_tokens() {
        let s = "git commit --amend";
        assert_eq!(previous_word_boundary(s, s.len()), 11);
        assert_eq!(previous_word_boundary(s, 11), 4);
        assert_eq!(next_word_boundary(s, 0), 3);
        assert_eq!(next_word_boundary(s, 4), 10);
    }
}
