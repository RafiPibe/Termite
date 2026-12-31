//! GPU-accelerated raw terminal grid canvas element using GPUI.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as TermPoint};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{
    App, Bounds, Element, ElementId, Font, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, PaintQuad, Pixels, Point, ShapedLine, SharedString,
    StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, font, point, px,
    relative, rgba, size,
};
use parking_lot::Mutex;

use crate::terminal_engine::{TerminalEngine, TerminalState};
use crate::theme::{Theme, mono_font_family, resolve_color};

const MAX_CANVAS_ROW_CACHE: usize = 512;

#[derive(Clone, Copy, Debug)]
pub struct CanvasMetrics {
    pub origin: Point<Pixels>,
    pub cell_width: Pixels,
    pub line_height: Pixels,
    pub cols: usize,
    pub rows: usize,
}

type CellMetricsCache = Option<(u32, SharedString, Pixels, Pixels)>;

pub fn measure_cell_metrics(font_size_f32: f32, window: &mut Window) -> (Pixels, Pixels) {
    static CACHE: OnceLock<Mutex<CellMetricsCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let font_bits = font_size_f32.to_bits();
    let family = mono_font_family();

    {
        let guard = cache.lock();
        if let Some((cached_bits, ref cached_family, cell_w, line_h)) = *guard
            && cached_bits == font_bits
            && *cached_family == family
        {
            return (cell_w, line_h);
        }
    }

    let font_size = px(font_size_f32);
    let line_height = px((font_size_f32 * 1.4).ceil());
    let measure_run = TextRun {
        len: 1,
        font: font(family.clone()),
        color: Hsla::from(rgba(0xFFFFFFFF)),
        ..Default::default()
    };
    let cell_width = window
        .text_system()
        .shape_line(SharedString::from("M"), font_size, &[measure_run], None)
        .width
        .max(px(font_size_f32 * 0.6));

    *cache.lock() = Some((font_bits, family, cell_width, line_height));
    (cell_width, line_height)
}

#[derive(Clone, Copy, Debug)]
pub struct CachedBgQuad {
    pub start_col: usize,
    pub span_cols: usize,
    pub color: Hsla,
}

pub struct CachedSegment {
    pub start_col: usize,
    pub shaped: ShapedLine,
}

pub struct CachedCanvasRow {
    pub bg_quads: Vec<CachedBgQuad>,
    pub segments: Vec<CachedSegment>,
}

pub struct CanvasRowCache {
    font_bits: u32,
    font_family: SharedString,
    theme_epoch: u64,
    cell_width_bits: u32,
    line_height_bits: u32,
    cols: usize,
    entries: HashMap<u64, Arc<CachedCanvasRow>>,
}

impl Default for CanvasRowCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasRowCache {
    pub fn new() -> Self {
        Self {
            font_bits: 0,
            font_family: SharedString::from(""),
            theme_epoch: 0,
            cell_width_bits: 0,
            line_height_bits: 0,
            cols: 0,
            entries: HashMap::new(),
        }
    }

    pub fn invalidate(&mut self) {
        self.entries.clear();
    }

    pub fn ensure_params(
        &mut self,
        font_bits: u32,
        font_family: &SharedString,
        theme_epoch: u64,
        cell_width_bits: u32,
        line_height_bits: u32,
        cols: usize,
    ) {
        if self.font_bits != font_bits
            || self.font_family != *font_family
            || self.theme_epoch != theme_epoch
            || self.cell_width_bits != cell_width_bits
            || self.line_height_bits != line_height_bits
            || self.cols != cols
            || self.entries.len() > MAX_CANVAS_ROW_CACHE
        {
            self.entries.clear();
            self.font_bits = font_bits;
            self.font_family = font_family.clone();
            self.theme_epoch = theme_epoch;
            self.cell_width_bits = cell_width_bits;
            self.line_height_bits = line_height_bits;
            self.cols = cols;
        }
    }

    pub fn get(&self, row_hash: u64) -> Option<Arc<CachedCanvasRow>> {
        self.entries.get(&row_hash).cloned()
    }

    pub fn insert(&mut self, row_hash: u64, row: Arc<CachedCanvasRow>) {
        if self.entries.len() >= MAX_CANVAS_ROW_CACHE {
            self.entries.clear();
        }
        self.entries.insert(row_hash, row);
    }
}

