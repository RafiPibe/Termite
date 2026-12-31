//! Deterministic `--release` microbenchmark suite for Termite's hot paths.
//!
//! Run with:
//! `cargo test --release run_all_perf_benchmarks -- --ignored --nocapture`

use std::collections::HashMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::grid::Scroll;
use gpui::{Hsla, font, point, px, rgba};

use crate::osc::{OscScanner, OscSlice};
use crate::pane::{
    build_cached_block_text, compute_visible_row_range, find_case_insensitive_ranges,
    overlay_link_underlines, overlay_run_backgrounds,
};
use crate::terminal_canvas::{CachedCanvasRow, collect_canvas_rows_cached};
use crate::terminal_engine::{StyledLine, TerminalState};
use crate::theme::{Theme, mono_font_family};

fn make_mixed_pty_payload(target_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(target_bytes + 512);
    let mut line_no = 0usize;
    while out.len() < target_bytes {
        if line_no % 500 == 0 {
            out.extend_from_slice(b"\x1b]7;file://localhost/Users/dev/project\x07");
        }
        let line = format!(
            "\x1b[32mINFO\x1b[0m [worker-{:02}] processed request id={line_no:06} latency=1.24ms url=https://example.com/api/v1/items/{line_no}\r\n",
            line_no % 8
        );
        out.extend_from_slice(line.as_bytes());
        line_no += 1;
    }
    out.truncate(target_bytes);
    out
}

fn make_alt_screen_payload(target_bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(target_bytes + 1024);
    out.extend_from_slice(b"\x1b]133;C\x07\x1b[?1049h");
    let mut frame = 0usize;
    while out.len() < target_bytes {
        out.extend_from_slice(b"\x1b[H");
        for row in 1..=20 {
            let line = format!(
                "\x1b[{row};1H\x1b[36m{:03}\x1b[0m \x1b[33mfn\x1b[0m tick_{frame}_{row}(val: usize) -> usize {{ val + {row} }}\x1b[K",
                row + (frame % 40)
            );
            out.extend_from_slice(line.as_bytes());
        }
        frame += 1;
    }
    out.truncate(target_bytes);
    out
}

fn make_colored_block_lines(num_lines: usize, block_idx: usize) -> Vec<StyledLine> {
    let mut lines = Vec::with_capacity(num_lines);
    for row in 0..num_lines {
        let s = if row % 17 == 0 {
            format!(
                "ERROR [block={block_idx:02} row={row:03}] connection timeout https://docs.example.com/err/{row} retrying now"
            )
        } else if row % 11 == 0 {
            format!(
                "warning [block={block_idx:02} row={row:03}] slow query took 142ms on table events_{} partition_{}",
                row % 6,
                block_idx % 4
            )
        } else {
            format!(
                "INFO  [block={block_idx:02} row={row:03}] handling item={} status=ok payload_bytes={}",
                row * 7 + block_idx,
                256 + (row % 512)
            )
        };
        lines.push(StyledLine::from_plain(s));
    }
    lines
}

fn make_160col_burst(start_line: usize, line_count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(line_count * 192);
    for i in 0..line_count {
        let n = start_line + i;
        let line = format!(
            "\x1b[38;5;{}m[{n:05}]\x1b[0m \x1b[1;32mOK\x1b[0m path=/src/engine/module_{:02}/worker_{:02}.rs fn=process_batch_{n:05} elapsed_us={:04} checksum={:016x} status=complete_ok_padding_text\r\n",
            31 + (n % 200),
            n % 24,
            n % 12,
            100 + (n % 900),
            (n as u64).wrapping_mul(0x9E3779B97F4A7C15)
        );
        out.extend_from_slice(line.as_bytes());
    }
    out
}

