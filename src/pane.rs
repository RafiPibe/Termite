//! Single terminal pane view combining Blocks mode, raw GPU Classic/Alt-Screen mode,
//! automatic focus handoff, and the multi-line CommandInput editor.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TermPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, Font, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, Render, ScrollEvent, ScrollHandle, ShapedLine,
    SharedString, StrikethroughStyle, Style, Task, TextAlign, TextRun, UnderlineStyle, Window,
    anchored, canvas, deferred, div, fill, font, point, prelude::*, px, relative, size, svg,
};
use parking_lot::Mutex;

use crate::assets::{
    CHECK_SVG, CHEVRON_DOWN_SVG, CHEVRON_RIGHT_SVG, COPY_SVG, PLAY_SVG, TERMINAL_SVG,
};
use crate::completions::ProjectContext;
use crate::config::Osc52Policy;
use crate::input_editor::{CommandInput, CommandInputEvent, SharedHistory};
use crate::text_buffer::{next_word_boundary, previous_word_boundary};
use crate::key_encoding::{encode_keystroke, encode_mouse_event};
use crate::platform::shortcuts;
use crate::session::{MAX_SAVED_BLOCKS_PER_PANE, MAX_SAVED_LINES_PER_BLOCK, SavedBlock, SavedPane};
use crate::terminal_canvas::{CanvasMetrics, CanvasRowCache, TerminalCanvas, measure_cell_metrics};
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
    Osc52Blocked,
    OpenFile(PathBuf),
    Notice(String),
}

#[derive(Clone, Debug)]
pub struct PaneConfig {
    pub mode: PaneViewMode,
    pub shell_override: Option<String>,
    pub osc52_policy: Osc52Policy,
    pub font_size: f32,
    pub theme: Theme,
}

#[derive(Clone, Debug)]
struct BlockContextMenu {
    block_id: u64,
    position: Point<Pixels>,
    collapsed: bool,
    has_command: bool,
    has_output: bool,
}

#[derive(Clone, Copy, Debug)]
struct BlockSelection {
    block_id: u64,
    anchor: usize,
    head: usize,
}

impl BlockSelection {
    fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

const BLOCK_WINDOW_STEP: usize = 40;
const MAX_BLOCK_LINE_SHAPE_CACHE: usize = 4_096;

pub(crate) struct CachedBlockLine {
    pub(crate) byte_start: usize,
    pub(crate) text: SharedString,
    pub(crate) runs: Vec<TextRun>,
    pub(crate) line_hash: u64,
}

pub(crate) struct CachedBlockText {
    pub(crate) font_bits: u32,
    pub(crate) theme_epoch: u64,
    pub(crate) full_text: SharedString,
    pub(crate) lines: Vec<CachedBlockLine>,
    pub(crate) line_ranges: Arc<[(usize, usize)]>,
}

struct BlockLineShapeCache {
    font_bits: u32,
    theme_epoch: u64,
    entries: HashMap<u64, ShapedLine>,
}

impl BlockLineShapeCache {
    fn new() -> Self {
        Self {
            font_bits: 0,
            theme_epoch: 0,
            entries: HashMap::new(),
        }
    }

    fn invalidate(&mut self) {
        self.entries.clear();
    }

    fn ensure_params(&mut self, font_bits: u32, theme_epoch: u64) {
        if self.font_bits != font_bits
            || self.theme_epoch != theme_epoch
            || self.entries.len() > MAX_BLOCK_LINE_SHAPE_CACHE
        {
            self.entries.clear();
            self.font_bits = font_bits;
            self.theme_epoch = theme_epoch;
        }
    }

    fn get(&self, hash: u64) -> Option<ShapedLine> {
        self.entries.get(&hash).cloned()
    }

    fn insert(&mut self, hash: u64, shaped: ShapedLine) {
        if self.entries.len() >= MAX_BLOCK_LINE_SHAPE_CACHE {
            self.entries.clear();
        }
        self.entries.insert(hash, shaped);
    }
}

struct BlockLayoutState {
    full_text: SharedString,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    line_count: usize,
    visible_shaped: Vec<(usize, usize, usize, Option<ShapedLine>)>,
    line_ranges: Arc<[(usize, usize)]>,
}

impl BlockLayoutState {
    fn new(full_text: SharedString, line_ranges: Arc<[(usize, usize)]>, line_height: Pixels) -> Self {
        let line_count = line_ranges.len();
        Self {
            full_text,
            bounds: Bounds::default(),
            line_height,
            line_count,
            visible_shaped: Vec::new(),
            line_ranges,
        }
    }