pub(crate) struct RawRowSegment {
    pub(crate) start_col: usize,
    pub(crate) text: String,
    pub(crate) runs: Vec<TextRun>,
    pub(crate) is_wide: bool,
    pub(crate) has_decoration: bool,
}

pub(crate) struct RowBuildData {
    pub(crate) row: usize,
    pub(crate) hash: u64,
    pub(crate) bg_quads: Vec<CachedBgQuad>,
    pub(crate) segments: Vec<RawRowSegment>,
}

pub(crate) struct CanvasRowsFrame {
    pub(crate) hits: Vec<(usize, Arc<CachedCanvasRow>)>,
    pub(crate) misses: Vec<RowBuildData>,
    pub(crate) overlay_quads: Vec<PaintQuad>,
    pub(crate) cursor_quad: Option<PaintQuad>,
    pub(crate) cursor_outline: Option<(Bounds<Pixels>, Hsla)>,
}

#[inline]
fn fnv1a_byte(h: &mut u64, b: u8) {
    *h ^= b as u64;
    *h = h.wrapping_mul(0x100000001b3);
}

#[inline]
fn fnv1a_u32(h: &mut u64, v: u32) {
    for b in v.to_le_bytes() {
        fnv1a_byte(h, b);
    }
}

#[inline]
fn hash_ansi_color(h: &mut u64, color: Color) {
    match color {
        Color::Named(nc) => {
            fnv1a_byte(h, 0);
            fnv1a_byte(h, nc as u8);
        }
        Color::Indexed(idx) => {
            fnv1a_byte(h, 1);
            fnv1a_byte(h, idx);
        }
        Color::Spec(rgb) => {
            fnv1a_byte(h, 2);
            fnv1a_byte(h, rgb.r);
            fnv1a_byte(h, rgb.g);
            fnv1a_byte(h, rgb.b);
        }
    }
}

