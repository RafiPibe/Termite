//! GPU-accelerated raw terminal grid canvas element using GPUI.

use std::sync::Arc;

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{
    App, Bounds, Element, ElementId, Font, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, PaintQuad, Pixels, Point, ShapedLine, SharedString,
    StrikethroughStyle, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, font, point, px,
    relative, size,
};

use crate::terminal_engine::TerminalEngine;
use crate::theme::{Theme, mono_font_family, resolve_color};

pub struct TerminalCanvas {
    pub engine: Arc<TerminalEngine>,
    pub font_size: f32,
    pub theme: Theme,
    pub focused: bool,
}

pub struct CanvasPrepaint {
    lines: Vec<(Pixels, ShapedLine)>,
    bg_quads: Vec<PaintQuad>,
    cursor_quad: Option<PaintQuad>,
    cursor_outline: Option<(Bounds<Pixels>, Hsla)>,
    line_height: Pixels,
    origin: Point<Pixels>,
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
        let line_height = px((self.font_size * 1.4).ceil());
        let base_font = font(mono_font_family());
        let default_fg: Hsla = self.theme.text_primary.into();
        let default_bg: Hsla = self.theme.bg_pane.into();
        let cursor_color: Hsla = self.theme.cursor.into();

        // Measure monospace cell width.
        let measure_run = TextRun {
            len: 1,
            font: base_font.clone(),
            color: default_fg,
            ..Default::default()
        };
        let cell_width = window
            .text_system()
            .shape_line(SharedString::from("M"), font_size, &[measure_run], None)
            .width
            .max(px(self.font_size * 0.6));

        let pad_x = px(10.0);
        let pad_y = px(8.0);
        let inner_w = (bounds.size.width - pad_x * 2.0).max(px(40.0));
        let inner_h = (bounds.size.height - pad_y * 2.0).max(px(40.0));
        let cols = (f32::from(inner_w) / f32::from(cell_width)).floor().max(10.0) as usize;
        let rows = (f32::from(inner_h) / f32::from(line_height)).floor().max(3.0) as usize;

        self.engine.resize(cols, rows);

        let origin = point(bounds.left() + pad_x, bounds.top() + pad_y);

        let mut row_texts: Vec<String> = vec![String::new(); rows];
        let mut row_runs: Vec<Vec<TextRun>> = vec![Vec::new(); rows];
        let mut bg_quads: Vec<PaintQuad> = Vec::new();
        let mut cursor_quad: Option<PaintQuad> = None;
        let mut cursor_outline: Option<(Bounds<Pixels>, Hsla)> = None;

        {
            let st = self.engine.state.lock();
            let content = st.main_term.renderable_content();
            let display_offset = content.display_offset as i32;
            let cursor = content.cursor;
            let selection = content.selection;

            let mut cur_run_style: Vec<Option<RunStyleKey>> = vec![None; rows];
            let mut cur_run_len: Vec<usize> = vec![0; rows];

            for indexed in content.display_iter {
                let row_i = indexed.point.line.0 + display_offset;
                if row_i < 0 || row_i as usize >= rows {
                    continue;
                }
                let row = row_i as usize;
                let col = indexed.point.column.0;
                let cell = indexed.cell;

                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }

                let is_wide = cell.flags.contains(Flags::WIDE_CHAR);
                let cell_w = if is_wide { cell_width * 2.0 } else { cell_width };
                let x = origin.x + cell_width * col as f32;
                let y = origin.y + line_height * row as f32;

                let is_selected = selection.is_some_and(|sel| sel.contains(indexed.point));
                let inverse = cell.flags.contains(Flags::INVERSE);

                let mut fg_color = resolve_color(cell.fg, true, &self.theme);
                let mut bg_color = resolve_color(cell.bg, false, &self.theme);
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
                    bg_color = self.theme.selection.into();
                    has_bg = true;
                }

                if has_bg {
                    bg_quads.push(fill(Bounds::new(point(x, y), size(cell_w, line_height)), bg_color));
                }

                let bold = cell.flags.contains(Flags::BOLD);
                let italic = cell.flags.contains(Flags::ITALIC);
                let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
                let strikeout = cell.flags.contains(Flags::STRIKEOUT);

                let key = RunStyleKey {
                    color: fg_color,
                    bold,
                    italic,
                    underline,
                    strikeout,
                };

                let ch = cell.c;
                let start_len = row_texts[row].len();
                row_texts[row].push(ch);
                if let Some(extras) = cell.zerowidth() {
                    for &zw in extras {
                        row_texts[row].push(zw);
                    }
                }
                let added = row_texts[row].len() - start_len;

                if cur_run_style[row] == Some(key) {
                    cur_run_len[row] += added;
                } else {
                    if let Some(prev) = cur_run_style[row].take()
                        && cur_run_len[row] > 0
                    {
                        row_runs[row].push(build_text_run(&base_font, prev, cur_run_len[row]));
                    }
                    cur_run_style[row] = Some(key);
                    cur_run_len[row] = added;
                }
            }

            for row in 0..rows {
                if let Some(prev) = cur_run_style[row].take()
                    && cur_run_len[row] > 0
                {
                    row_runs[row].push(build_text_run(&base_font, prev, cur_run_len[row]));
                }
            }

            // Cursor
            if cursor.shape != CursorShape::Hidden {
                let c_row = cursor.point.line.0 + display_offset;
                if c_row >= 0 && (c_row as usize) < rows {
                    let cx_pos = origin.x + cell_width * cursor.point.column.0 as f32;
                    let cy_pos = origin.y + line_height * c_row as f32;
                    let rect = match cursor.shape {
                        CursorShape::Beam => {
                            Bounds::new(point(cx_pos, cy_pos), size(px(2.0), line_height))
                        }
                        CursorShape::Underline => Bounds::new(
                            point(cx_pos, cy_pos + line_height - px(2.0)),
                            size(cell_width, px(2.0)),
                        ),
                        CursorShape::HollowBlock | CursorShape::Block | CursorShape::Hidden => {
                            Bounds::new(point(cx_pos, cy_pos), size(cell_width, line_height))
                        }
                    };
                    if self.focused && cursor.shape != CursorShape::HollowBlock {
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
        }

        let mut shaped_lines = Vec::with_capacity(rows);
        for (row, (text, runs)) in row_texts.into_iter().zip(row_runs).enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let y = origin.y + line_height * row as f32;
            let shaped = window
                .text_system()
                .shape_line(SharedString::from(text), font_size, &runs, Some(cell_width));
            shaped_lines.push((y, shaped));
        }

        CanvasPrepaint {
            lines: shaped_lines,
            bg_quads,
            cursor_quad,
            cursor_outline,
            line_height,
            origin,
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
        let x = prepaint.origin.x;
        for (y, line) in prepaint.lines.drain(..) {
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