    fn index_for_position(&self, pos: Point<Pixels>) -> usize {
        if self.line_count == 0 || f32::from(self.line_height) <= 0.0 {
            return 0;
        }
        let rel_y = f32::from(pos.y - self.bounds.top());
        if rel_y < 0.0 {
            return 0;
        }
        let row = (rel_y / f32::from(self.line_height)).floor() as usize;
        if row >= self.line_count {
            return self.full_text.len();
        }
        if let Ok(idx) = self.visible_shaped.binary_search_by_key(&row, |e| e.0) {
            let (_, byte_start, byte_len, ref shaped_opt) = self.visible_shaped[idx];
            if let Some(shaped) = shaped_opt {
                let rel_x = (pos.x - self.bounds.left()).max(px(0.0));
                return (byte_start + shaped.closest_index_for_x(rel_x).min(byte_len))
                    .min(self.full_text.len());
            }
            return byte_start.min(self.full_text.len());
        }
        self.line_ranges
            .get(row)
            .map(|&(s, _)| s)
            .unwrap_or(self.full_text.len())
            .min(self.full_text.len())
    }
}

pub(crate) fn compute_visible_row_range(
    bounds_top: f32,
    bounds_bottom: f32,
    mask_top: f32,
    mask_bottom: f32,
    line_height: f32,
    line_count: usize,
) -> Option<Range<usize>> {
    if line_count == 0 || line_height <= 0.0 || bounds_bottom <= mask_top || bounds_top >= mask_bottom {
        return None;
    }
    let first = (((mask_top - bounds_top) / line_height).floor() as isize - 1).max(0) as usize;
    let last = (((mask_bottom - bounds_top) / line_height).ceil() as isize + 1).max(0) as usize;
    let start = first.min(line_count);
    let end = last.min(line_count);
    (start < end).then_some(start..end)
}

type BlocksFindCache = (String, u64, Vec<(u64, Range<usize>)>);
type ClassicFindCache = (String, usize, usize, usize, usize, Vec<(i32, usize, usize)>);
type RunningBlockTextCache = (Arc<[StyledLine]>, u32, u64, Arc<CachedBlockText>);

struct BlockOutputElement {
    cached: Arc<CachedBlockText>,
    font_size: Pixels,
    line_height: Pixels,
    theme_epoch: u64,
    find_matches: Vec<(Range<usize>, bool)>,
    selection: Option<(Range<usize>, Hsla)>,
    shape_cache: Arc<Mutex<BlockLineShapeCache>>,
    layout_out: Arc<Mutex<BlockLayoutState>>,
}

struct BlockOutputPrepaint {
    lines: Vec<(Pixels, ShapedLine)>,
    quads: Vec<PaintQuad>,
    line_height: Pixels,
}

impl Element for BlockOutputElement {
    type RequestLayoutState = ();
    type PrepaintState = BlockOutputPrepaint;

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
        let line_count = self.cached.lines.len().max(1);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = (self.line_height * line_count as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let mask = window.content_mask().bounds;
        let line_height_f = f32::from(self.line_height);
        let Some(vis_range) = compute_visible_row_range(
            f32::from(bounds.top()),
            f32::from(bounds.bottom()),
            f32::from(mask.top()),
            f32::from(mask.bottom()),
            line_height_f,
            self.cached.lines.len(),
        ) else {
            let mut layout = self.layout_out.lock();
            layout.bounds = bounds;
            layout.line_height = self.line_height;
            layout.visible_shaped.clear();
            return BlockOutputPrepaint {
                lines: Vec::new(),
                quads: Vec::new(),
                line_height: self.line_height,
            };
        };

        let font_bits = f32::from(self.font_size).to_bits();
        let vis_count = vis_range.end - vis_range.start;
        let mut shaped_lines = Vec::with_capacity(vis_count);
        let mut visible_shaped = Vec::with_capacity(vis_count);
        let mut quads = Vec::new();
        let mut newly_shaped = Vec::new();

        let match_bg: Hsla = gpui::rgba(0xF59E0B44).into();
        let active_match_bg: Hsla = gpui::rgba(0xF59E0B99).into();
        let first_byte = self.cached.lines[vis_range.start].byte_start;
        let mut match_cursor = self
            .find_matches
            .partition_point(|(r, _)| r.end <= first_byte);

        {
            let mut cache = self.shape_cache.lock();
            cache.ensure_params(font_bits, self.theme_epoch);
            for row in vis_range {
                let line = &self.cached.lines[row];
                let line_start = line.byte_start;
                let line_len = line.text.len();
                let line_end = line_start + line_len;
                let y = bounds.top() + self.line_height * row as f32;

                let shaped_opt = if line.text.is_empty() {
                    None
                } else if let Some(hit) = cache.get(line.line_hash) {
                    Some(hit)
                } else {
                    let shaped = window.text_system().shape_line(
                        line.text.clone(),
                        self.font_size,
                        &line.runs,
                        None,
                    );
                    newly_shaped.push((line.line_hash, shaped.clone()));
                    Some(shaped)
                };

                while match_cursor < self.find_matches.len()
                    && self.find_matches[match_cursor].0.end <= line_start
                {
                    match_cursor += 1;
                }
                let mut m_idx = match_cursor;
                while m_idx < self.find_matches.len() {
                    let (ref m_range, is_active) = self.find_matches[m_idx];
                    if m_range.start >= line_end {
                        break;
                    }
                    if let Some(ref shaped) = shaped_opt {
                        let s = m_range.start.saturating_sub(line_start).min(line_len);
                        let e = (m_range.end - line_start).min(line_len);
                        if e > s {
                            let x1 = shaped.x_for_index(s);
                            let x2 = shaped.x_for_index(e);
                            if x2 > x1 {
                                quads.push(fill(
                                    Bounds::new(
                                        point(bounds.left() + x1, y),
                                        size(x2 - x1, self.line_height),
                                    ),
                                    if is_active { active_match_bg } else { match_bg },
                                ));
                            }
                        }
                    }
                    m_idx += 1;
                }

                if let Some((ref sel_range, sel_color)) = self.selection
                    && sel_range.end > line_start
                    && sel_range.start <= line_end
                {
                    let (x1, mut x2) = if let Some(ref shaped) = shaped_opt {
                        let s = sel_range.start.saturating_sub(line_start).min(line_len);
                        let e = (sel_range.end - line_start).min(line_len);
                        (shaped.x_for_index(s), shaped.x_for_index(e))
                    } else {
                        (px(0.0), px(0.0))
                    };
                    if sel_range.end > line_end {
                        x2 += px(6.0);
                    }
                    if x2 > x1 {
                        quads.push(fill(
                            Bounds::new(
                                point(bounds.left() + x1, y),
                                size(x2 - x1, self.line_height),
                            ),
                            sel_color,
                        ));
                    }
                }

                if let Some(ref shaped) = shaped_opt {
                    shaped_lines.push((y, shaped.clone()));
                }
                visible_shaped.push((row, line_start, line_len, shaped_opt));
            }
            for (h, s) in newly_shaped {
                cache.insert(h, s);
            }
        }

        {
            let mut layout = self.layout_out.lock();
            layout.bounds = bounds;
            layout.line_height = self.line_height;
            layout.visible_shaped = visible_shaped;
        }

        BlockOutputPrepaint {
            lines: shaped_lines,
            quads,
            line_height: self.line_height,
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
        let line_height = prepaint.line_height;
        // Paint ANSI run backgrounds first so selection/find highlights layer cleanly on top.
        for (y, line) in &prepaint.lines {
            let _ = line.paint_background(
                point(bounds.left(), *y),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        for (y, line) in prepaint.lines.drain(..) {
            let _ = line.paint(
                point(bounds.left(), y),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

pub struct TerminalPane {
    pub id: u64,
    pub engine: Option<Arc<TerminalEngine>>,
    is_deferred: bool,
    deferred_blocks: Vec<CommandBlock>,
    spawn_error: Option<String>,
    _wakeup_task: Option<Task<()>>,
    live_refresh_scheduled: bool,
    ctx_refresh_seq: u64,
    pub input: Entity<CommandInput>,
    raw_focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    pub mode: PaneViewMode,
    auto_classic_fallback: bool,
    shell_override: Option<String>,
    osc52_policy: Osc52Policy,
    pub theme: Theme,
    theme_epoch: u64,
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
    branch_picker_query: String,
    branch_picker_selected: usize,
    branch_picker_focus: FocusHandle,
    copied_badge: Option<(u64, &'static str)>,
    busy_notice: Option<String>,
    busy_notice_seq: u64,
    block_context_menu: Option<BlockContextMenu>,
    block_text_cache: HashMap<u64, Arc<CachedBlockText>>,
    running_block_text_cache: Option<RunningBlockTextCache>,
    block_line_shape_cache: Arc<Mutex<BlockLineShapeCache>>,
    block_layouts: HashMap<u64, Arc<Mutex<BlockLayoutState>>>,
    visible_block_window: usize,
    block_selection: Option<BlockSelection>,
    is_selecting_block: bool,
    canvas_metrics: Arc<Mutex<Option<CanvasMetrics>>>,
    canvas_row_cache: Arc<Mutex<CanvasRowCache>>,
    raw_selecting: bool,
    last_mouse_cell: Option<(usize, usize)>,
    find_open: bool,
    find_query: String,
    find_focus: FocusHandle,
    find_match_idx: usize,
    cached_blocks_find: Option<BlocksFindCache>,
    cached_classic_find: Option<ClassicFindCache>,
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
    pub fn new_with_config(
        id: u64,
        cwd: Option<&Path>,
        restored_blocks: Vec<CommandBlock>,
        history: SharedHistory,
        config: PaneConfig,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build_pane(id, cwd, restored_blocks, history, config, false, cx)
    }

    pub fn new_deferred(
        id: u64,
        cwd: Option<&Path>,
        restored_blocks: Vec<CommandBlock>,
        history: SharedHistory,
        config: PaneConfig,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build_pane(id, cwd, restored_blocks, history, config, true, cx)
    }

    fn build_pane(
        id: u64,
        cwd: Option<&Path>,
        restored_blocks: Vec<CommandBlock>,
        history: SharedHistory,
        config: PaneConfig,
        deferred: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let PaneConfig {
            mode,
            shell_override,
            osc52_policy,
            font_size,
            theme,
        } = config;
        let valid_cwd = cwd.filter(|p| p.is_dir());
        let has_restored = !restored_blocks.is_empty();
        let fallback_cwd = valid_cwd
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                crate::shell_integration::default_cwd()
                    .to_string_lossy()
                    .into_owned()
            });
        let (engine, spawn_error, deferred_blocks, initial_epoch, initial_cwd, supports_integration) =
            if deferred {
                (None, None, restored_blocks, 0, fallback_cwd, true)
            } else {
                match TerminalEngine::spawn_with_shell(
                    valid_cwd,
                    shell_override.as_deref(),
                    100,
                    30,
                ) {
                    Ok(eng) => {
                        let eng = Arc::new(eng);
                        eng.restore_blocks(restored_blocks);
                        let (epoch, supports) = {
                            let st = eng.state.lock();
                            (st.block_epoch, st.supports_integration)
                        };
                        let cwd_str = eng.cwd();
                        (Some(eng), None, Vec::new(), epoch, cwd_str, supports)
                    }
                    Err(err) => (
                        None,
                        Some(format!("{err:#}")),
                        restored_blocks,
                        0,
                        fallback_cwd,
                        true,
                    ),
                }
            };
        let (effective_mode, auto_classic_fallback) = if !supports_integration {
            (PaneViewMode::Classic, true)
        } else {
            (mode, false)
        };
        if let Some(eng) = &engine {
            eng.set_capture_blocks(effective_mode == PaneViewMode::Blocks);
        }

        let input = cx.new(|cx| CommandInput::new(&initial_cwd, history, font_size, theme, cx));
        cx.subscribe(&input, |this, _input, event: &CommandInputEvent, cx| {
            let Some(engine) = this.engine.clone() else {
                return;
            };
            match event {
                CommandInputEvent::Submit(cmd) => {
                    engine.submit_command(cmd);
                    this.scroll_handle.scroll_to_bottom();
                    cx.notify();
                }
                CommandInputEvent::Clear => {
                    engine.clear_blocks();
                    this.block_text_cache.clear();
                    this.running_block_text_cache = None;
                    this.block_layouts.clear();
                    this.cached_blocks_find = None;
                    this.cached_classic_find = None;
                    this.block_selection = None;
                    this.visible_block_window = BLOCK_WINDOW_STEP;
                    cx.notify();
                }
                CommandInputEvent::Interrupt => {
                    engine.write_bytes(&[0x03]);
                }
                CommandInputEvent::Eof => {
                    engine.write_bytes(&[0x04]);
                }
            }
        })
        .detach();

        let scroll_handle = ScrollHandle::new();
        if has_restored {
            scroll_handle.scroll_to_bottom();
        }

        let mut pane = Self {
            id,
            engine: engine.clone(),
            is_deferred: deferred,
            deferred_blocks,
            spawn_error,
            _wakeup_task: None,
            live_refresh_scheduled: false,
            ctx_refresh_seq: 0,
            input,
            raw_focus_handle: cx.focus_handle(),
            scroll_handle,
            mode: effective_mode,
            auto_classic_fallback,
            shell_override,
            osc52_policy,
            theme,
            theme_epoch: 0,
            font_size,
            is_active: false,
            pending_focus: None,
            last_running: false,
            last_alt_screen: false,
            last_block_epoch: initial_epoch,
            cached_cwd: initial_cwd.clone(),
            cached_git_branch: None,
            cached_branches: Vec::new(),
            branch_picker_open: false,
            branch_picker_query: String::new(),
            branch_picker_selected: 0,
            branch_picker_focus: cx.focus_handle(),
            copied_badge: None,
            busy_notice: None,
            busy_notice_seq: 0,
            block_context_menu: None,
            block_text_cache: HashMap::new(),
            running_block_text_cache: None,
            block_line_shape_cache: Arc::new(Mutex::new(BlockLineShapeCache::new())),
            block_layouts: HashMap::new(),
            visible_block_window: BLOCK_WINDOW_STEP,
            block_selection: None,
            is_selecting_block: false,
            canvas_metrics: Arc::new(Mutex::new(None)),
            canvas_row_cache: Arc::new(Mutex::new(CanvasRowCache::new())),
            raw_selecting: false,
            last_mouse_cell: None,
            find_open: false,
            find_query: String::new(),
            find_focus: cx.focus_handle(),
            find_match_idx: 0,
            cached_blocks_find: None,
            cached_classic_find: None,
            scroll_remainder_px: 0.0,
        };
        if let Some(eng) = &engine {
            pane.start_wakeup_task(eng, cx);
            pane.schedule_context_refresh(initial_cwd, cx);
        }
        pane
    }

    fn schedule_context_refresh(&mut self, cwd: String, cx: &mut Context<Self>) {
        self.ctx_refresh_seq += 1;
        let seq = self.ctx_refresh_seq;
        let cwd_bg = cwd.clone();
        cx.spawn(async move |this, cx| {
            let (branch, ctx) = cx
                .background_executor()
                .spawn(async move { (read_git_branch(&cwd_bg), ProjectContext::load(&cwd_bg)) })
                .await;
            let _ = this.update(cx, |pane, cx| {
                if pane.ctx_refresh_seq != seq || pane.cached_cwd != cwd {
                    return;
                }
                pane.cached_git_branch = branch;
                pane.cached_branches = ctx.git_branches.clone();
                pane.input
                    .update(cx, |input, cx| input.set_project_context(ctx, cx));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ensure_spawned(&mut self, cx: &mut Context<Self>) {
        if !self.is_deferred || self.engine.is_some() || self.spawn_error.is_some() {
            return;
        }
        self.is_deferred = false;
        let cwd_path = (!self.cached_cwd.is_empty()).then(|| Path::new(&self.cached_cwd));
        let valid_cwd = cwd_path.filter(|p| p.is_dir());
        let restored = std::mem::take(&mut self.deferred_blocks);
        match TerminalEngine::spawn_with_shell(valid_cwd, self.shell_override.as_deref(), 100, 30) {
            Ok(eng) => {
                let eng = Arc::new(eng);
                eng.restore_blocks(restored);
                let (epoch, supports) = {
                    let st = eng.state.lock();
                    (st.block_epoch, st.supports_integration)
                };
                let cwd = eng.cwd();
                if !supports {
                    self.mode = PaneViewMode::Classic;
                    self.auto_classic_fallback = true;
                }
                eng.set_capture_blocks(self.mode == PaneViewMode::Blocks);
                self.cached_cwd = cwd.clone();
                self.last_block_epoch = epoch;
                self.last_running = false;
                self.last_alt_screen = false;
                self.spawn_error = None;
                self.input.update(cx, |input, cx| input.set_cwd(&cwd, cx));
                self.start_wakeup_task(&eng, cx);
                self.engine = Some(eng);
                self.schedule_context_refresh(cwd, cx);
                if self.is_active {
                    self.request_focus();
                }
                cx.notify();
            }
            Err(err) => {
                self.deferred_blocks = restored;
                self.spawn_error = Some(format!("{err:#}"));
                cx.notify();
            }
        }
    }

    fn start_wakeup_task(&mut self, engine: &Arc<TerminalEngine>, cx: &mut Context<Self>) {
        let wakeup_rx = engine.wakeup_rx.clone();
        let engine_weak = Arc::downgrade(engine);
        self._wakeup_task = Some(cx.spawn(async move |this, cx| {
            while wakeup_rx.recv().await.is_ok() {
                let Some(engine_for_task) = engine_weak.upgrade() else {
                    break;
                };
                let pending_clip = engine_for_task.state.lock().take_pending_clipboard();
                let updated = this.update(cx, |pane, cx| {
                    if !pending_clip.is_empty() {
                        if pane.osc52_policy == Osc52Policy::WriteOnly {
                            for clip in pending_clip {
                                cx.write_to_clipboard(ClipboardItem::new_string(clip));
                            }
                        } else {
                            cx.emit(PaneEvent::Osc52Blocked);
                        }
                    }

                    let (
                        running,
                        alt,
                        epoch,
                        cwd,
                        integration_active,
                        submitted_no_int,
                        raw_bytes,
                        needs_live,
                    ) = {
                        let st = engine_for_task.state.lock();
                        (
                            st.is_running(),
                            st.is_alt_screen(),
                            st.block_epoch,
                            st.cwd.clone(),
                            st.integration_active,
                            st.submitted_without_integration,
                            st.raw_bytes_received,
                            st.needs_live_refresh(),
                        )
                    };

                    if pane.mode == PaneViewMode::Blocks
                        && !integration_active
                        && submitted_no_int
                        && raw_bytes > 0
                    {
                        pane.mode = PaneViewMode::Classic;
                        pane.auto_classic_fallback = true;
                        engine_for_task.set_capture_blocks(false);
                        if pane.is_active {
                            pane.pending_focus = Some(PendingFocus::RawPty);
                        }
                    }

                    if cwd != pane.cached_cwd {
                        pane.cached_cwd = cwd.clone();
                        pane.schedule_context_refresh(cwd.clone(), cx);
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
                    let epoch_changed = epoch != pane.last_block_epoch;
                    pane.last_alt_screen = alt;
                    pane.last_running = running;

                    let mut emit_state_changed = false;
                    if running_changed && !running {
                        pane.schedule_context_refresh(pane.cached_cwd.clone(), cx);
                        emit_state_changed = true;
                    }

                    if (alt_changed || running_changed || epoch_changed) && pane.is_active {
                        pane.pending_focus =
                            Some(if alt || running || pane.mode == PaneViewMode::Classic {
                                PendingFocus::RawPty
                            } else {
                                PendingFocus::Input
                            });
                    }

                    if running_changed && was_at_bottom {
                        pane.scroll_handle.scroll_to_bottom();
                    }

                    if epoch_changed {
                        pane.last_block_epoch = epoch;
                        if was_at_bottom {
                            pane.scroll_handle.scroll_to_bottom();
                        }
                        emit_state_changed = true;
                    } else if running && was_at_bottom {
                        pane.scroll_handle.scroll_to_bottom();
                    }

                    if emit_state_changed {
                        cx.emit(PaneEvent::StateChanged);
                    }

                    if running && needs_live && !pane.live_refresh_scheduled {
                        pane.live_refresh_scheduled = true;
                        let engine_timer = Arc::downgrade(&engine_for_task);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(35))
                                .await;
                            let _ = this.update(cx, |pane, cx| {
                                pane.live_refresh_scheduled = false;
                                if let Some(eng) = engine_timer.upgrade() {
                                    let st = eng.state.lock();
                                    if st.is_running() && st.needs_live_refresh() {
                                        drop(st);
                                        cx.notify();
                                    }
                                }
                            });
                        })
                        .detach();
                    }

                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn retry_spawn(&mut self, cx: &mut Context<Self>) {
        let cwd_path = (!self.cached_cwd.is_empty()).then(|| Path::new(&self.cached_cwd));
        let valid_cwd = cwd_path.filter(|p| p.is_dir());
        let restored = std::mem::take(&mut self.deferred_blocks);
        match TerminalEngine::spawn_with_shell(valid_cwd, self.shell_override.as_deref(), 100, 30) {
            Ok(eng) => {
                let eng = Arc::new(eng);
                eng.restore_blocks(restored);
                let (epoch, supports) = {
                    let st = eng.state.lock();
                    (st.block_epoch, st.supports_integration)
                };
                let cwd = eng.cwd();
                if !supports {
                    self.mode = PaneViewMode::Classic;
                    self.auto_classic_fallback = true;
                }
                eng.set_capture_blocks(self.mode == PaneViewMode::Blocks);
                self.is_deferred = false;
                self.cached_cwd = cwd.clone();
                self.input.update(cx, |input, cx| input.set_cwd(&cwd, cx));
                self.last_block_epoch = epoch;
                self.last_running = false;
                self.last_alt_screen = false;
                self.spawn_error = None;
                self.start_wakeup_task(&eng, cx);
                self.engine = Some(eng);
                self.schedule_context_refresh(cwd, cx);
                if self.is_active {
                    self.request_focus();
                }
                cx.emit(PaneEvent::StateChanged);
                cx.notify();
            }
            Err(err) => {
                self.deferred_blocks = restored;
                self.spawn_error = Some(format!("{err:#}"));
                cx.notify();
            }
        }
    }

    pub fn is_busy(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|e| e.is_running_command() || e.is_alt_screen())
    }

    fn show_busy_notice(&mut self, cx: &mut Context<Self>) {
        self.busy_notice_seq += 1;
        let seq = self.busy_notice_seq;
        self.busy_notice = Some(
            "A command is currently running — press Ctrl+C to stop it or open a new tab."
                .to_string(),
        );
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2500))
                .await;
            let _ = this.update(cx, |pane, cx| {
                if pane.busy_notice_seq == seq {
                    pane.busy_notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn export_saved_pane(&self) -> SavedPane {
        let blocks = if let Some(e) = &self.engine {
            e.snapshot_blocks(MAX_SAVED_BLOCKS_PER_PANE)
                .iter()
                .map(|b| SavedBlock::from_command_block(b, MAX_SAVED_LINES_PER_BLOCK))
                .collect()
        } else if self.is_deferred || !self.deferred_blocks.is_empty() {
            let skip = self
                .deferred_blocks
                .len()
                .saturating_sub(MAX_SAVED_BLOCKS_PER_PANE);
            self.deferred_blocks[skip..]
                .iter()
                .map(|b| SavedBlock::from_command_block(b, MAX_SAVED_LINES_PER_BLOCK))
                .collect()
        } else {
            Vec::new()
        };
        SavedPane {
            id: self.id,
            cwd: self.cwd(),
            is_classic: self.mode == PaneViewMode::Classic,
            blocks,
        }
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active && self.is_deferred {
            self.ensure_spawned(cx);
        }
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
        self.pending_focus = Some(if self.should_show_raw_canvas() || self.is_running_command() {
            PendingFocus::RawPty
        } else {
            PendingFocus::Input
        });
    }

    fn is_running_command(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|e| e.is_running_command())
    }

    fn is_alt_screen(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.is_alt_screen())
    }

    pub fn set_font_size(&mut self, font_size: f32, cx: &mut Context<Self>) {
        self.font_size = font_size;
        self.theme_epoch = self.theme_epoch.wrapping_add(1);
        self.block_text_cache.clear();
        self.running_block_text_cache = None;
        self.block_line_shape_cache.lock().invalidate();
        self.canvas_row_cache.lock().invalidate();
        self.input.update(cx, |input, cx| {
            input.set_font_size(font_size);
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.theme_epoch = self.theme_epoch.wrapping_add(1);
        self.block_text_cache.clear();
        self.running_block_text_cache = None;
        self.block_line_shape_cache.lock().invalidate();
        self.canvas_row_cache.lock().invalidate();
        self.input.update(cx, |input, cx| {
            input.set_theme(theme);
            cx.notify();
        });
        cx.notify();
    }

    pub fn invalidate_font_caches(&mut self, cx: &mut Context<Self>) {
        self.theme_epoch = self.theme_epoch.wrapping_add(1);
        self.block_text_cache.clear();
        self.running_block_text_cache = None;
        self.block_line_shape_cache.lock().invalidate();
        self.canvas_row_cache.lock().invalidate();
        cx.notify();
    }

    pub fn set_osc52_policy(&mut self, policy: Osc52Policy) {
        self.osc52_policy = policy;
    }

    pub fn set_shell_override(&mut self, shell: Option<String>) {
        self.shell_override = shell;
    }

    pub fn is_running(&self) -> bool {
        self.is_running_command()
    }

    pub fn latest_exit_failed(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| {
            e.state.lock().blocks.last().is_some_and(|b| {
                matches!(
                    b.status,
                    BlockStatus::Completed {
                        exit_code: Some(code),
                        ..
                    } if code != 0
                )
            })
        })
    }

    fn handle_external_drop(&mut self, paths: &gpui::ExternalPaths, cx: &mut Context<Self>) {
        if paths.paths().is_empty() {
            return;
        }
        let formatted = paths
            .paths()
            .iter()
            .map(|p| crate::platform::escape_shell_arg(&p.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(" ");
        if self.should_show_raw_canvas() || self.is_running_command() {
            if let Some(engine) = &self.engine {
                engine.paste_text(&formatted);
            }
        } else {
            self.insert_text(&formatted, cx);
        }
    }

    fn activate_detected_link(&mut self, link: DetectedLink, cx: &mut Context<Self>) {
        match link {
            DetectedLink::Url(url) => {
                cx.open_url(&url);
            }
            DetectedLink::FilePath { path, line } => {
                let expanded = if let Some(rest) = path
                    .strip_prefix("~/")
                    .or_else(|| path.strip_prefix("~\\"))
                    && let Some(home) = crate::platform::home_dir()
                {
                    home.join(rest)
                } else {
                    PathBuf::from(&path)
                };
                let candidate = if expanded.is_absolute() {
                    expanded
                } else if !self.cached_cwd.is_empty() {
                    PathBuf::from(&self.cached_cwd).join(&expanded)
                } else {
                    expanded
                };
                if candidate.is_dir() {
                    let cmd = crate::platform::shell_cd_command(&candidate.to_string_lossy());
                    self.run_command(&cmd, cx);
                } else if candidate.is_file() {
                    let is_md = candidate
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| {
                            ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")
                        });
                    if is_md {
                        cx.emit(PaneEvent::OpenFile(candidate));
                    } else if let Some(ln) = line {
                        let ref_str = format!("{path}:{ln}");
                        cx.write_to_clipboard(ClipboardItem::new_string(ref_str.clone()));
                        self.insert_text(&crate::platform::escape_shell_arg(&path), cx);
                        cx.emit(PaneEvent::Notice(format!("Copied {ref_str} and inserted path")));
                    } else {
                        self.insert_text(&crate::platform::escape_shell_arg(&path), cx);
                        cx.emit(PaneEvent::Notice(format!("Inserted {path}")));
                    }
                } else {
                    cx.emit(PaneEvent::Notice(format!("Path not found: {path}")));
                }
            }
        }
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        self.mode = match self.mode {
            PaneViewMode::Blocks => PaneViewMode::Classic,
            PaneViewMode::Classic => PaneViewMode::Blocks,
        };
        if let Some(engine) = &self.engine {
            engine.set_capture_blocks(self.mode == PaneViewMode::Blocks);
        }
        if self.is_active {
            self.request_focus();
        }
        cx.emit(PaneEvent::StateChanged);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.clear_blocks();
        }
        self.block_text_cache.clear();
        self.running_block_text_cache = None;
        self.block_layouts.clear();
        self.cached_blocks_find = None;
        self.cached_classic_find = None;
        self.block_selection = None;
        self.visible_block_window = BLOCK_WINDOW_STEP;
        cx.notify();
    }

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = true;
        self.find_focus.focus(window, cx);
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        let target = if self.should_show_raw_canvas() || self.is_running_command() {
            self.raw_focus_handle.clone()
        } else {
            self.input.read(cx).focus_handle(cx)
        };
        target.focus(window, cx);
        cx.notify();
    }

    fn classic_search_matches(&mut self) -> Vec<(i32, usize, usize)> {
        if self.find_query.is_empty() {
            self.cached_classic_find = None;
            return Vec::new();
        }
        let Some(engine) = &self.engine else {
            return Vec::new();
        };
        let st = engine.state.lock();
        let grid = st.main_term.grid();
        let total = grid.total_lines();
        let screen = grid.screen_lines();
        let cols = grid.columns();
        let raw_bytes = st.raw_bytes_received;
        if let Some((ref q, rb, c, r, t, ref cached)) = self.cached_classic_find
            && *q == self.find_query
            && rb == raw_bytes
            && c == cols
            && r == st.rows
            && t == total
        {
            return cached.clone();
        }

        let history = total.saturating_sub(screen);
        let first_line = -(history as i32);
        let last_line = screen as i32 - 1;

        let mut matches = Vec::new();
        let mut row_text = String::with_capacity(cols);
        let mut byte_to_col = Vec::with_capacity(cols + 1);
        for line_idx in first_line..=last_line {
            row_text.clear();
            byte_to_col.clear();
            for col_idx in 0..cols {
                let cell = &grid[Line(line_idx)][Column(col_idx)];
                if cell
                    .flags
                    .intersects(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER
                        | alacritty_terminal::term::cell::Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let start_b = row_text.len();
                row_text.push(cell.c);
                for _ in start_b..row_text.len() {
                    byte_to_col.push(col_idx);
                }
            }
            byte_to_col.push(cols);
            for r in find_case_insensitive_ranges(&row_text, &self.find_query) {
                if r.start < byte_to_col.len() && r.end > r.start {
                    let s_col = byte_to_col[r.start];
                    let e_col = byte_to_col
                        .get(r.end)
                        .copied()
                        .unwrap_or(cols)
                        .max(s_col + 1);
                    matches.push((line_idx, s_col, e_col));
                }
            }
        }
        self.cached_classic_find = Some((
            self.find_query.clone(),
            raw_bytes,
            cols,
            st.rows,
            total,
            matches.clone(),
        ));
        matches
    }

    fn blocks_search_matches(&mut self) -> Vec<(u64, Range<usize>)> {
        if self.find_query.is_empty() {
            self.cached_blocks_find = None;
            return Vec::new();
        }
        let Some(engine) = &self.engine else {
            return Vec::new();
        };
        let st = engine.state.lock();
        let epoch = st.block_epoch;
        if let Some((ref q, e, ref cached)) = self.cached_blocks_find
            && *q == self.find_query
            && e == epoch
        {
            return cached.clone();
        }

        let mut out = Vec::new();
        let mut scratch = String::new();
        for block in &st.blocks {
            if let Some(cached_txt) = self.block_text_cache.get(&block.id) {
                for r in find_case_insensitive_ranges(&cached_txt.full_text, &self.find_query) {
                    out.push((block.id, r));
                }
            } else {
                scratch.clear();
                for (i, line) in block.lines.iter().enumerate() {
                    if i > 0 {
                        scratch.push('\n');
                    }
                    for span in line.spans.iter() {
                        scratch.push_str(&span.text);
                    }
                }
                for r in find_case_insensitive_ranges(&scratch, &self.find_query) {
                    out.push((block.id, r));
                }
            }
        }
        self.cached_blocks_find = Some((self.find_query.clone(), epoch, out.clone()));
        out
    }

    fn scroll_to_active_match(&mut self) {
        if self.should_show_raw_canvas() {
            let matches = self.classic_search_matches();
            if let Some(&(line, col, _)) = matches.get(self.find_match_idx.min(matches.len().saturating_sub(1)))
                && let Some(engine) = &self.engine
            {
                engine
                    .state
                    .lock()
                    .main_term
                    .scroll_to_point(TermPoint::new(Line(line), Column(col)));
            }
        } else {
            let matches = self.blocks_search_matches();
            if let Some(&(block_id, _)) = matches.get(self.find_match_idx.min(matches.len().saturating_sub(1)))
                && let Some(engine) = &self.engine
            {
                let mut st = engine.state.lock();
                if let Some(block) = st.blocks.iter_mut().find(|b| b.id == block_id) {
                    block.collapsed = false;
                }
            }
        }
    }

    fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = if self.should_show_raw_canvas() {
            self.classic_search_matches().len()
        } else {
            self.blocks_search_matches().len()
        };
        if count == 0 {
            self.find_match_idx = 0;
            return;
        }
        self.find_match_idx = if forward {
            (self.find_match_idx + 1) % count
        } else {
            (self.find_match_idx + count - 1) % count
        };
        self.scroll_to_active_match();
        cx.notify();
    }

    fn on_find_key_down(
        &mut self,
        ev: &KeyDownEvent,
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
            self.scroll_to_active_match();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if primary && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                self.find_query.push_str(&text.replace(['\r', '\n'], " "));
                self.find_match_idx = 0;
                self.scroll_to_active_match();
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
            self.scroll_to_active_match();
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
            .id(("pane-find-bar", self.id))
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
                    .id(("pane-find-prev", self.id))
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
                    .id(("pane-find-next", self.id))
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
                    .id(("pane-find-close", self.id))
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

    fn selected_block_text(&self) -> Option<String> {
        let sel = self.block_selection?;
        let range = sel.range();
        if range.is_empty() {
            return None;
        }
        let layout_arc = self.block_layouts.get(&sel.block_id)?;
        let lay = layout_arc.lock();
        let text = &lay.full_text;
        if range.end <= text.len() && text.is_char_boundary(range.start) && text.is_char_boundary(range.end) {
            Some(text[range].to_string())
        } else {
            None
        }
    }

    fn raw_grid_point(
        &self,
        pos: Point<Pixels>,
        display_offset: i32,
    ) -> Option<(TermPoint, Side, usize, usize)> {
        let metrics = (*self.canvas_metrics.lock())?;
        let rel_x = (pos.x - metrics.origin.x).max(px(0.0));
        let rel_y = (pos.y - metrics.origin.y).max(px(0.0));
        let col_f = f32::from(rel_x) / f32::from(metrics.cell_width);
        let row_f = f32::from(rel_y) / f32::from(metrics.line_height);
        let col = (col_f.floor() as usize).min(metrics.cols.saturating_sub(1));
        let row = (row_f.floor() as usize).min(metrics.rows.saturating_sub(1));
        let side = if col_f.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let grid_line = row as i32 - display_offset;
        Some((TermPoint::new(Line(grid_line), Column(col)), side, col, row))
    }

    pub fn cwd(&self) -> String {
        self.engine
            .as_ref()
            .map(|e| e.cwd())
            .unwrap_or_else(|| self.cached_cwd.clone())
    }

    pub fn git_branch(&self) -> Option<String> {
        self.cached_git_branch.clone()
    }

    pub fn git_branches(&self) -> &[String] {
        &self.cached_branches
    }

    pub fn last_command(&self) -> Option<String> {
        let engine = self.engine.as_ref()?;
        engine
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
            if let Some(engine) = &self.engine {
                engine.set_capture_blocks(true);
            }
        }
        self.input.update(cx, |input, cx| {
            input.set_content(cmd, None, cx);
        });
        self.pending_focus = Some(PendingFocus::Input);
        cx.notify();
    }

    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.branch_picker_open = false;
        if self.mode == PaneViewMode::Classic {
            self.mode = PaneViewMode::Blocks;
            if let Some(engine) = &self.engine {
                engine.set_capture_blocks(true);
            }
        }
        self.input.update(cx, |input, cx| {
            input.insert_text_at_cursor(text, None, cx);
        });
        self.pending_focus = Some(PendingFocus::Input);
        cx.notify();
    }

    pub fn run_command(&mut self, cmd: &str, cx: &mut Context<Self>) {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.is_busy() {
            self.show_busy_notice(cx);
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        self.branch_picker_open = false;
        self.busy_notice = None;
        engine.submit_command(trimmed);
        self.scroll_handle.scroll_to_bottom();
        cx.notify();
    }

    pub fn queue_initial_command(&mut self, command: String, cx: &mut Context<Self>) {
        let trimmed = command.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let engine_weak = Arc::downgrade(&engine);
        cx.spawn(async move |this, cx| {
            for _ in 0..60 {
                let ready = engine_weak
                    .upgrade()
                    .is_some_and(|e| e.state.lock().shell_ready);
                if ready {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
            }
            let _ = this.update(cx, |pane, cx| {
                pane.run_command(&trimmed, cx);
            });
        })
        .detach();
    }

    pub fn tab_title(&self) -> String {
        if let Some(engine) = &self.engine {
            let st = engine.state.lock();
            if !st.cwd.is_empty() {
                return folder_name(&st.cwd);
            }
            if !st.title.is_empty() {
                return st.title.clone();
            }
            return st.shell_name.clone();
        }
        if !self.cached_cwd.is_empty() {
            folder_name(&self.cached_cwd)
        } else {
            "termite".to_string()
        }
    }

    fn should_show_raw_canvas(&self) -> bool {
        self.engine.is_some() && (self.mode == PaneViewMode::Classic || self.is_alt_screen())
    }

    fn on_raw_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let ks = &event.keystroke;
        // Intercept copy before encode_keystroke so Ctrl+Shift+C never emits SIGINT (0x03).
        let is_copy = {
            #[cfg(target_os = "macos")]
            {
                ks.modifiers.platform && ks.key.eq_ignore_ascii_case("c")
            }
            #[cfg(not(target_os = "macos"))]
            {
                ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("c")
            }
        };
        if is_copy {
            if let Some(sel) = engine.state.lock().main_term.selection_to_string()
                && !sel.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(sel));
            }
            cx.stop_propagation();
            return;
        }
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
                engine.paste_text(&text);
                cx.stop_propagation();
            }
            return;
        }

        let app_cursor = engine.state.lock().app_cursor_mode();
        if let Some(bytes) = encode_keystroke(ks, app_cursor) {
            engine.write_bytes(&bytes);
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
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let line_height = px((self.font_size * 1.4).ceil());
        let delta_y = f32::from(event.delta.pixel_delta(line_height).y);
        self.scroll_remainder_px += delta_y;
        let step = f32::from(line_height);
        let lines = (self.scroll_remainder_px / step) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder_px -= lines as f32 * step;

        let (mode, display_offset, app_cursor) = {
            let st = engine.state.lock();
            (
                *st.main_term.mode(),
                st.main_term.grid().display_offset() as i32,
                st.app_cursor_mode(),
            )
        };
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            let sgr = mode.contains(TermMode::SGR_MOUSE);
            let button = if lines > 0 { 64 } else { 65 };
            let (_, _, col, row) = self
                .raw_grid_point(event.position, display_offset)
                .unwrap_or((TermPoint::new(Line(0), Column(0)), Side::Left, 0, 0));
            for _ in 0..lines.unsigned_abs().min(5) {
                if let Some(seq) =
                    encode_mouse_event(button, col, row, true, event.modifiers, sgr)
                {
                    engine.write_bytes(&seq);
                }
            }
            cx.notify();
        } else if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let seq: &[u8] = match (lines > 0, app_cursor) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            for _ in 0..lines.unsigned_abs().min(5) {
                engine.write_bytes(seq);
            }
        } else {
            engine
                .state
                .lock()
                .main_term
                .scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    fn copy_block_command(&mut self, block_id: u64, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine
            && let Some(cmd) = engine.block_command(block_id)
        {
            cx.write_to_clipboard(ClipboardItem::new_string(cmd));
            self.show_copied_feedback(block_id, "cmd", cx);
        }
    }

    fn copy_block_output(&mut self, block_id: u64, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine
            && let Some(out) = engine.block_plain_text(block_id)
        {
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

    fn render_busy_notice_banner(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let msg = self.busy_notice.as_ref()?.clone();
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .w_full()
                .px(px(12.0))
                .py(px(6.0))
                .bg(gpui::rgba(0xF59E0B22))
                .border_t_1()
                .border_color(gpui::rgba(0xF59E0B55))
                .text_size(px(11.5))
                .text_color(gpui::rgb(0xFBBF24))
                .child(msg)
                .child(
                    div()
                        .id(("busy-notice-dismiss", self.id))
                        .px(px(5.0))
                        .cursor(CursorStyle::PointingHand)
                        .text_color(gpui::rgb(0xFBBF24))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.busy_notice = None;
                            cx.notify();
                        }))
                        .child("×"),
                )
                .into_any_element(),
        )
    }

    fn render_spawn_error_view(&self, err: String, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .size_full()
            .p(px(24.0))
            .bg(self.theme.bg_pane)
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.theme.danger)
                    .child("Failed to start shell"),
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
                    .id(("pane-retry-spawn", self.id))
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(self.theme.accent)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui::rgb(0xFFFFFF))
                    .cursor(CursorStyle::PointingHand)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.retry_spawn(cx);
                    }))
                    .child("Retry"),
            )
    }

    fn render_raw_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(engine) = self.engine.clone() else {
            return div().size_full();
        };
        let (alt_screen, integration_active, display_offset_val, history_size, screen_lines) = {
            let st = engine.state.lock();
            let grid = st.main_term.grid();
            let screen = grid.screen_lines();
            let history = grid.total_lines().saturating_sub(screen);
            (
                st.is_alt_screen(),
                st.integration_active,
                grid.display_offset(),
                history,
                screen,
            )
        };
        let focused = self.raw_focus_handle.is_focused(window);
        let short_cwd = shorten_home(&self.cached_cwd);
        let branch = self.cached_git_branch.clone();
        let busy_banner = self.render_busy_notice_banner(cx);
        let search_matches = if self.find_open {
            self.classic_search_matches()
        } else {
            Vec::new()
        };
        let active_match = if search_matches.is_empty() {
            None
        } else {
            Some(search_matches[self.find_match_idx % search_matches.len()])
        };
        let find_bar = self
            .find_open
            .then(|| self.render_find_bar(search_matches.len(), cx));

        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(self.theme.bg_pane)
            .track_focus(&self.raw_focus_handle)
            .on_drop::<gpui::ExternalPaths>(cx.listener(|this, paths, _, cx| {
                this.handle_external_drop(paths, cx);
            }))
            .on_key_down(cx.listener(Self::on_raw_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.raw_focus_handle.focus(window, cx);
                    cx.emit(PaneEvent::Focused);
                    let Some(engine) = this.engine.clone() else {
                        return;
                    };
                    let (mode, display_offset) = {
                        let st = engine.state.lock();
                        (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                    };
                    let Some((pt, side, col, row)) = this.raw_grid_point(ev.position, display_offset) else {
                        return;
                    };
                    let open_link_mod = if cfg!(target_os = "macos") {
                        ev.modifiers.platform
                    } else {
                        ev.modifiers.control
                    };
                    if open_link_mod && !mode.intersects(TermMode::MOUSE_MODE) {
                        let detected = {
                            let st = engine.state.lock();
                            extract_raw_row_text_and_offset(&st, pt.line.0, col)
                                .and_then(|(row_text, off)| detect_link_at_offset(&row_text, off))
                        };
                        if let Some(link) = detected {
                            this.activate_detected_link(link, cx);
                            return;
                        }
                    }
                    if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift {
                        let sgr = mode.contains(TermMode::SGR_MOUSE);
                        if let Some(seq) = encode_mouse_event(0, col, row, true, ev.modifiers, sgr) {
                            engine.write_bytes(&seq);
                        }
                        this.last_mouse_cell = Some((col, row));
                    } else {
                        let sel_type = match ev.click_count {
                            3.. => SelectionType::Lines,
                            2 => SelectionType::Semantic,
                            _ => SelectionType::Simple,
                        };
                        engine.state.lock().main_term.selection =
                            Some(Selection::new(sel_type, pt, side));
                        this.raw_selecting = true;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _window, _cx| {
                    let Some(engine) = this.engine.clone() else {
                        return;
                    };
                    let (mode, display_offset) = {
                        let st = engine.state.lock();
                        (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                    };
                    if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift
                        && let Some((_, _, col, row)) = this.raw_grid_point(ev.position, display_offset)
                        && let Some(seq) = encode_mouse_event(2, col, row, true, ev.modifiers, mode.contains(TermMode::SGR_MOUSE))
                    {
                        engine.write_bytes(&seq);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, _window, _cx| {
                    let Some(engine) = this.engine.clone() else {
                        return;
                    };
                    let (mode, display_offset) = {
                        let st = engine.state.lock();
                        (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                    };
                    if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift
                        && let Some((_, _, col, row)) = this.raw_grid_point(ev.position, display_offset)
                        && let Some(seq) = encode_mouse_event(1, col, row, true, ev.modifiers, mode.contains(TermMode::SGR_MOUSE))
                    {
                        engine.write_bytes(&seq);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                let Some(engine) = this.engine.clone() else {
                    return;
                };
                let (mode, display_offset) = {
                    let st = engine.state.lock();
                    (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                };
                let Some((pt, side, col, row)) = this.raw_grid_point(ev.position, display_offset) else {
                    return;
                };
                if this.raw_selecting {
                    let mut st = engine.state.lock();
                    if let Some(sel) = st.main_term.selection.as_mut() {
                        sel.update(pt, side);
                    }
                    drop(st);
                    cx.notify();
                } else if !ev.modifiers.shift
                    && (mode.contains(TermMode::MOUSE_MOTION)
                        || (mode.contains(TermMode::MOUSE_DRAG) && ev.pressed_button.is_some()))
                    && this.last_mouse_cell != Some((col, row))
                {
                    this.last_mouse_cell = Some((col, row));
                    let btn = if ev.pressed_button.is_some() { 32 } else { 35 };
                    if let Some(seq) = encode_mouse_event(
                        btn,
                        col,
                        row,
                        true,
                        ev.modifiers,
                        mode.contains(TermMode::SGR_MOUSE),
                    ) {
                        engine.write_bytes(&seq);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _window, _cx| {
                    this.raw_selecting = false;
                    this.last_mouse_cell = None;
                    let Some(engine) = this.engine.clone() else {
                        return;
                    };
                    let (mode, display_offset) = {
                        let st = engine.state.lock();
                        (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                    };
                    if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift
                        && let Some((_, _, col, row)) = this.raw_grid_point(ev.position, display_offset)
                        && let Some(seq) = encode_mouse_event(0, col, row, false, ev.modifiers, mode.contains(TermMode::SGR_MOUSE))
                    {
                        engine.write_bytes(&seq);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.raw_selecting = false;
                    this.last_mouse_cell = None;
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseUpEvent, _window, _cx| {
                    let Some(engine) = this.engine.clone() else {
                        return;
                    };
                    let (mode, display_offset) = {
                        let st = engine.state.lock();
                        (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                    };
                    if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift
                        && let Some((_, _, col, row)) = this.raw_grid_point(ev.position, display_offset)
                        && let Some(seq) = encode_mouse_event(2, col, row, false, ev.modifiers, mode.contains(TermMode::SGR_MOUSE))
                    {
                        engine.write_bytes(&seq);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseUpEvent, _window, _cx| {
                    let Some(engine) = this.engine.clone() else {
                        return;
                    };
                    let (mode, display_offset) = {
                        let st = engine.state.lock();
                        (*st.main_term.mode(), st.main_term.grid().display_offset() as i32)
                    };
                    if mode.intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift
                        && let Some((_, _, col, row)) = this.raw_grid_point(ev.position, display_offset)
                        && let Some(seq) = encode_mouse_event(1, col, row, false, ev.modifiers, mode.contains(TermMode::SGR_MOUSE))
                    {
                        engine.write_bytes(&seq);
                    }
                }),
            )
            .on_scroll(cx.listener(Self::on_raw_scroll_wheel))
            .children(find_bar)
            .child({
                let mut canvas_wrap = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(TerminalCanvas {
                        engine: engine.clone(),
                        font_size: self.font_size,
                        theme: self.theme,
                        theme_epoch: self.theme_epoch,
                        focused,
                        metrics_out: self.canvas_metrics.clone(),
                        row_cache: self.canvas_row_cache.clone(),
                        search_matches,
                        active_match,
                    });
                if !alt_screen && history_size > 0 {
                    let total = (history_size + screen_lines).max(1) as f32;
                    let thumb_frac = (screen_lines as f32 / total).clamp(0.06, 1.0);
                    let top_frac = (1.0 - (display_offset_val as f32 / history_size as f32))
                        .clamp(0.0, 1.0)
                        * (1.0 - thumb_frac);
                    let mut thumb_color: Hsla = self.theme.text_muted.into();
                    thumb_color.a = 0.45;
                    canvas_wrap = canvas_wrap.child(
                        div()
                            .absolute()
                            .right(px(2.0))
                            .top(px(4.0))
                            .bottom(px(4.0))
                            .w(px(5.0))
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(gpui::relative(top_frac))
                                    .h(gpui::relative(thumb_frac))
                                    .rounded_full()
                                    .bg(thumb_color),
                            ),
                    );
                }
                if !alt_screen && display_offset_val > 0 {
                    canvas_wrap = canvas_wrap.child(
                        div()
                            .id(("raw-jump-bottom", self.id))
                            .absolute()
                            .bottom(px(12.0))
                            .right(px(16.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded_full()
                            .bg(self.theme.bg_elevated)
                            .border_1()
                            .border_color(self.theme.border_strong)
                            .shadow_md()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(self.theme.accent_text)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.bg_tab_hover))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(eng) = &this.engine {
                                    eng.state.lock().main_term.scroll_display(Scroll::Bottom);
                                }
                                cx.notify();
                            }))
                            .child("↓ Jump to bottom"),
                    );
                }
                canvas_wrap
            });

        // Show subtle context bar only in manual Classic mode (never steal rows from vim/htop).
        if !alt_screen {
            let badge_label = if self.auto_classic_fallback && !integration_active {
                "Classic (no shell integration)"
            } else {
                shortcuts::CLASSIC_BADGE
            };
            root = root.children(busy_banner).child(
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
                            .child(badge_label),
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
        let (running, exited, shell_name, mut blocks_snapshot, running_live) =
            if let Some(engine) = &self.engine {
                let mut st = engine.state.lock();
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
            } else {
                (false, false, "shell".to_string(), Vec::new(), None)
            };

        let short_cwd = shorten_home(&self.cached_cwd);
        let branch = self.cached_git_branch.clone();
        let has_blocks = !blocks_snapshot.is_empty();
        let raw_focused = self.raw_focus_handle.is_focused(window);
        let all_find_matches = if self.find_open {
            self.blocks_search_matches()
        } else {
            Vec::new()
        };
        let active_find_idx = if all_find_matches.is_empty() {
            None
        } else {
            Some(self.find_match_idx % all_find_matches.len())
        };
        let mut matches_by_block: HashMap<u64, Vec<(Range<usize>, bool)>> = HashMap::new();
        for (i, (bid, range)) in all_find_matches.iter().enumerate() {
            matches_by_block
                .entry(*bid)
                .or_default()
                .push((range.clone(), active_find_idx == Some(i)));
        }
        let find_bar = self
            .find_open
            .then(|| self.render_find_bar(all_find_matches.len(), cx));

        let mut list = div()
            .id(("blocks-scroll", self.id))
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle);

        if !has_blocks {
            self.block_layouts.clear();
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
            let search_active = self.find_open && !self.find_query.is_empty();
            let hidden_count = if search_active {
                0
            } else {
                blocks_snapshot
                    .len()
                    .saturating_sub(self.visible_block_window)
            };
            if hidden_count > 0 {
                blocks_snapshot.drain(0..hidden_count);
                let step = BLOCK_WINDOW_STEP.min(hidden_count);
                let total_after_expand = hidden_count + blocks_snapshot.len();
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_b_1()
                        .border_color(self.theme.border_subtle)
                        .child(
                            div()
                                .id(("show-more-blocks", self.id))
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(self.theme.bg_block)
                                .border_1()
                                .border_color(self.theme.border_subtle)
                                .text_size(px(11.5))
                                .text_color(self.theme.text_secondary)
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| {
                                    s.text_color(self.theme.text_primary)
                                        .bg(self.theme.bg_tab_hover)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.visible_block_window =
                                        this.visible_block_window.saturating_add(BLOCK_WINDOW_STEP);
                                    cx.notify();
                                }))
                                .child(format!(
                                    "Show {step} earlier blocks ({hidden_count} hidden)"
                                )),
                        )
                        .child(
                            div()
                                .id(("show-all-blocks", self.id))
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .text_size(px(11.5))
                                .text_color(self.theme.text_muted)
                                .cursor(CursorStyle::PointingHand)
                                .hover(|s| s.text_color(self.theme.text_primary))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.visible_block_window = total_after_expand;
                                    cx.notify();
                                }))
                                .child("Show all"),
                        ),
                );
            }
            let visible_ids: HashSet<u64> = blocks_snapshot.iter().map(|b| b.id).collect();
            self.block_layouts.retain(|id, _| visible_ids.contains(id));

            let last_idx = blocks_snapshot.len() - 1;
            for (idx, block) in blocks_snapshot.into_iter().enumerate() {
                let is_latest = idx == last_idx;
                let (lines, truncated) = if is_latest && matches!(block.status, BlockStatus::Running) {
                    running_live.clone().unwrap_or_default()
                } else {
                    (block.lines, block.truncated_lines)
                };
                let block_matches = matches_by_block.remove(&block.id).unwrap_or_default();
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
                    block_matches,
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
        let busy_banner = self.render_busy_notice_banner(cx);
        let resize_engine = self.engine.clone();
        let resize_font_size = self.font_size;
        let resize_observer = canvas(
            move |bounds, window, _cx| {
                if let Some(engine) = &resize_engine {
                    let (cell_w, line_h) = measure_cell_metrics(resize_font_size, window);
                    let inner_w = (bounds.size.width - px(32.0)).max(px(40.0));
                    let inner_h = (bounds.size.height - px(16.0)).max(px(40.0));
                    let cols = (f32::from(inner_w) / f32::from(cell_w)).floor().max(20.0) as usize;
                    let rows = (f32::from(inner_h) / f32::from(line_h)).floor().max(6.0) as usize;
                    engine.resize(cols, rows);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(self.theme.bg_pane)
            .track_focus(&self.raw_focus_handle)
            .on_drop::<gpui::ExternalPaths>(cx.listener(|this, paths, _, cx| {
                this.handle_external_drop(paths, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let ks = &event.keystroke;
                let is_copy = {
                    #[cfg(target_os = "macos")]
                    {
                        ks.modifiers.platform && ks.key.eq_ignore_ascii_case("c")
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("c")
                    }
                };
                if is_copy
                    && !this.input.read(cx).has_selection()
                    && let Some(selected) = this.selected_block_text()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    cx.stop_propagation();
                    return;
                }
                if ks.key.eq_ignore_ascii_case("escape") {
                    if this.block_context_menu.is_some() {
                        this.block_context_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.branch_picker_open {
                        this.branch_picker_open = false;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.block_selection.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // Only forward keystrokes straight to PTY when a command is running.
                if this.is_running_command() {
                    this.on_raw_key_down(event, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.emit(PaneEvent::Focused);
                    let mut changed = this.block_context_menu.take().is_some();
                    if this.branch_picker_open {
                        this.branch_picker_open = false;
                        changed = true;
                    }
                    if this.block_selection.take().is_some() {
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                    if this.is_running_command() {
                        this.raw_focus_handle.focus(window, cx);
                    } else {
                        let input_fh = this.input.read(cx).focus_handle(cx);
                        if !input_fh.is_focused(window) {
                            input_fh.focus(window, cx);
                        }
                    }
                }),
            )
            .children(find_bar)
            .child({
                let offset_y = f32::from(self.scroll_handle.offset().y);
                let max_y = f32::from(self.scroll_handle.max_offset().y);
                let viewport_h = f32::from(self.scroll_handle.bounds().size.height);
                let show_scrollbar = max_y > 4.0 && viewport_h > 20.0;
                let show_jump_bottom = max_y > 24.0 && (-offset_y) < max_y - 36.0;

                let mut scroll_wrap = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(resize_observer)
                    .child(list);

                if show_scrollbar {
                    let scrolled = (-offset_y).clamp(0.0, max_y);
                    let ratio = scrolled / max_y;
                    let thumb_h =
                        ((viewport_h / (viewport_h + max_y)) * viewport_h).clamp(24.0, viewport_h);
                    let thumb_top = ratio * (viewport_h - thumb_h);
                    let mut thumb_color: Hsla = self.theme.text_muted.into();
                    thumb_color.a = 0.42;
                    let mut thumb_hover: Hsla = self.theme.text_secondary.into();
                    thumb_hover.a = 0.72;
                    scroll_wrap = scroll_wrap.child(
                        div()
                            .id(("blocks-scrollbar-track", self.id))
                            .absolute()
                            .right(px(2.0))
                            .top(px(4.0))
                            .bottom(px(4.0))
                            .w(px(6.0))
                            .cursor(CursorStyle::PointingHand)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let b = this.scroll_handle.bounds();
                                    let h = f32::from(b.size.height).max(1.0);
                                    let frac =
                                        (f32::from(ev.position.y - b.top()) / h).clamp(0.0, 1.0);
                                    let target = frac * max_y;
                                    this.scroll_handle
                                        .set_offset(gpui::point(px(0.0), px(-target)));
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(thumb_top))
                                    .h(px(thumb_h))
                                    .rounded_full()
                                    .bg(thumb_color)
                                    .hover(|s| s.bg(thumb_hover)),
                            ),
                    );
                }

                if show_jump_bottom {
                    scroll_wrap = scroll_wrap.child(
                        div()
                            .id(("blocks-jump-bottom", self.id))
                            .absolute()
                            .bottom(px(12.0))
                            .right(px(16.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded_full()
                            .bg(self.theme.bg_elevated)
                            .border_1()
                            .border_color(self.theme.border_strong)
                            .shadow_md()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(self.theme.accent_text)
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(self.theme.bg_tab_hover))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scroll_handle.scroll_to_bottom();
                                cx.notify();
                            }))
                            .child("↓ Jump to bottom"),
                    );
                }

                scroll_wrap
            })
            .children(context_menu)
            .children(busy_banner)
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
                                                    cx.listener(|this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.branch_picker_open = !this.branch_picker_open;
                                                        if this.branch_picker_open {
                                                            this.branch_picker_query.clear();
                                                            this.branch_picker_selected = 0;
                                                            this.branch_picker_focus.focus(window, cx);
                                                        }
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
        find_matches: Vec<(Range<usize>, bool)>,
        base_font: &Font,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_running_block = matches!(status, BlockStatus::Running);
        let is_failed = matches!(
            status,
            BlockStatus::Completed {
                exit_code: Some(code),
                ..
            } if code != 0
        );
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

        let is_compact = !has_output && !is_running_block && !used_alt_screen;
        let mut block = div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .px(px(16.0))
            .py(px(if is_compact { 7.0 } else { 10.0 }))
            .gap(px(if is_compact { 2.0 } else { 4.0 }))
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
            let latest_bg = if is_failed {
                gpui::rgba(0xE06C7516)
            } else {
                self.theme.bg_block_header
            };
            let stripe_color = if is_failed {
                self.theme.danger
            } else {
                self.theme.accent
            };
            block = block.bg(latest_bg).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.5))
                    .bg(stripe_color),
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
                                        if let Some(engine) = &this.engine {
                                            engine.toggle_block_collapsed(block_id);
                                        }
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
                let theme_epoch = self.theme_epoch;
                let line_height = px((self.font_size * 1.45).ceil());
                let cached = if !is_running_block {
                    if let Some(hit) = self
                        .block_text_cache
                        .get(&block_id)
                        .filter(|c| c.font_bits == font_bits && c.theme_epoch == theme_epoch)
                    {
                        hit.clone()
                    } else {
                        let built = Arc::new(build_cached_block_text(
                            &lines,
                            base_font,
                            &self.theme,
                            font_bits,
                            theme_epoch,
                        ));
                        if self.block_text_cache.len() > 250 {
                            self.block_text_cache.clear();
                        }
                        self.block_text_cache.insert(block_id, built.clone());
                        built
                    }
                } else if let Some((ref prev_lines, fb, te, ref hit)) =
                    self.running_block_text_cache
                    && Arc::ptr_eq(prev_lines, &lines)
                    && fb == font_bits
                    && te == theme_epoch
                {
                    hit.clone()
                } else {
                    let built = Arc::new(build_cached_block_text(
                        &lines,
                        base_font,
                        &self.theme,
                        font_bits,
                        theme_epoch,
                    ));
                    self.running_block_text_cache =
                        Some((lines.clone(), font_bits, theme_epoch, built.clone()));
                    built
                };

                if cached.full_text.is_empty() {
                    self.block_layouts.remove(&block_id);
                } else {
                    let selection = self
                        .block_selection
                        .filter(|sel| sel.block_id == block_id)
                        .and_then(|sel| {
                            let r = sel.range();
                            (!r.is_empty()).then_some((r, self.theme.selection.into()))
                        });
                    let layout_arc = self
                        .block_layouts
                        .entry(block_id)
                        .or_insert_with(|| {
                            Arc::new(Mutex::new(BlockLayoutState::new(
                                cached.full_text.clone(),
                                cached.line_ranges.clone(),
                                line_height,
                            )))
                        })
                        .clone();
                    {
                        let mut lay = layout_arc.lock();
                        if lay.full_text != cached.full_text
                            || lay.line_ranges.len() != cached.line_ranges.len()
                        {
                            lay.full_text = cached.full_text.clone();
                            lay.line_ranges = cached.line_ranges.clone();
                            lay.line_count = cached.line_ranges.len();
                            lay.visible_shaped.clear();
                        }
                        lay.line_height = line_height;
                    }
                    let element = BlockOutputElement {
                        cached,
                        font_size: px(self.font_size),
                        line_height,
                        theme_epoch,
                        find_matches,
                        selection,
                        shape_cache: self.block_line_shape_cache.clone(),
                        layout_out: layout_arc,
                    };
                    body = body.child(
                        div()
                            .id(("block-out", block_id))
                            .w_full()
                            .overflow_hidden()
                            .cursor(CursorStyle::IBeam)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    cx.emit(PaneEvent::Focused);
                                    let Some(layout_arc) = this.block_layouts.get(&block_id) else {
                                        return;
                                    };
                                    let (idx, detected_link, triple_range, word_range) = {
                                        let lay = layout_arc.lock();
                                        let idx = lay.index_for_position(ev.position);
                                        let txt = &lay.full_text;
                                        let open_link_mod = if cfg!(target_os = "macos") {
                                            ev.modifiers.platform
                                        } else {
                                            ev.modifiers.control
                                        };
                                        let link = open_link_mod
                                            .then(|| detect_link_at_offset(txt, idx))
                                            .flatten();
                                        let triple = (ev.click_count >= 3).then(|| {
                                            let s =
                                                txt[..idx].rfind('\n').map(|i| i + 1).unwrap_or(0);
                                            let e = txt[idx..]
                                                .find('\n')
                                                .map(|i| idx + i)
                                                .unwrap_or(txt.len());
                                            (s, e)
                                        });
                                        let word = (ev.click_count == 2).then(|| {
                                            (
                                                previous_word_boundary(txt, idx),
                                                next_word_boundary(txt, idx),
                                            )
                                        });
                                        (idx, link, triple, word)
                                    };
                                    if let Some(link) = detected_link {
                                        this.activate_detected_link(link, cx);
                                        return;
                                    }
                                    if let Some((s, e)) = triple_range {
                                        this.block_selection = Some(BlockSelection {
                                            block_id,
                                            anchor: s,
                                            head: e,
                                        });
                                        this.is_selecting_block = false;
                                    } else if let Some((s, e)) = word_range {
                                        this.block_selection = Some(BlockSelection {
                                            block_id,
                                            anchor: s,
                                            head: e,
                                        });
                                        this.is_selecting_block = false;
                                    } else if ev.modifiers.shift
                                        && let Some(prev) = this.block_selection
                                        && prev.block_id == block_id
                                    {
                                        this.block_selection = Some(BlockSelection {
                                            block_id,
                                            anchor: prev.anchor,
                                            head: idx,
                                        });
                                        this.is_selecting_block = true;
                                    } else {
                                        this.block_selection = Some(BlockSelection {
                                            block_id,
                                            anchor: idx,
                                            head: idx,
                                        });
                                        this.is_selecting_block = true;
                                        if !this.is_running_command() {
                                            this.input.read(cx).focus_handle(cx).focus(window, cx);
                                        }
                                    }
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                                if !this.is_selecting_block {
                                    return;
                                }
                                let Some(sel) = this.block_selection else {
                                    return;
                                };
                                if sel.block_id != block_id {
                                    return;
                                }
                                let Some(layout_arc) = this.block_layouts.get(&block_id) else {
                                    return;
                                };
                                let idx = layout_arc.lock().index_for_position(ev.position);
                                if sel.head != idx {
                                    this.block_selection = Some(BlockSelection {
                                        block_id,
                                        anchor: sel.anchor,
                                        head: idx,
                                    });
                                    cx.notify();
                                }
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.is_selecting_block = false;
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.is_selecting_block = false;
                                }),
                            )
                            .child(element),
                    );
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
        let is_running = self.is_running_command();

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

        let sel_text_for_menu = self
            .block_selection
            .filter(|s| s.block_id == block_id && !s.range().is_empty())
            .and_then(|_| self.selected_block_text());
        let has_selection_on_block = sel_text_for_menu.is_some();

        let card = div()
            .id(("block-ctx-menu", block_id))
            .flex()
            .flex_col()
            .w(px(190.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .bg(self.theme.bg_elevated)
            .border_1()
            .border_color(self.theme.border_strong)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.block_context_menu = None;
                cx.notify();
            }))
            .when(has_selection_on_block, |el| {
                let txt = sel_text_for_menu.clone().unwrap_or_default();
                el.child(
                    item_row(("ctx-copy-sel", block_id), COPY_SVG, "Copy Selection", true)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.block_context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(txt.clone()));
                            this.show_copied_feedback(block_id, "out", cx);
                        })),
                )
            })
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
                        if let Some(engine) = &this.engine
                            && let Some(cmd) = engine.block_command(block_id)
                        {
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
                        if let Some(engine) = &this.engine
                            && let Some(cmd) = engine.block_command(block_id)
                        {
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
                    if let Some(engine) = &this.engine {
                        engine.toggle_block_collapsed(block_id);
                    }
                    cx.notify();
                })),
            );

        deferred(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(8.0))
                .child(card),
        )
        .into_any_element()
    }

    fn filtered_branches(&self) -> Vec<String> {
        let q = self.branch_picker_query.to_lowercase();
        self.cached_branches
            .iter()
            .filter(|b| q.is_empty() || b.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    fn render_branch_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.cached_git_branch.as_deref();
        let branches = self.filtered_branches();
        let selected_idx = if branches.is_empty() {
            0
        } else {
            self.branch_picker_selected.min(branches.len() - 1)
        };

        let mut list = div()
            .id(("branch-list-scroll", self.id))
            .flex()
            .flex_col()
            .max_h(px(260.0))
            .w_full()
            .overflow_y_scroll();

        if branches.is_empty() {
            list = list.child(
                div()
                    .px(px(10.0))
                    .py(px(10.0))
                    .text_size(px(11.5))
                    .text_color(self.theme.text_muted)
                    .child("No matching branches"),
            );
        } else {
            for (idx, branch) in branches.into_iter().enumerate() {
                let is_current = current == Some(branch.as_str());
                let is_selected = idx == selected_idx;
                let branch_for_cmd = branch.clone();
                list = list.child(
                    div()
                        .id(("branch-opt", self.id * 1000 + idx as u64))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(6.0))
                        .bg(if is_current {
                            self.theme.accent
                        } else if is_selected {
                            gpui::rgb(0x242A36)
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
                                    let escaped = crate::platform::escape_shell_arg(&branch_for_cmd);
                                    this.run_command(&format!("git switch -- {escaped}"), cx);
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
        }

        div()
            .id(("branch-picker-card", self.id))
            .track_focus(&self.branch_picker_focus)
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
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.branch_picker_open {
                    this.branch_picker_open = false;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let ks = &ev.keystroke;
                let key = ks.key.as_str();
                if key.eq_ignore_ascii_case("escape") {
                    this.branch_picker_open = false;
                    this.input.read(cx).focus_handle(cx).focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                } else if key.eq_ignore_ascii_case("down") {
                    let count = this.filtered_branches().len();
                    if count > 0 {
                        this.branch_picker_selected = (this.branch_picker_selected + 1) % count;
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("up") {
                    let count = this.filtered_branches().len();
                    if count > 0 {
                        this.branch_picker_selected =
                            (this.branch_picker_selected + count - 1) % count;
                        cx.notify();
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
                    let branches = this.filtered_branches();
                    if let Some(target) = branches
                        .get(this.branch_picker_selected.min(branches.len().saturating_sub(1)))
                        .cloned()
                    {
                        this.branch_picker_open = false;
                        if this.cached_git_branch.as_deref() != Some(target.as_str()) {
                            let escaped = crate::platform::escape_shell_arg(&target);
                            this.run_command(&format!("git switch -- {escaped}"), cx);
                        } else {
                            this.input.read(cx).focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                } else if key.eq_ignore_ascii_case("backspace") {
                    this.branch_picker_query.pop();
                    this.branch_picker_selected = 0;
                    cx.stop_propagation();
                    cx.notify();
                } else if !ks.modifiers.control
                    && !ks.modifiers.platform
                    && !ks.modifiers.alt
                    && let Some(ch) = ks.key_char.as_deref()
                    && !ch.is_empty()
                {
                    this.branch_picker_query.push_str(ch);
                    this.branch_picker_selected = 0;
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
                    .px(px(10.0))
                    .py(px(6.0))
                    .bg(self.theme.bg_surface)
                    .border_b_1()
                    .border_color(self.theme.border_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_secondary)
                            .truncate()
                            .child(if self.branch_picker_query.is_empty() {
                                "Switch Git Branch — type to filter…".to_string()
                            } else {
                                format!("Filter: {}│", self.branch_picker_query)
                            }),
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
            )
            .child(list)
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

fn hash_block_line(text: &str, runs: &[TextRun]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= 0xff;
    h = h.wrapping_mul(0x100000001b3);
    for r in runs {
        for b in (r.len as u64).to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        for b in [
            r.color.h.to_bits(),
            r.color.s.to_bits(),
            r.color.l.to_bits(),
            r.color.a.to_bits(),
            r.font.weight.0.to_bits(),
            r.font.style as u32,
            r.underline.is_some() as u32,
            r.strikethrough.is_some() as u32,
        ] {
            for bb in b.to_le_bytes() {
                h ^= bb as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        if let Some(bg) = r.background_color {
            for b in [bg.h.to_bits(), bg.s.to_bits(), bg.l.to_bits(), bg.a.to_bits()] {
                for bb in b.to_le_bytes() {
                    h ^= bb as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
            }
        } else {
            h ^= 0xaa;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

pub(crate) fn build_cached_block_text(
    lines: &[StyledLine],
    base_font: &Font,
    theme: &Theme,
    font_bits: u32,
    theme_epoch: u64,
) -> CachedBlockText {
    let total_bytes: usize = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.text.len()).sum::<usize>() + 1)
        .sum();
    let mut full_text = String::with_capacity(total_bytes);
    let mut cached_lines = Vec::with_capacity(lines.len());
    let mut line_ranges = Vec::with_capacity(lines.len());
    let link_color: Hsla = theme.accent_text.into();

    for (idx, line) in lines.iter().enumerate() {
        let byte_start = full_text.len();
        let line_bytes: usize = line.spans.iter().map(|s| s.text.len()).sum();
        let mut line_text = String::with_capacity(line_bytes);
        let mut runs = Vec::with_capacity(line.spans.len());

        for span in line.spans.iter() {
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
            let mut fg: Hsla = resolve_color(span.fg, true, theme);
            if span.dim {
                fg.a *= 0.65;
            }
            let bg: Option<Hsla> = span.bg.map(|c| resolve_color(c, false, theme));
            line_text.push_str(&span.text);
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
                strikethrough: span.strikethrough.then_some(StrikethroughStyle {
                    color: Some(fg),
                    thickness: px(1.0),
                }),
            });
        }

        let final_runs = if line_text.is_empty() {
            runs
        } else {
            let urls = find_url_ranges(&line_text);
            if urls.is_empty() {
                runs
            } else {
                overlay_link_underlines(&runs, &urls, link_color)
            }
        };

        full_text.push_str(&line_text);
        let byte_end = full_text.len();
        line_ranges.push((byte_start, byte_end));
        let line_hash = hash_block_line(&line_text, &final_runs);
        cached_lines.push(CachedBlockLine {
            byte_start,
            text: SharedString::from(line_text),
            runs: final_runs,
            line_hash,
        });

        if idx + 1 < lines.len() {
            full_text.push('\n');
        }
    }

    CachedBlockText {
        font_bits,
        theme_epoch,
        full_text: SharedString::from(full_text),
        lines: cached_lines,
        line_ranges: Arc::from(line_ranges),
    }
}

#[cfg(test)]
pub(crate) fn styled_block_to_gpui(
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
        for span in line.spans.iter() {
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
            let mut fg: Hsla = resolve_color(span.fg, true, theme);
            if span.dim {
                fg.a *= 0.65;
            }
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
                strikethrough: span.strikethrough.then_some(StrikethroughStyle {
                    color: Some(fg),
                    thickness: px(1.0),
                }),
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
        if self.is_deferred {
            self.ensure_spawned(cx);
        }
        if let Some(err) = self.spawn_error.clone() {
            return self.render_spawn_error_view(err, cx).into_any_element();
        }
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

pub(crate) fn overlay_run_backgrounds(
    runs: &[TextRun],
    overlays: &[(Range<usize>, Hsla)],
) -> Vec<TextRun> {
    let total_len: usize = runs.iter().map(|r| r.len).sum();
    if total_len == 0 || overlays.is_empty() {
        return runs.to_vec();
    }

    let mut sorted_overlays: Vec<(usize, usize, usize, Hsla)> = Vec::with_capacity(overlays.len());
    let mut cuts = Vec::with_capacity(runs.len() + overlays.len() * 2 + 2);
    cuts.push(0);
    let mut pos = 0usize;
    for r in runs {
        pos += r.len;
        cuts.push(pos);
    }
    for (orig_idx, (range, color)) in overlays.iter().enumerate() {
        let s = range.start.min(total_len);
        let e = range.end.min(total_len);
        if s < e {
            sorted_overlays.push((s, e, orig_idx, *color));
            cuts.push(s);
            cuts.push(e);
        }
    }
    if sorted_overlays.is_empty() {
        return runs.to_vec();
    }
    sorted_overlays.sort_unstable_by_key(|o| o.0);
    cuts.sort_unstable();
    cuts.dedup();

    let mut out = Vec::with_capacity(cuts.len().saturating_sub(1));
    let mut run_idx = 0usize;
    let mut run_end = runs[0].len;
    let mut next_ov = 0usize;
    let mut active: Vec<(usize, usize, Hsla)> = Vec::new();

    for win in cuts.windows(2) {
        let (s, e) = (win[0], win[1]);
        if s >= e {
            continue;
        }
        while run_idx + 1 < runs.len() && s >= run_end {
            run_idx += 1;
            run_end += runs[run_idx].len;
        }
        while next_ov < sorted_overlays.len() && sorted_overlays[next_ov].0 <= s {
            let (_, end, orig_idx, color) = sorted_overlays[next_ov];
            if end > s {
                active.push((end, orig_idx, color));
            }
            next_ov += 1;
        }
        active.retain(|&(end, _, _)| end > s);

        let mut r = runs[run_idx].clone();
        r.len = e - s;
        if let Some(&(_, _, color)) = active.iter().max_by_key(|a| a.1) {
            r.background_color = Some(color);
        }
        out.push(r);
    }
    out
}

pub(crate) fn find_case_insensitive_ranges(haystack: &str, needle: &str) -> Vec<Range<usize>> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    if needle.is_ascii() && haystack.is_ascii() {
        let hay = haystack.as_bytes();
        let ndl = needle.as_bytes();
        let n_len = ndl.len();
        if n_len > hay.len() {
            return Vec::new();
        }
        let first_lo = ndl[0].to_ascii_lowercase();
        let first_hi = ndl[0].to_ascii_uppercase();
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos + n_len <= hay.len() {
            let rel = if first_lo == first_hi {
                memchr::memchr(first_lo, &hay[pos..])
            } else {
                memchr::memchr2(first_lo, first_hi, &hay[pos..])
            };
            let Some(offset) = rel else {
                break;
            };
            let cand = pos + offset;
            if cand + n_len > hay.len() {
                break;
            }
            if hay[cand..cand + n_len].eq_ignore_ascii_case(ndl) {
                out.push(cand..cand + n_len);
                pos = cand + n_len;
            } else {
                pos = cand + 1;
            }
        }
        return out;
    }

    let needle_lower: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_lower.is_empty() {
        return Vec::new();
    }

    let mut folded = Vec::with_capacity(haystack.len());
    let mut orig_starts = Vec::with_capacity(haystack.len());
    let mut orig_ends = Vec::with_capacity(haystack.len());
    for (byte_idx, ch) in haystack.char_indices() {
        let end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            folded.push(lc);
            orig_starts.push(byte_idx);
            orig_ends.push(end);
        }
    }

    let n_len = needle_lower.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + n_len <= folded.len() {
        if folded[i..i + n_len] == needle_lower[..] {
            out.push(orig_starts[i]..orig_ends[i + n_len - 1]);
            i += n_len;
        } else {
            i += 1;
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DetectedLink {
    Url(String),
    FilePath { path: String, line: Option<usize> },
}

pub(crate) fn find_url_ranges(text: &str) -> Vec<Range<usize>> {
    if memchr::memmem::find(text.as_bytes(), b"://").is_none() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut offset = 0usize;
    for chunk in text.split_inclusive(char::is_whitespace) {
        let token = chunk.trim_end_matches(char::is_whitespace);
        if !token.is_empty() {
            let lead_trim = token
                .find(|c: char| !matches!(c, '(' | '[' | '{' | '<' | '\'' | '"'))
                .unwrap_or(token.len());
            let inner = &token[lead_trim..];
            if inner.starts_with("http://") || inner.starts_with("https://") {
                let trimmed = inner.trim_end_matches([
                    '.', ',', ';', ':', '!', '?', ')', ']', '}', '>', '\'', '"',
                ]);
                if trimmed.len() > 8 {
                    let s = offset + lead_trim;
                    ranges.push(s..s + trimmed.len());
                }
            }
        }
        offset += chunk.len();
    }
    ranges
}

pub(crate) fn detect_link_at_offset(text: &str, byte_offset: usize) -> Option<DetectedLink> {
    if text.is_empty() {
        return None;
    }
    let clamped = byte_offset.min(text.len());
    let start = text[..clamped]
        .rfind(char::is_whitespace)
        .map(|i| {
            let ch = text[i..].chars().next().unwrap();
            i + ch.len_utf8()
        })
        .unwrap_or(0);
    let end = text[clamped..]
        .find(char::is_whitespace)
        .map(|i| clamped + i)
        .unwrap_or(text.len());
    let raw = text[start..end].trim_start_matches(['(', '[', '{', '<', '\'', '"']);
    let cleaned = raw.trim_end_matches(['.', ',', ';', '!', '?', ')', ']', '}', '>', '\'', '"']);
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        let url = cleaned.trim_end_matches(':');
        return (url.len() > 8).then(|| DetectedLink::Url(url.to_string()));
    }

    // Parse optional `:line` or `:line:col` suffix.
    let mut path_part = cleaned;
    let mut line_num: Option<usize> = None;
    if let Some((before_last, last)) = cleaned.rsplit_once(':')
        && !last.is_empty()
        && last.bytes().all(|b| b.is_ascii_digit())
    {
        if let Some((before_prev, prev)) = before_last.rsplit_once(':')
            && !prev.is_empty()
            && prev.bytes().all(|b| b.is_ascii_digit())
        {
            path_part = before_prev;
            line_num = prev.parse().ok();
        } else {
            path_part = before_last;
            line_num = last.parse().ok();
        }
    }

    let has_sep = path_part.contains('/') || path_part.contains('\\');
    let has_ext = path_part
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && !ext.is_empty()
                && ext.len() <= 8
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                && ext.bytes().any(|b| b.is_ascii_alphabetic())
        });
    if (has_sep || has_ext) && !path_part.is_empty() && path_part != "." && path_part != ".." {
        Some(DetectedLink::FilePath {
            path: path_part.to_string(),
            line: line_num,
        })
    } else {
        None
    }
}

pub(crate) fn overlay_link_underlines(
    runs: &[TextRun],
    ranges: &[Range<usize>],
    link_color: Hsla,
) -> Vec<TextRun> {
    let total_len: usize = runs.iter().map(|r| r.len).sum();
    if total_len == 0 || ranges.is_empty() {
        return runs.to_vec();
    }
    let mut sorted_ranges: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    let mut cuts = Vec::with_capacity(runs.len() + ranges.len() * 2 + 2);
    cuts.push(0);
    let mut pos = 0usize;
    for r in runs {
        pos += r.len;
        cuts.push(pos);
    }
    let mut already_sorted = true;
    let mut prev_start = 0usize;
    for r in ranges {
        let s = r.start.min(total_len);
        let e = r.end.min(total_len);
        if s < e {
            if s < prev_start {
                already_sorted = false;
            }
            prev_start = s;
            sorted_ranges.push((s, e));
            cuts.push(s);
            cuts.push(e);
        }
    }
    if sorted_ranges.is_empty() {
        return runs.to_vec();
    }
    if !already_sorted {
        sorted_ranges.sort_unstable_by_key(|r| r.0);
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut out = Vec::with_capacity(cuts.len().saturating_sub(1));
    let mut run_idx = 0usize;
    let mut run_end = runs.first().map(|r| r.len).unwrap_or(0);
    let mut range_idx = 0usize;
    let mut active_end = 0usize;

    for w in cuts.windows(2) {
        let s = w[0];
        let e = w[1];
        if s >= e {
            continue;
        }
        while run_idx + 1 < runs.len() && s >= run_end {
            run_idx += 1;
            run_end += runs[run_idx].len;
        }
        while range_idx < sorted_ranges.len() && sorted_ranges[range_idx].0 <= s {
            active_end = active_end.max(sorted_ranges[range_idx].1);
            range_idx += 1;
        }
        let mut r = runs[run_idx].clone();
        r.len = e - s;
        if active_end >= e {
            r.color = link_color;
            r.underline = Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(link_color),
                wavy: false,
            });
        }
        out.push(r);
    }
    out
}

fn extract_raw_row_text_and_offset(
    st: &crate::terminal_engine::TerminalState,
    grid_line: i32,
    clicked_col: usize,
) -> Option<(String, usize)> {
    let grid = st.main_term.grid();
    let cols = grid.columns();
    let mut text = String::with_capacity(cols);
    let mut clicked_offset = 0usize;
    for col in 0..cols {
        let cell = &grid[Line(grid_line)][Column(col)];
        if col == clicked_col {
            clicked_offset = text.len();
        }
        if cell
            .flags
            .intersects(alacritty_terminal::term::cell::Flags::WIDE_CHAR_SPACER
                | alacritty_terminal::term::cell::Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        text.push(cell.c);
    }
    let trimmed_len = text.trim_end_matches(' ').len();
    text.truncate(trimmed_len);
    Some((text, clicked_offset.min(trimmed_len)))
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
                spans: Arc::from([StyledSpan {
                    text: "hello".to_string(),
                    fg: Color::Named(NamedColor::Foreground),
                    bg: None,
                    bold: true,
                    dim: true,
                    italic: false,
                    underline: false,
                    strikethrough: true,
                }]),
            },
            StyledLine {
                spans: Arc::from([]),
            },
            StyledLine {
                spans: Arc::from([StyledSpan {
                    text: "world".to_string(),
                    fg: Color::Named(NamedColor::Green),
                    bg: None,
                    bold: false,
                    dim: false,
                    italic: false,
                    underline: false,
                    strikethrough: false,
                }]),
            },
        ];
        let (text, runs) = styled_block_to_gpui(&lines, &base_font, &theme);
        assert_eq!(text, "hello\n\nworld");
        let run_bytes: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(run_bytes, text.len());
    }

    #[test]
    fn overlays_run_backgrounds_and_finds_unicode_case_insensitively() {
        let theme = Theme::default();
        let base = font(mono_font_family());
        let runs = vec![
            TextRun {
                len: 5,
                font: base.clone(),
                color: theme.text_primary.into(),
                ..Default::default()
            },
            TextRun {
                len: 6,
                font: base,
                color: theme.success.into(),
                ..Default::default()
            },
        ];
        let ov1: Hsla = gpui::rgba(0x11223344).into();
        let ov2: Hsla = gpui::rgba(0x55667788).into();
        let split = overlay_run_backgrounds(&runs, &[(2..8, ov1), (4..6, ov2)]);
        let total: usize = split.iter().map(|r| r.len).sum();
        assert_eq!(total, 11);
        assert_eq!(split.len(), 6);
        assert_eq!(split[0].background_color, None);
        assert_eq!(split[1].background_color, Some(ov1));
        assert_eq!(split[2].background_color, Some(ov2));
        assert_eq!(split[2].color, Hsla::from(theme.text_primary));
        assert_eq!(split[3].background_color, Some(ov2));
        assert_eq!(split[3].color, Hsla::from(theme.success));
        assert_eq!(split[4].background_color, Some(ov1));
        assert_eq!(split[5].background_color, None);

        let hay = "Hello 🚀 CAFÉ café hello";
        let ranges = find_case_insensitive_ranges(hay, "café");
        assert_eq!(ranges.len(), 2);
        assert_eq!(&hay[ranges[0].clone()], "CAFÉ");
        assert_eq!(&hay[ranges[1].clone()], "café");

        let turkish = "İstanbul test";
        let tr_ranges = find_case_insensitive_ranges(turkish, "test");
        assert_eq!(tr_ranges.len(), 1);
        assert_eq!(&turkish[tr_ranges[0].clone()], "test");
    }

    #[test]
    fn detects_urls_and_file_line_links_at_offset() {
        let line = "see (https://example.com/docs?a=1), or src/main.rs:42:5 and version 1.2";
        let urls = find_url_ranges(line);
        assert_eq!(urls.len(), 1);
        assert_eq!(&line[urls[0].clone()], "https://example.com/docs?a=1");

        let url_pos = line.find("example").unwrap();
        assert_eq!(
            detect_link_at_offset(line, url_pos),
            Some(DetectedLink::Url("https://example.com/docs?a=1".to_string()))
        );

        let file_pos = line.find("main.rs").unwrap();
        assert_eq!(
            detect_link_at_offset(line, file_pos),
            Some(DetectedLink::FilePath {
                path: "src/main.rs".to_string(),
                line: Some(42),
            })
        );

        let ver_pos = line.find("1.2").unwrap();
        assert_eq!(detect_link_at_offset(line, ver_pos), None);
    }

    #[test]
    fn visible_row_range_culls_offscreen_and_clamps_overscan() {
        assert_eq!(
            compute_visible_row_range(0.0, 200.0, 300.0, 600.0, 20.0, 10),
            None
        );
        assert_eq!(
            compute_visible_row_range(500.0, 700.0, 0.0, 400.0, 20.0, 10),
            None
        );
        assert_eq!(
            compute_visible_row_range(0.0, 10_000.0, 200.0, 400.0, 20.0, 500),
            Some(9..21)
        );
        assert_eq!(
            compute_visible_row_range(0.0, 100.0, 0.0, 400.0, 20.0, 5),
            Some(0..5)
        );
    }
}