#[inline]
fn cell_is_visually_empty(cell: &Cell, is_selected: bool) -> bool {
    !is_selected
        && cell.c == ' '
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell.flags.intersects(
            Flags::INVERSE
                | Flags::ALL_UNDERLINES
                | Flags::STRIKEOUT
                | Flags::WIDE_CHAR_SPACER
                | Flags::LEADING_WIDE_CHAR_SPACER,
        )
        && cell.zerowidth().is_none_or(|z| z.is_empty())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_canvas_rows_cached(
    state: &TerminalState,
    origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    rows: usize,
    cols: usize,
    base_font: &Font,
    theme: &Theme,
    default_bg: Hsla,
    search_matches: &[(i32, usize, usize)],
    active_match: Option<(i32, usize, usize)>,
    focused: bool,
    cursor_color: Hsla,
    mut lookup_hit: impl FnMut(u64) -> Option<Arc<CachedCanvasRow>>,
) -> CanvasRowsFrame {
    let mut hits: Vec<(usize, Arc<CachedCanvasRow>)> = Vec::with_capacity(rows);
    let mut misses: Vec<RowBuildData> = Vec::new();
    let mut overlay_quads: Vec<PaintQuad> = Vec::new();
    let mut cursor_quad: Option<PaintQuad> = None;
    let mut cursor_outline: Option<(Bounds<Pixels>, Hsla)> = None;

    let match_bg: Hsla = rgba(0xF59E0B44).into();
    let active_match_bg: Hsla = rgba(0xF59E0B99).into();

    let (display_offset, cursor, selection) = {
        let content = state.main_term.renderable_content();
        (
            content.display_offset as i32,
            content.cursor,
            content.selection,
        )
    };
    let grid = state.main_term.grid();
    let grid_rows = grid.screen_lines().min(rows);
    let grid_cols = grid.columns().min(cols);
    let selection_bg: Hsla = theme.selection.into();

    for row in 0..grid_rows {
        let grid_line = row as i32 - display_offset;
        let line = Line(grid_line);
        let grid_row = &grid[line];
        let row_may_have_sel = selection.is_some_and(|sel| sel.start.line <= line && line <= sel.end.line);

        let mut h: u64 = 0xcbf29ce484222325;
        let mut has_non_empty = false;
        let mut last_non_empty = 0usize;

        for col in 0..grid_cols {
            let cell = &grid_row[Column(col)];
            let is_selected = row_may_have_sel
                && selection.is_some_and(|sel| sel.contains(TermPoint::new(line, Column(col))));
            if !cell_is_visually_empty(cell, is_selected) {
                has_non_empty = true;
                last_non_empty = col + 1;
            }
            fnv1a_u32(&mut h, cell.c as u32);
            hash_ansi_color(&mut h, cell.fg);
            hash_ansi_color(&mut h, cell.bg);
            fnv1a_u32(&mut h, cell.flags.bits() as u32);
            fnv1a_byte(&mut h, is_selected as u8);
            if let Some(extras) = cell.zerowidth()
                && !extras.is_empty()
            {
                for &zw in extras {
                    fnv1a_u32(&mut h, zw as u32);
                }
                fnv1a_byte(&mut h, 0xff);
            }
        }

        if !has_non_empty {
            continue;
        }

        if let Some(cached) = lookup_hit(h) {
            hits.push((row, cached));
            continue;
        }

        let mut bg_quads: Vec<CachedBgQuad> = Vec::new();
        let mut segments: Vec<RawRowSegment> = Vec::new();

        let mut open_bg: Option<(usize, usize, Hsla)> = None;
        let mut open_seg_col: Option<usize> = None;
        let mut open_seg_cols: usize = 0;
        let mut open_seg_text = String::new();
        let mut open_seg_runs: Vec<TextRun> = Vec::new();
        let mut open_seg_dec = false;
        let mut cur_run_style: Option<RunStyleKey> = None;
        let mut cur_run_len = 0usize;

        let flush_bg = |open_bg: &mut Option<(usize, usize, Hsla)>, quads: &mut Vec<CachedBgQuad>| {
            if let Some((start_col, span_cols, color)) = open_bg.take() {
                quads.push(CachedBgQuad {
                    start_col,
                    span_cols,
                    color,
                });
            }
        };

        let flush_seg = |open_seg_col: &mut Option<usize>,
                         open_seg_cols: &mut usize,
                         open_seg_text: &mut String,
                         open_seg_runs: &mut Vec<TextRun>,
                         open_seg_dec: &mut bool,
                         cur_run_style: &mut Option<RunStyleKey>,
                         cur_run_len: &mut usize,
                         segments: &mut Vec<RawRowSegment>| {
            if let Some(prev) = cur_run_style.take()
                && *cur_run_len > 0
            {
                open_seg_runs.push(build_text_run(base_font, prev, *cur_run_len));
                *cur_run_len = 0;
            }
            if let Some(seg_col) = open_seg_col.take() {
                let text = std::mem::take(open_seg_text);
                let runs = std::mem::take(open_seg_runs);
                let has_decoration = *open_seg_dec;
                *open_seg_dec = false;
                *open_seg_cols = 0;
                segments.push(RawRowSegment {
                    start_col: seg_col,
                    text,
                    runs,
                    is_wide: false,
                    has_decoration,
                });
            }
        };

        for col in 0..last_non_empty {
            let cell = &grid_row[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }

            let is_wide = cell.flags.contains(Flags::WIDE_CHAR);
            let span_cols = if is_wide { 2usize } else { 1usize };

            let is_selected = row_may_have_sel
                && selection.is_some_and(|sel| sel.contains(TermPoint::new(line, Column(col))));
            let inverse = cell.flags.contains(Flags::INVERSE);

            let mut fg_color = resolve_color(cell.fg, true, theme);
            let mut bg_color = resolve_color(cell.bg, false, theme);
            let mut has_bg = cell.bg != Color::Named(NamedColor::Background);

            if inverse {
                std::mem::swap(&mut fg_color, &mut bg_color);
                has_bg = true;
            }
            if cell.flags.contains(Flags::DIM) {
                fg_color.a *= 0.65;
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg_color = if has_bg { bg_color } else { default_bg };
            }
            if is_selected {
                bg_color = selection_bg;
                has_bg = true;
            }

            if has_bg {
                match open_bg {
                    Some((start, len, color)) if start + len == col && color == bg_color => {
                        open_bg = Some((start, len + span_cols, color));
                    }
                    _ => {
                        flush_bg(&mut open_bg, &mut bg_quads);
                        open_bg = Some((col, span_cols, bg_color));
                    }
                }
            } else {
                flush_bg(&mut open_bg, &mut bg_quads);
            }

            let bold = cell.flags.contains(Flags::BOLD);
            let italic = cell.flags.contains(Flags::ITALIC);
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
            let strikeout = cell.flags.contains(Flags::STRIKEOUT);
            let has_dec = underline || strikeout;

            let key = RunStyleKey {
                color: fg_color,
                bold,
                italic,
                underline,
                strikeout,
            };

            if is_wide {
                flush_seg(
                    &mut open_seg_col,
                    &mut open_seg_cols,
                    &mut open_seg_text,
                    &mut open_seg_runs,
                    &mut open_seg_dec,
                    &mut cur_run_style,
                    &mut cur_run_len,
                    &mut segments,
                );
                let mut text = String::with_capacity(4);
                text.push(cell.c);
                if let Some(extras) = cell.zerowidth() {
                    for &zw in extras {
                        text.push(zw);
                    }
                }
                let len = text.len();
                segments.push(RawRowSegment {
                    start_col: col,
                    text,
                    runs: vec![build_text_run(base_font, key, len)],
                    is_wide: true,
                    has_decoration: has_dec,
                });
            } else {
                if let Some(seg_col) = open_seg_col {
                    let expected_col = seg_col + open_seg_cols;
                    if col != expected_col {
                        flush_seg(
                            &mut open_seg_col,
                            &mut open_seg_cols,
                            &mut open_seg_text,
                            &mut open_seg_runs,
                            &mut open_seg_dec,
                            &mut cur_run_style,
                            &mut cur_run_len,
                            &mut segments,
                        );
                    }
                }
                if open_seg_col.is_none() {
                    open_seg_col = Some(col);
                    open_seg_cols = 0;
                }
                let start_len = open_seg_text.len();
                open_seg_text.push(cell.c);
                if let Some(extras) = cell.zerowidth() {
                    for &zw in extras {
                        open_seg_text.push(zw);
                    }
                }
                let added = open_seg_text.len() - start_len;
                open_seg_cols += 1;
                open_seg_dec |= has_dec;

                if cur_run_style == Some(key) {
                    cur_run_len += added;
                } else {
                    if let Some(prev) = cur_run_style.take()
                        && cur_run_len > 0
                    {
                        open_seg_runs.push(build_text_run(base_font, prev, cur_run_len));
                    }
                    cur_run_style = Some(key);
                    cur_run_len = added;
                }
            }
        }

        flush_bg(&mut open_bg, &mut bg_quads);
        flush_seg(
            &mut open_seg_col,
            &mut open_seg_cols,
            &mut open_seg_text,
            &mut open_seg_runs,
            &mut open_seg_dec,
            &mut cur_run_style,
            &mut cur_run_len,
            &mut segments,
        );

        misses.push(RowBuildData {
            row,
            hash: h,
            bg_quads,
            segments,
        });
    }

    // Search match highlight quads layered above cell backgrounds.
    for &(m_line, m_start, m_end) in search_matches {
        let row_i = m_line + display_offset;
        if row_i < 0 || row_i as usize >= rows || m_end <= m_start {
            continue;
        }
        let is_active = active_match == Some((m_line, m_start, m_end));
        let x = origin.x + cell_width * m_start as f32;
        let y = origin.y + line_height * row_i as f32;
        let w = cell_width * (m_end - m_start) as f32;
        overlay_quads.push(fill(
            Bounds::new(point(x, y), size(w, line_height)),
            if is_active { active_match_bg } else { match_bg },
        ));
    }

    // Cursor
    if cursor.shape != CursorShape::Hidden {
        let c_row = cursor.point.line.0 + display_offset;
        if c_row >= 0 && (c_row as usize) < rows {
            let cx_pos = origin.x + cell_width * cursor.point.column.0 as f32;
            let cy_pos = origin.y + line_height * c_row as f32;
            let rect = match cursor.shape {
                CursorShape::Beam => Bounds::new(point(cx_pos, cy_pos), size(px(2.0), line_height)),
                CursorShape::Underline => Bounds::new(
                    point(cx_pos, cy_pos + line_height - px(2.0)),
                    size(cell_width, px(2.0)),
                ),
                CursorShape::HollowBlock | CursorShape::Block | CursorShape::Hidden => {
                    Bounds::new(point(cx_pos, cy_pos), size(cell_width, line_height))
                }
            };
            if focused && cursor.shape != CursorShape::HollowBlock {
                let mut c = cursor_color;
                if cursor.shape == CursorShape::Block {
                    c.a = 0.45;
                }
                cursor_quad = Some(fill(rect, c));
            } else {
                cursor_outline = Some((rect, cursor_color));
            }
        }
    }

    CanvasRowsFrame {
        hits,
        misses,
        overlay_quads,
        cursor_quad,
        cursor_outline,
    }
}

pub struct TerminalCanvas {
    pub engine: Arc<TerminalEngine>,
    pub font_size: f32,
    pub theme: Theme,
    pub theme_epoch: u64,
    pub focused: bool,
    pub metrics_out: Arc<Mutex<Option<CanvasMetrics>>>,
    pub row_cache: Arc<Mutex<CanvasRowCache>>,
    pub search_matches: Vec<(i32, usize, usize)>,
    pub active_match: Option<(i32, usize, usize)>,
}

pub struct CanvasPrepaint {
    lines: Vec<(Pixels, Pixels, ShapedLine)>,
    bg_quads: Vec<PaintQuad>,
    cursor_quad: Option<PaintQuad>,
    cursor_outline: Option<(Bounds<Pixels>, Hsla)>,
    line_height: Pixels,
}

impl Element for TerminalCanvas {
    type RequestLayoutState = ();
    type PrepaintState = CanvasPrepaint;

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
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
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
        let font_size = px(self.font_size);
        let font_bits = self.font_size.to_bits();
        let family = mono_font_family();
        let (cell_width, line_height) = measure_cell_metrics(self.font_size, window);
        let base_font = font(family.clone());
        let default_bg: Hsla = self.theme.bg_pane.into();
        let cursor_color: Hsla = self.theme.cursor.into();

        let pad_x = px(10.0);
        let pad_y = px(8.0);
        let inner_w = (bounds.size.width - pad_x * 2.0).max(px(40.0));
        let inner_h = (bounds.size.height - pad_y * 2.0).max(px(40.0));
        let cols = (f32::from(inner_w) / f32::from(cell_width)).floor().max(10.0) as usize;
        let rows = (f32::from(inner_h) / f32::from(line_height)).floor().max(3.0) as usize;

        self.engine.resize(cols, rows);

        let origin = point(bounds.left() + pad_x, bounds.top() + pad_y);
        *self.metrics_out.lock() = Some(CanvasMetrics {
            origin,
            cell_width,
            line_height,
            cols,
            rows,
        });

        let frame = {
            let mut cache = self.row_cache.lock();
            cache.ensure_params(
                font_bits,
                &family,
                self.theme_epoch,
                f32::from(cell_width).to_bits(),
                f32::from(line_height).to_bits(),
                cols,
            );
            let st = self.engine.state.lock();
            collect_canvas_rows_cached(
                &st,
                origin,
                cell_width,
                line_height,
                rows,
                cols,
                &base_font,
                &self.theme,
                default_bg,
                &self.search_matches,
                self.active_match,
                self.focused,
                cursor_color,
                |hash| cache.get(hash),
            )
        };

        let mut bg_quads = Vec::with_capacity(frame.overlay_quads.len() + rows);
        let mut shaped_lines = Vec::with_capacity(rows);

        let emit_cached_row = |row: usize,
                               cached: &CachedCanvasRow,
                               bg_quads: &mut Vec<PaintQuad>,
                               shaped_lines: &mut Vec<(Pixels, Pixels, ShapedLine)>| {
            let y = origin.y + line_height * row as f32;
            for q in &cached.bg_quads {
                let x = origin.x + cell_width * q.start_col as f32;
                bg_quads.push(fill(
                    Bounds::new(point(x, y), size(cell_width * q.span_cols as f32, line_height)),
                    q.color,
                ));
            }
            for seg in &cached.segments {
                let x = origin.x + cell_width * seg.start_col as f32;
                shaped_lines.push((x, y, seg.shaped.clone()));
            }
        };

        for (row, cached) in frame.hits {
            emit_cached_row(row, &cached, &mut bg_quads, &mut shaped_lines);
        }

        if !frame.misses.is_empty() {
            let mut newly_cached = Vec::with_capacity(frame.misses.len());
            for miss in frame.misses {
                let mut segments = Vec::with_capacity(miss.segments.len());
                for seg in miss.segments {
                    if seg.text.trim().is_empty() && !seg.has_decoration {
                        continue;
                    }
                    let force_w = if seg.is_wide { None } else { Some(cell_width) };
                    let shaped = window.text_system().shape_line(
                        SharedString::from(seg.text),
                        font_size,
                        &seg.runs,
                        force_w,
                    );
                    segments.push(CachedSegment {
                        start_col: seg.start_col,
                        shaped,
                    });
                }
                let cached = Arc::new(CachedCanvasRow {
                    bg_quads: miss.bg_quads,
                    segments,
                });
                emit_cached_row(miss.row, &cached, &mut bg_quads, &mut shaped_lines);
                newly_cached.push((miss.hash, cached));
            }
            let mut cache = self.row_cache.lock();
            for (hash, cached) in newly_cached {
                cache.insert(hash, cached);
            }
        }

        // Layer search match quads above cell backgrounds.
        bg_quads.extend(frame.overlay_quads);

        CanvasPrepaint {
            lines: shaped_lines,
            bg_quads,
            cursor_quad: frame.cursor_quad,
            cursor_outline: frame.cursor_outline,
            line_height,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for quad in prepaint.bg_quads.drain(..) {
            window.paint_quad(quad);
        }

        if let Some(cursor) = prepaint.cursor_quad.take() {
            window.paint_quad(cursor);
        }

        if let Some((rect, color)) = prepaint.cursor_outline.take() {
            let t = px(1.0);
            window.paint_quad(fill(Bounds::new(rect.origin, size(rect.size.width, t)), color));
            window.paint_quad(fill(
                Bounds::new(point(rect.left(), rect.bottom() - t), size(rect.size.width, t)),
                color,
            ));
            window.paint_quad(fill(Bounds::new(rect.origin, size(t, rect.size.height)), color));
            window.paint_quad(fill(
                Bounds::new(point(rect.right() - t, rect.top()), size(t, rect.size.height)),
                color,
            ));
        }

        let line_height = prepaint.line_height;
        for (x, y, line) in prepaint.lines.drain(..) {
            let _ = line.paint(point(x, y), line_height, TextAlign::Left, None, window, cx);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RunStyleKey {
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
}

fn build_text_run(base_font: &Font, key: RunStyleKey, len: usize) -> TextRun {
    let mut f = base_font.clone();
    if key.bold {
        f.weight = FontWeight::BOLD;
    }
    if key.italic {
        f.style = FontStyle::Italic;
    }
    TextRun {
        len,
        font: f,
        color: key.color,
        background_color: None,
        underline: key.underline.then_some(UnderlineStyle {
            color: Some(key.color),
            thickness: px(1.0),
            wavy: false,
        }),
        strikethrough: key.strikeout.then_some(StrikethroughStyle {
            color: Some(key.color),
            thickness: px(1.0),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::grid::Scroll;

    #[test]
    fn collects_wide_and_combining_segments_and_hits_row_cache_on_scroll() {
        let mut st = TerminalState::new_headless(40, 6);
        let payload = "line1 e\u{0301} 日本\r\nline2 ok\r\nline3 ok\r\nline4 ok\r\nline5 ok\r\nline6 ok\r\nline7 ok";
        st.apply_bytes(payload.as_bytes());
        st.main_term.scroll_display(Scroll::Delta(1));

        let theme = Theme::default();
        let base_font = font(mono_font_family());
        let default_bg: Hsla = theme.bg_pane.into();
        let cursor_color: Hsla = theme.cursor.into();
        let mut seen_hashes = std::collections::HashSet::new();

        let first = collect_canvas_rows_cached(
            &st,
            point(px(0.0), px(0.0)),
            px(8.0),
            px(18.0),
            6,
            40,
            &base_font,
            &theme,
            default_bg,
            &[],
            None,
            true,
            cursor_color,
            |_| None,
        );
        assert_eq!(first.misses.len(), 6);
        let wide_row = first
            .misses
            .iter()
            .find(|r| r.segments.iter().any(|s| s.is_wide))
            .expect("expected wide char segment");
        assert!(wide_row.segments.iter().any(|s| s.text.contains("e\u{0301}")));
        assert!(wide_row.segments.iter().any(|s| s.is_wide && s.text == "日"));
        for m in &first.misses {
            seen_hashes.insert(m.hash);
        }

        // Scroll back 1 line: 5 of 6 rows match previously seen hashes.
        st.main_term.scroll_display(Scroll::Delta(-1));
        let dummy = Arc::new(CachedCanvasRow {
            bg_quads: Vec::new(),
            segments: Vec::new(),
        });
        let second = collect_canvas_rows_cached(
            &st,
            point(px(0.0), px(0.0)),
            px(8.0),
            px(18.0),
            6,
            40,
            &base_font,
            &theme,
            default_bg,
            &[],
            None,
            true,
            cursor_color,
            |h| seen_hashes.contains(&h).then(|| dummy.clone()),
        );
        assert_eq!(second.hits.len(), 5);
        assert_eq!(second.misses.len(), 1);
    }
}