fn bench_osc_scan_20mb() {
    let payload = make_mixed_pty_payload(20 * 1024 * 1024);

    let mut scanner = OscScanner::new();
    let t0 = Instant::now();
    let mut bytes_seen = 0usize;
    let mut events_seen = 0usize;
    for chunk in payload.chunks(65536) {
        scanner.scan_chunks(chunk, |item| match item {
            OscSlice::Bytes(b) => bytes_seen += b.len(),
            OscSlice::Event(_) => events_seen += 1,
        });
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mb_s = (payload.len() as f64 / (1024.0 * 1024.0)) / (ms / 1000.0);
    black_box((bytes_seen, events_seen));
    println!(
        "BENCH osc_scan_20mb: {ms:.2} ms ({mb_s:.1} MB/s) bytes={bytes_seen} events={events_seen}"
    );
}

fn bench_pty_ingest_alt_screen_10mb() {
    let payload = make_alt_screen_payload(10 * 1024 * 1024);
    let mut st = TerminalState::new_headless(160, 48);
    let mut scanner = OscScanner::new();
    let t0 = Instant::now();
    for chunk in payload.chunks(65536) {
        scanner.scan_chunks(chunk, |item| match item {
            OscSlice::Bytes(b) => st.apply_bytes(b),
            OscSlice::Event(ev) => st.apply_osc_event(ev),
        });
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mb_s = (payload.len() as f64 / (1024.0 * 1024.0)) / (ms / 1000.0);
    black_box(st.raw_bytes_received);
    println!("BENCH pty_ingest_alt_screen_10mb: {ms:.2} ms ({mb_s:.1} MB/s)");
}

fn bench_live_block_snapshot_60f() {
    // Subcase A: 1,900 lines (< MAX_BLOCK_LINES) streamed in 60 bursts.
    let mut st = TerminalState::new_headless(160, 40);
    let mut scanner = OscScanner::new();
    scanner.scan_chunks(b"\x1b]133;C\x07", |item| match item {
        OscSlice::Bytes(b) => st.apply_bytes(b),
        OscSlice::Event(ev) => st.apply_osc_event(ev),
    });
    let pre = make_160col_burst(0, 700);
    for chunk in pre.chunks(65536) {
        scanner.scan_chunks(chunk, |item| match item {
            OscSlice::Bytes(b) => st.apply_bytes(b),
            OscSlice::Event(ev) => st.apply_osc_event(ev),
        });
    }
    let bursts: Vec<Vec<u8>> = (0..60)
        .map(|f| make_160col_burst(700 + f * 20, 20))
        .collect();
    let t0 = Instant::now();
    let mut total_lines = 0usize;
    for burst in &bursts {
        for chunk in burst.chunks(65536) {
            scanner.scan_chunks(chunk, |item| match item {
                OscSlice::Bytes(b) => st.apply_bytes(b),
                OscSlice::Event(ev) => st.apply_osc_event(ev),
            });
        }
        let (lines, _trunc) = st.force_live_snapshot();
        total_lines += lines.len();
    }
    let ms_a = t0.elapsed().as_secs_f64() * 1000.0;
    black_box(total_lines);
    println!("BENCH live_block_snapshot_1900_60f: {ms_a:.2} ms total_lines={total_lines}");

    // Subcase B: Overflow (> 2,000 lines) streamed in 60 bursts.
    let mut st_ov = TerminalState::new_headless(160, 40);
    let mut scanner_ov = OscScanner::new();
    scanner_ov.scan_chunks(b"\x1b]133;C\x07", |item| match item {
        OscSlice::Bytes(b) => st_ov.apply_bytes(b),
        OscSlice::Event(ev) => st_ov.apply_osc_event(ev),
    });
    let pre_ov = make_160col_burst(0, 2200);
    for chunk in pre_ov.chunks(65536) {
        scanner_ov.scan_chunks(chunk, |item| match item {
            OscSlice::Bytes(b) => st_ov.apply_bytes(b),
            OscSlice::Event(ev) => st_ov.apply_osc_event(ev),
        });
    }
    let ov_bursts: Vec<Vec<u8>> = (0..60)
        .map(|f| make_160col_burst(2200 + f * 5, 5))
        .collect();
    let t1 = Instant::now();
    let mut ov_lines = 0usize;
    for burst in &ov_bursts {
        for chunk in burst.chunks(65536) {
            scanner_ov.scan_chunks(chunk, |item| match item {
                OscSlice::Bytes(b) => st_ov.apply_bytes(b),
                OscSlice::Event(ev) => st_ov.apply_osc_event(ev),
            });
        }
        let (lines, _trunc) = st_ov.force_live_snapshot();
        ov_lines += lines.len();
    }
    let ms_b = t1.elapsed().as_secs_f64() * 1000.0;
    black_box(ov_lines);
    println!("BENCH live_block_snapshot_overflow_60f: {ms_b:.2} ms total_lines={ov_lines}");
}

fn bench_canvas_grid_200x60_120f() {
    let mut st = TerminalState::new_headless(200, 60);
    let mut scanner = OscScanner::new();
    let content = make_160col_burst(0, 400);
    for chunk in content.chunks(65536) {
        scanner.scan_chunks(chunk, |item| match item {
            OscSlice::Bytes(b) => st.apply_bytes(b),
            OscSlice::Event(ev) => st.apply_osc_event(ev),
        });
    }
    let theme = Theme::default();
    let base_font = font(mono_font_family());
    let default_bg: Hsla = theme.bg_pane.into();
    let cursor_color: Hsla = theme.cursor.into();
    let cell_w = px(8.0);
    let line_h = px(20.0);
    let origin = point(px(10.0), px(8.0));
    let mut row_cache: HashMap<u64, Arc<CachedCanvasRow>> = HashMap::new();

    let t0 = Instant::now();
    let mut seg_count = 0usize;
    let mut row_builds = 0usize;
    let mut row_hits = 0usize;
    for frame in 0..120 {
        let delta = if frame % 2 == 0 { 1 } else { -1 };
        st.main_term.scroll_display(Scroll::Delta(delta));
        let res = collect_canvas_rows_cached(
            &st,
            origin,
            cell_w,
            line_h,
            60,
            200,
            &base_font,
            &theme,
            default_bg,
            &[],
            None,
            true,
            cursor_color,
            |h| row_cache.get(&h).cloned(),
        );
        row_hits += res.hits.len();
        row_builds += res.misses.len();
        for miss in res.misses {
            seg_count += miss.segments.len();
            row_cache.insert(
                miss.hash,
                Arc::new(CachedCanvasRow {
                    bg_quads: miss.bg_quads,
                    segments: Vec::new(),
                }),
            );
        }
        black_box((
            res.overlay_quads.len(),
            res.cursor_quad.is_some(),
            res.cursor_outline.is_some(),
        ));
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    black_box(seg_count);
    println!(
        "BENCH canvas_grid_200x60_120f: {ms:.2} ms row_builds={row_builds} row_hits={row_hits} segs={seg_count}"
    );
}

fn bench_find_and_overlays() {
    let blocks: Vec<String> = (0..40)
        .map(|b| {
            make_colored_block_lines(500, b)
                .iter()
                .map(StyledLine::plain_text)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect();

    let t0 = Instant::now();
    let mut hits = 0usize;
    for text in &blocks {
        hits += find_case_insensitive_ranges(text, "ERROR").len();
        hits += find_case_insensitive_ranges(text, "warning").len();
    }
    let find_ms = t0.elapsed().as_secs_f64() * 1000.0;
    black_box(hits);
    println!("BENCH find_40_blocks: {find_ms:.2} ms hits={hits}");

    let base_font = font(mono_font_family());
    let runs: Vec<gpui::TextRun> = (0..1000)
        .map(|i| gpui::TextRun {
            len: 10,
            font: base_font.clone(),
            color: if i % 2 == 0 {
                rgba(0xFFFFFFFF).into()
            } else {
                rgba(0x93C5FDFF).into()
            },
            ..Default::default()
        })
        .collect();
    let overlays: Vec<(std::ops::Range<usize>, Hsla)> = (0..400)
        .map(|i| {
            let s = i * 24;
            (s..s + 8, rgba(0xF59E0B44).into())
        })
        .collect();
    let link_ranges: Vec<std::ops::Range<usize>> = (0..400)
        .map(|i| {
            let s = i * 24 + 2;
            s..s + 14
        })
        .collect();
    let link_color: Hsla = rgba(0x60A5FAFF).into();

    let t1 = Instant::now();
    let mut out_runs = 0usize;
    for _ in 0..60 {
        let linked = overlay_link_underlines(&runs, &link_ranges, link_color);
        let final_runs = overlay_run_backgrounds(&linked, &overlays);
        out_runs += final_runs.len();
    }
    let ov_ms = t1.elapsed().as_secs_f64() * 1000.0;
    black_box(out_runs);
    println!("BENCH overlays_1000_runs_400_ov_60f: {ov_ms:.2} ms out_runs={out_runs}");
}

fn bench_blocks_frame_prep_40x500_60f() {
    let theme = Theme::default();
    let base_font = font(mono_font_family());
    let blocks: Vec<Vec<StyledLine>> = (0..40).map(|b| make_colored_block_lines(500, b)).collect();
    let cached: Vec<_> = blocks
        .iter()
        .map(|lines| build_cached_block_text(lines, &base_font, &theme, 13.0f32.to_bits(), 0))
        .collect();

    let line_h = 20.0f32;
    let viewport_h = 800.0f32;
    let block_h = 500.0 * line_h;
    let mask_top = 39.0 * block_h + (block_h - viewport_h);
    let mask_bottom = mask_top + viewport_h;

    let t0 = Instant::now();
    let mut lines_shaped_total = 0usize;
    let mut runs_total = 0usize;
    for _frame in 0..60 {
        for (idx, b) in cached.iter().enumerate() {
            let top = idx as f32 * block_h;
            let bottom = top + block_h;
            if let Some(vis) =
                compute_visible_row_range(top, bottom, mask_top, mask_bottom, line_h, b.lines.len())
            {
                for row in vis {
                    lines_shaped_total += 1;
                    runs_total += b.lines[row].runs.len();
                }
            }
        }
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let lines_per_frame = lines_shaped_total / 60;
    black_box(runs_total);
    println!(
        "BENCH blocks_frame_prep_40x500_60f: {ms:.2} ms lines_per_frame={lines_per_frame} runs_total={runs_total}"
    );
}

#[test]
#[ignore]
fn run_all_perf_benchmarks() {
    bench_osc_scan_20mb();
    bench_pty_ingest_alt_screen_10mb();
    bench_live_block_snapshot_60f();
    bench_canvas_grid_200x60_120f();
    bench_find_and_overlays();
    bench_blocks_frame_prep_40x500_60f();
}
