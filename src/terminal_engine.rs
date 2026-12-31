//! Core PTY + alacritty_terminal + CommandBlock engine.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(all(test, unix))]
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, VoidListener};
use alacritty_terminal::grid::{Dimensions, Grid, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use portable_pty::{Child, MasterPty, PtySize, native_pty_system};

use crate::osc::{OscEvent, OscScanner, OscSlice};
use crate::shell_integration;

const MAX_BLOCKS: usize = 200;
const MAX_BLOCK_LINES: usize = 2_000;
const MAIN_SCROLLBACK: usize = 5_000;
const PTY_WRITE_QUEUE_CAP: usize = 256;
const PTY_WRITE_CHUNK_BYTES: usize = 16 * 1024;
const LIVE_SNAPSHOT_MIN_INTERVAL: Duration = Duration::from_millis(33);
const LIVE_STREAMING_TAIL_LINES: usize = 250;

#[derive(Clone, Copy, Debug)]
pub struct GridSize {
    pub columns: usize,
    pub screen_lines: usize,
}

impl GridSize {
    pub fn new(columns: usize, screen_lines: usize) -> Self {
        Self {
            columns: columns.max(10),
            screen_lines: screen_lines.max(3),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

#[derive(Clone, Debug)]
pub struct StyledSpan {
    pub text: String,
    pub fg: Color,
    pub bg: Option<Color>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

#[derive(Clone, Debug)]
pub struct StyledLine {
    pub spans: Arc<[StyledSpan]>,
}

impl StyledLine {
    pub fn from_plain(text: String) -> Self {
        if text.is_empty() {
            return Self {
                spans: Arc::from([]),
            };
        }
        Self {
            spans: Arc::from([StyledSpan {
                text,
                fg: Color::Named(NamedColor::Foreground),
                bg: None,
                bold: false,
                dim: false,
                italic: false,
                underline: false,
                strikethrough: false,
            }]),
        }
    }

    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        for span in self.spans.iter() {
            s.push_str(&span.text);
        }
        s
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockStatus {
    Running,
    Completed {
        exit_code: Option<i32>,
        duration_ms: u64,
    },
}

#[derive(Clone, Debug)]
pub struct CommandBlock {
    pub id: u64,
    pub command: String,
    pub cwd: String,
    pub started_at: Instant,
    pub status: BlockStatus,
    pub collapsed: bool,
    pub lines: Arc<[StyledLine]>,
    pub truncated_lines: usize,
    pub used_alt_screen: bool,
}

impl CommandBlock {
    pub fn plain_output(&self) -> String {
        self.lines
            .iter()
            .map(StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Default)]
struct EventInbox {
    title: Option<String>,
    pending_clipboard: Vec<String>,
}

#[derive(Clone)]
pub struct TermEventProxy {
    write_tx: SyncSender<Vec<u8>>,
    inbox: Arc<Mutex<EventInbox>>,
    wakeup_tx: async_channel::Sender<()>,
}

impl EventListener for TermEventProxy {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                // Non-blocking enqueue so PTY responses never stall or deadlock under state locks.
                let _ = self.write_tx.try_send(text.into_bytes());
            }
            Event::Title(title) => {
                self.inbox.lock().title = Some(title);
                let _ = self.wakeup_tx.try_send(());
            }
            Event::ResetTitle => {
                self.inbox.lock().title = Some(String::new());
                let _ = self.wakeup_tx.try_send(());
            }
            Event::ClipboardStore(_, text) => {
                self.inbox.lock().pending_clipboard.push(text);
                let _ = self.wakeup_tx.try_send(());
            }
            Event::Wakeup => {
                let _ = self.wakeup_tx.try_send(());
            }
            _ => {}
        }
    }
}

pub struct TerminalState {
    pub main_term: Term<TermEventProxy>,
    main_processor: Processor,
    active_block_term: Option<(Term<VoidListener>, Processor)>,
    pub capture_blocks: bool,
    live_dirty: bool,
    live_throttled: bool,
    last_live_snapshot_at: Option<Instant>,
    cached_live_snapshot: (Arc<[StyledLine]>, usize),
    live_history_lines: Vec<StyledLine>,
    live_extracted_history: usize,
    live_cache_cols: usize,
    live_cache_screen: usize,
    pub blocks: Vec<CommandBlock>,
    next_block_id: u64,
    pub shell_ready: bool,
    pub integration_active: bool,
    pub supports_integration: bool,
    pub raw_bytes_received: usize,
    pub submitted_without_integration: bool,
    pending_command_line: Option<String>,
    pending_submitted_command: Option<String>,
    pub cwd: String,
    pub title: String,
    pub shell_name: String,
    pub exited: bool,
    pub cols: usize,
    pub rows: usize,
    pub block_epoch: u64,
    inbox: Arc<Mutex<EventInbox>>,
}

impl TerminalState {
    #[cfg(test)]
    pub(crate) fn new_headless(cols: usize, rows: usize) -> Self {
        let (write_tx, _write_rx) = mpsc::sync_channel::<Vec<u8>>(64);
        let (wakeup_tx, _wakeup_rx) = async_channel::bounded(1);
        let inbox = Arc::new(Mutex::new(EventInbox::default()));
        let proxy = TermEventProxy {
            write_tx,
            inbox: inbox.clone(),
            wakeup_tx,
        };
        let term_config = Config {
            scrolling_history: MAIN_SCROLLBACK,
            ..Default::default()
        };
        let grid_size = GridSize::new(cols, rows);
        let main_term = Term::new(term_config, &grid_size, proxy);
        Self {
            main_term,
            main_processor: Processor::new(),
            active_block_term: None,
            capture_blocks: true,
            live_dirty: false,
            live_throttled: false,
            last_live_snapshot_at: None,
            cached_live_snapshot: (Arc::from([]), 0),
            live_history_lines: Vec::new(),
            live_extracted_history: 0,
            live_cache_cols: cols.max(10),
            live_cache_screen: rows.max(3),
            blocks: Vec::new(),
            next_block_id: 1,
            shell_ready: false,
            integration_active: false,
            supports_integration: true,
            raw_bytes_received: 0,
            submitted_without_integration: false,
            pending_command_line: None,
            pending_submitted_command: None,
            cwd: String::new(),
            title: String::new(),
            shell_name: "sh".to_string(),
            exited: false,
            cols: cols.max(10),
            rows: rows.max(3),
            block_epoch: 0,
            inbox,
        }
    }

    #[cfg(test)]
    pub(crate) fn force_live_snapshot(&mut self) -> (Arc<[StyledLine]>, usize) {
        self.last_live_snapshot_at = None;
        self.running_block_snapshot()
    }

    pub(crate) fn apply_bytes(&mut self, bytes: &[u8]) {
        self.raw_bytes_received = self.raw_bytes_received.saturating_add(bytes.len());
        self.main_processor.advance(&mut self.main_term, bytes);
        let alt_active = self.main_term.mode().contains(TermMode::ALT_SCREEN);
        if alt_active {
            if self.active_block_term.is_some()
                && let Some(last) = self.blocks.last_mut()
                && matches!(last.status, BlockStatus::Running)
            {
                last.used_alt_screen = true;
            }
            return;
        }
        if self.capture_blocks
            && let Some((block_term, block_proc)) = &mut self.active_block_term
        {
            block_proc.advance(block_term, bytes);
            self.live_dirty = true;
            if block_term.mode().contains(TermMode::ALT_SCREEN)
                && let Some(last) = self.blocks.last_mut()
                && matches!(last.status, BlockStatus::Running)
            {
                last.used_alt_screen = true;
            }
        }
    }

    fn drain_inbox(&mut self) {
        let mut inbox = self.inbox.lock();
        if let Some(title) = inbox.title.take() {
            self.title = title;
        }
    }

    pub fn take_pending_clipboard(&self) -> Vec<String> {
        let mut inbox = self.inbox.lock();
        std::mem::take(&mut inbox.pending_clipboard)
    }

    pub(crate) fn apply_osc_event(&mut self, ev: OscEvent) {
        match ev {
            OscEvent::PromptStart => {
                self.integration_active = true;
                self.shell_ready = true;
                // Safety fallback: if a previous block was left running without 133;D, close it.
                if self.active_block_term.is_some() {
                    self.finalize_active_block(None);
                }
            }
            OscEvent::PromptEnd => {
                self.integration_active = true;
            }
            OscEvent::Cwd(cwd) => {
                if !cwd.is_empty() {
                    self.cwd = cwd;
                }
            }
            OscEvent::CommandLine(cmd) => {
                self.integration_active = true;
                self.pending_command_line = Some(cmd);
            }
            OscEvent::CommandExecuted => {
                self.integration_active = true;
                self.shell_ready = false;
                if self.active_block_term.is_some() {
                    self.finalize_active_block(None);
                }
                let cmd = self
                    .pending_command_line
                    .take()
                    .or_else(|| self.pending_submitted_command.take())
                    .unwrap_or_default();
                self.pending_submitted_command = None;

                let id = self.next_block_id;
                self.next_block_id += 1;
                self.blocks.push(CommandBlock {
                    id,
                    command: cmd,
                    cwd: self.cwd.clone(),
                    started_at: Instant::now(),
                    status: BlockStatus::Running,
                    collapsed: false,
                    lines: Arc::from([]),
                    truncated_lines: 0,
                    used_alt_screen: self.main_term.mode().contains(TermMode::ALT_SCREEN),
                });
                if self.blocks.len() > MAX_BLOCKS {
                    let excess = self.blocks.len() - MAX_BLOCKS;
                    self.blocks.drain(0..excess);
                }

                if self.capture_blocks {
                    let config = Config {
                        scrolling_history: MAX_BLOCK_LINES,
                        ..Default::default()
                    };
                    let size = GridSize::new(self.cols, self.rows);
                    self.active_block_term =
                        Some((Term::new(config, &size, VoidListener), Processor::new()));
                } else {
                    self.active_block_term = None;
                }
                self.reset_live_cache();
                self.block_epoch += 1;
            }
            OscEvent::CommandFinished { exit_code } => {
                self.integration_active = true;
                self.finalize_active_block(exit_code);
                self.shell_ready = true;
            }
        }
    }

    fn finalize_active_block(&mut self, exit_code: Option<i32>) {
        let active = self.active_block_term.take();
        if let Some(block) = self.blocks.last_mut()
            && matches!(block.status, BlockStatus::Running)
        {
            let duration_ms = block.started_at.elapsed().as_millis() as u64;
            if let Some((term, _)) = active {
                if term.mode().contains(TermMode::ALT_SCREEN) {
                    block.used_alt_screen = true;
                }
                let (lines, truncated) = extract_term_lines(&term, MAX_BLOCK_LINES);
                block.lines = Arc::from(lines);
                block.truncated_lines = truncated;
            }
            block.status = BlockStatus::Completed {
                exit_code,
                duration_ms,
            };
            self.reset_live_cache();
            self.block_epoch += 1;
        }
    }

    fn reset_live_cache(&mut self) {
        self.live_dirty = false;
        self.live_throttled = false;
        self.last_live_snapshot_at = None;
        self.cached_live_snapshot = (Arc::from([]), 0);
        self.live_history_lines.clear();
        self.live_extracted_history = 0;
        self.live_cache_cols = self.cols;
        self.live_cache_screen = self.rows;
    }

    pub fn needs_live_refresh(&self) -> bool {
        self.live_dirty || self.live_throttled
    }

    pub fn running_block_snapshot(&mut self) -> (Arc<[StyledLine]>, usize) {
        if self.live_dirty {
            if !self.cached_live_snapshot.0.is_empty()
                && let Some(last) = self.last_live_snapshot_at
                && last.elapsed() < LIVE_SNAPSHOT_MIN_INTERVAL
            {
                self.live_throttled = true;
                return self.cached_live_snapshot.clone();
            }
            if let Some((term, _)) = &self.active_block_term {
                let grid = term.grid();
                let total = grid.total_lines();
                let screen = grid.screen_lines();
                let history = total.saturating_sub(screen);
                let cols = grid.columns();

                if history < MAX_BLOCK_LINES {
                    if cols != self.live_cache_cols
                        || screen != self.live_cache_screen
                        || history < self.live_extracted_history
                    {
                        self.live_history_lines.clear();
                        self.live_extracted_history = 0;
                        self.live_cache_cols = cols;
                        self.live_cache_screen = screen;
                    }
                    let delta = history - self.live_extracted_history;
                    if delta > 0 {
                        self.live_history_lines.reserve(delta);
                        for i in (1..=delta).rev() {
                            self.live_history_lines
                                .push(extract_single_row(grid, -(i as i32), cols));
                        }
                        self.live_extracted_history = history;
                    }
                    let mut screen_lines = Vec::with_capacity(screen);
                    for row in 0..screen {
                        screen_lines.push(extract_single_row(grid, row as i32, cols));
                    }

                    let total_len = self.live_history_lines.len() + screen_lines.len();
                    let line_is_empty = |idx: usize| -> bool {
                        if idx < self.live_history_lines.len() {
                            self.live_history_lines[idx].spans.is_empty()
                        } else {
                            screen_lines[idx - self.live_history_lines.len()]
                                .spans
                                .is_empty()
                        }
                    };

                    let mut last_idx = total_len;
                    while last_idx > 0 && line_is_empty(last_idx - 1) {
                        last_idx -= 1;
                    }
                    if last_idx == 0 {
                        self.cached_live_snapshot = (Arc::from([]), 0);
                    } else {
                        let mut first_idx = 0usize;
                        while first_idx < last_idx && line_is_empty(first_idx) {
                            first_idx += 1;
                        }
                        let non_empty_len = last_idx - first_idx;
                        let truncated = non_empty_len.saturating_sub(MAX_BLOCK_LINES);
                        let start_idx = first_idx + truncated;
                        let mut combined = Vec::with_capacity(last_idx - start_idx);
                        for idx in start_idx..last_idx {
                            if idx < self.live_history_lines.len() {
                                combined.push(self.live_history_lines[idx].clone());
                            } else {
                                combined.push(screen_lines[idx - self.live_history_lines.len()].clone());
                            }
                        }
                        self.cached_live_snapshot = (Arc::from(combined), truncated);
                    }
                } else {
                    if !self.live_history_lines.is_empty() {
                        self.live_history_lines.clear();
                        self.live_extracted_history = 0;
                    }
                    let (lines, truncated) = extract_term_lines(term, LIVE_STREAMING_TAIL_LINES);
                    self.cached_live_snapshot = (Arc::from(lines), truncated);
                }
            } else {
                self.cached_live_snapshot = (Arc::from([]), 0);
            }
            self.last_live_snapshot_at = Some(Instant::now());
            self.live_dirty = false;
            self.live_throttled = false;
        }
        self.cached_live_snapshot.clone()
    }

    pub fn is_running(&self) -> bool {
        self.blocks
            .last()
            .is_some_and(|b| matches!(b.status, BlockStatus::Running))
    }

    pub fn is_alt_screen(&self) -> bool {
        self.main_term.mode().contains(TermMode::ALT_SCREEN)
    }

    pub fn app_cursor_mode(&self) -> bool {
        self.main_term.mode().contains(TermMode::APP_CURSOR)
    }

    pub fn bracketed_paste_mode(&self) -> bool {
        self.main_term.mode().contains(TermMode::BRACKETED_PASTE)
    }
}

#[inline]
fn row_active_end_col(row: &Row<Cell>, cols: usize) -> usize {
    for col_idx in (0..cols).rev() {
        let cell = &row[Column(col_idx)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let inverse = cell.flags.contains(Flags::INVERSE);
        let bg = if inverse { cell.fg } else { cell.bg };
        let has_bg = bg != Color::Named(NamedColor::Background);
        let has_dec = cell
            .flags
            .intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
        let has_zw = cell.zerowidth().is_some_and(|z| !z.is_empty());
        let is_blank = cell.flags.contains(Flags::HIDDEN) || cell.c == ' ';
        if !is_blank || has_bg || has_dec || has_zw {
            return col_idx + 1;
        }
    }
    0
}

fn extract_single_row(grid: &Grid<Cell>, line_idx: i32, cols: usize) -> StyledLine {
    let row = &grid[Line(line_idx)];
    let active_end = row_active_end_col(row, cols);
    if active_end == 0 {
        return StyledLine {
            spans: Arc::from([]),
        };
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    struct SpanStyle {
        fg: Color,
        bg: Option<Color>,
        bold: bool,
        dim: bool,
        italic: bool,
        underline: bool,
        strikethrough: bool,
    }

    let mut spans: Vec<StyledSpan> = Vec::with_capacity(4);
    let mut cur_text = String::with_capacity(active_end.min(128));
    let mut cur_style: Option<SpanStyle> = None;

    for col_idx in 0..active_end {
        let cell = &row[Column(col_idx)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }

        let inverse = cell.flags.contains(Flags::INVERSE);
        let mut fg = cell.fg;
        let mut bg = cell.bg;
        if inverse {
            std::mem::swap(&mut fg, &mut bg);
        }
        let bg_opt = if bg == Color::Named(NamedColor::Background) {
            None
        } else {
            Some(bg)
        };
        let style = SpanStyle {
            fg,
            bg: bg_opt,
            bold: cell.flags.contains(Flags::BOLD),
            dim: cell.flags.contains(Flags::DIM),
            italic: cell.flags.contains(Flags::ITALIC),
            underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
            strikethrough: cell.flags.contains(Flags::STRIKEOUT),
        };
        let hidden = cell.flags.contains(Flags::HIDDEN);

        let ch = if hidden { ' ' } else { cell.c };
        if cur_style == Some(style) {
            cur_text.push(ch);
        } else {
            if let Some(prev) = cur_style.take()
                && !cur_text.is_empty()
            {
                spans.push(StyledSpan {
                    text: std::mem::take(&mut cur_text),
                    fg: prev.fg,
                    bg: prev.bg,
                    bold: prev.bold,
                    dim: prev.dim,
                    italic: prev.italic,
                    underline: prev.underline,
                    strikethrough: prev.strikethrough,
                });
            }
            cur_style = Some(style);
            cur_text.push(ch);
        }

        if !hidden
            && let Some(extras) = cell.zerowidth()
        {
            for &zw in extras {
                cur_text.push(zw);
            }
        }
    }

    if let Some(prev) = cur_style
        && !cur_text.is_empty()
    {
        spans.push(StyledSpan {
            text: cur_text,
            fg: prev.fg,
            bg: prev.bg,
            bold: prev.bold,
            dim: prev.dim,
            italic: prev.italic,
            underline: prev.underline,
            strikethrough: prev.strikethrough,
        });
    }

    StyledLine {
        spans: Arc::from(spans),
    }
}

pub fn extract_term_lines<T>(term: &Term<T>, max_lines: usize) -> (Vec<StyledLine>, usize) {
    let grid = term.grid();
    let total = grid.total_lines();
    let screen = grid.screen_lines();
    let history = total.saturating_sub(screen);
    let cols = grid.columns();
    if total == 0 || max_lines == 0 {
        return (Vec::new(), 0);
    }

    let first_line = -(history as i32);
    let last_line = screen as i32 - 1;

    let mut effective_last = None;
    for line_idx in (first_line..=last_line).rev() {
        if row_active_end_col(&grid[Line(line_idx)], cols) > 0 {
            effective_last = Some(line_idx);
            break;
        }
    }
    let Some(effective_last_line) = effective_last else {
        return (Vec::new(), 0);
    };

    let mut effective_first = effective_last_line;
    for line_idx in first_line..=effective_last_line {
        if row_active_end_col(&grid[Line(line_idx)], cols) > 0 {
            effective_first = line_idx;
            break;
        }
    }

    let non_empty_len = (effective_last_line - effective_first + 1) as usize;
    let (start_line, truncated) = if non_empty_len > max_lines {
        let drop_count = non_empty_len - max_lines;
        (effective_last_line - max_lines as i32 + 1, drop_count)
    } else {
        (effective_first, 0)
    };

    let out_len = (effective_last_line - start_line + 1) as usize;
    let mut lines = Vec::with_capacity(out_len);
    for line_idx in start_line..=effective_last_line {
        lines.push(extract_single_row(grid, line_idx, cols));
    }
    (lines, truncated)
}

pub struct TerminalEngine {
    pub state: Arc<Mutex<TerminalState>>,
    last_cols: AtomicUsize,
    last_rows: AtomicUsize,
    write_tx: SyncSender<Vec<u8>>,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    child: Mutex<Option<Box<dyn Child + Send>>>,
    #[cfg(all(test, unix))]
    reader_exited: Arc<AtomicBool>,
    pub wakeup_rx: async_channel::Receiver<()>,
}

impl TerminalEngine {
    #[allow(dead_code)]
    pub fn spawn(cwd: Option<&Path>, cols: usize, rows: usize) -> Result<Self> {
        Self::spawn_with_shell(cwd, None, cols, rows)
    }

    pub(crate) fn spawn_with_shell(
        cwd: Option<&Path>,
        shell_override: Option<&str>,
        cols: usize,
        rows: usize,
    ) -> Result<Self> {
        let cols = cols.max(10);
        let rows = rows.max(3);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows as u16,
                cols: cols as u16,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open PTY")?;

        let (cmd, shell_path) =
            shell_integration::configure_command_for_shell(cwd, shell_override);
        let initial_cwd = cwd
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .unwrap_or_else(shell_integration::default_cwd)
            .to_string_lossy()
            .into_owned();

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn shell inside PTY")?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let mut writer = pair
            .master
            .take_writer()
            .context("failed to take PTY writer")?;
        let (write_tx, write_rx) = mpsc::sync_channel::<Vec<u8>>(PTY_WRITE_QUEUE_CAP);
        std::thread::Builder::new()
            .name("termite-pty-writer".to_string())
            .spawn(move || {
                while let Ok(chunk) = write_rx.recv() {
                    if writer.write_all(&chunk).is_err() {
                        break;
                    }
                    while let Ok(next) = write_rx.try_recv() {
                        if writer.write_all(&next).is_err() {
                            return;
                        }
                    }
                    if writer.flush().is_err() {
                        break;
                    }
                }
            })
            .context("failed to spawn PTY writer thread")?;
        let master: Arc<Mutex<Box<dyn MasterPty + Send>>> = Arc::new(Mutex::new(pair.master));

        let (wakeup_tx, wakeup_rx) = async_channel::bounded(1);
        let inbox = Arc::new(Mutex::new(EventInbox::default()));

        let proxy = TermEventProxy {
            write_tx: write_tx.clone(),
            inbox: inbox.clone(),
            wakeup_tx: wakeup_tx.clone(),
        };

        let term_config = Config {
            scrolling_history: MAIN_SCROLLBACK,
            ..Default::default()
        };
        let grid_size = GridSize::new(cols, rows);
        let main_term = Term::new(term_config, &grid_size, proxy);

        let shell_name = Path::new(&shell_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("shell")
            .to_string();
        let supports_integration = matches!(
            shell_integration::detect_shell_kind(&shell_path),
            shell_integration::ShellKind::Zsh
                | shell_integration::ShellKind::Bash
                | shell_integration::ShellKind::Fish
                | shell_integration::ShellKind::PowerShell
        );

        let state = Arc::new(Mutex::new(TerminalState {
            main_term,
            main_processor: Processor::new(),
            active_block_term: None,
            capture_blocks: true,
            live_dirty: false,
            live_throttled: false,
            last_live_snapshot_at: None,
            cached_live_snapshot: (Arc::from([]), 0),
            live_history_lines: Vec::new(),
            live_extracted_history: 0,
            live_cache_cols: cols,
            live_cache_screen: rows,
            blocks: Vec::new(),
            next_block_id: 1,
            shell_ready: false,
            integration_active: false,
            supports_integration,
            raw_bytes_received: 0,
            submitted_without_integration: false,
            pending_command_line: None,
            pending_submitted_command: None,
            cwd: initial_cwd,
            title: String::new(),
            shell_name,
            exited: false,
            cols,
            rows,
            block_epoch: 0,
            inbox,
        }));

        let reader_state = state.clone();
        let reader_wakeup = wakeup_tx;
        #[cfg(all(test, unix))]
        let reader_exited = Arc::new(AtomicBool::new(false));
        #[cfg(all(test, unix))]
        let reader_exited_flag = reader_exited.clone();
        std::thread::Builder::new()
            .name("termite-pty-reader".to_string())
            .spawn(move || {
                let mut buf = vec![0u8; 65536];
                let mut scanner = OscScanner::new();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            {
                                let mut st = reader_state.lock();
                                scanner.scan_chunks(&buf[..n], |item| match item {
                                    OscSlice::Bytes(slice) => st.apply_bytes(slice),
                                    OscSlice::Event(ev) => st.apply_osc_event(ev),
                                });
                                st.drain_inbox();
                            }
                            let _ = reader_wakeup.try_send(());
                        }
                        Err(_) => break,
                    }
                }
                {
                    let mut st = reader_state.lock();
                    if st.active_block_term.is_some() {
                        st.finalize_active_block(None);
                    }
                    st.exited = true;
                }
                #[cfg(all(test, unix))]
                reader_exited_flag.store(true, Ordering::Release);
                let _ = reader_wakeup.try_send(());
            })
            .context("failed to spawn PTY reader thread")?;

        Ok(Self {
            state,
            last_cols: AtomicUsize::new(cols),
            last_rows: AtomicUsize::new(rows),
            write_tx,
            master,
            child: Mutex::new(Some(child)),
            #[cfg(all(test, unix))]
            reader_exited,
            wakeup_rx,
        })
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut chunks = bytes.chunks(PTY_WRITE_CHUNK_BYTES);
        while let Some(chunk) = chunks.next() {
            match self.write_tx.try_send(chunk.to_vec()) {
                Ok(()) => {}
                Err(TrySendError::Full(first_chunk)) => {
                    let mut pending = Vec::new();
                    pending.push(first_chunk);
                    for rest in chunks {
                        pending.push(rest.to_vec());
                    }
                    let tx = self.write_tx.clone();
                    let _ = std::thread::Builder::new()
                        .name("termite-pty-write-overflow".to_string())
                        .spawn(move || {
                            for item in pending {
                                if tx.send(item).is_err() {
                                    break;
                                }
                            }
                        });
                    break;
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
    }

    pub fn submit_command(&self, cmd: &str) {
        let bracketed = {
            let mut st = self.state.lock();
            st.pending_submitted_command = Some(cmd.to_string());
            if !st.integration_active {
                st.submitted_without_integration = true;
            }
            st.bracketed_paste_mode()
        };

        if cmd.contains('\n') && bracketed {
            let mut payload = Vec::with_capacity(cmd.len() + 16);
            payload.extend_from_slice(b"\x1b[200~");
            payload.extend_from_slice(cmd.as_bytes());
            payload.extend_from_slice(b"\x1b[201~\r");
            self.write_bytes(&payload);
        } else {
            let mut payload = Vec::with_capacity(cmd.len() + 1);
            payload.extend_from_slice(cmd.as_bytes());
            payload.push(b'\r');
            self.write_bytes(&payload);
        }
    }

    pub fn paste_text(&self, text: &str) {
        let bracketed = self.state.lock().bracketed_paste_mode();
        if bracketed {
            let mut payload = Vec::with_capacity(text.len() + 12);
            payload.extend_from_slice(b"\x1b[200~");
            payload.extend_from_slice(text.as_bytes());
            payload.extend_from_slice(b"\x1b[201~");
            self.write_bytes(&payload);
        } else {
            self.write_bytes(text.as_bytes());
        }
    }

    pub fn set_capture_blocks(&self, enabled: bool) {
        let mut st = self.state.lock();
        if st.capture_blocks == enabled {
            return;
        }
        st.capture_blocks = enabled;
        if !enabled {
            st.active_block_term = None;
            st.reset_live_cache();
        }
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let cols = cols.max(10);
        let rows = rows.max(3);
        if self.last_cols.load(Ordering::Relaxed) == cols
            && self.last_rows.load(Ordering::Relaxed) == rows
        {
            return;
        }
        let changed = {
            let mut st = self.state.lock();
            if st.cols == cols && st.rows == rows {
                self.last_cols.store(cols, Ordering::Relaxed);
                self.last_rows.store(rows, Ordering::Relaxed);
                false
            } else {
                st.cols = cols;
                st.rows = rows;
                self.last_cols.store(cols, Ordering::Relaxed);
                self.last_rows.store(rows, Ordering::Relaxed);
                let size = GridSize::new(cols, rows);
                st.main_term.resize(size);
                if let Some((block_term, _)) = &mut st.active_block_term {
                    block_term.resize(size);
                    st.live_history_lines.clear();
                    st.live_extracted_history = 0;
                    st.live_cache_cols = cols;
                    st.live_cache_screen = rows;
                }
                true
            }
        };

        if changed {
            let master = self.master.lock();
            let _ = master.resize(PtySize {
                rows: rows as u16,
                cols: cols as u16,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    pub fn is_alt_screen(&self) -> bool {
        self.state.lock().is_alt_screen()
    }

    pub fn is_running_command(&self) -> bool {
        self.state.lock().is_running()
    }

    pub fn clear_blocks(&self) {
        let mut st = self.state.lock();
        if let Some(last) = st.blocks.last()
            && matches!(last.status, BlockStatus::Running)
        {
            let running = st.blocks.pop().unwrap();
            st.blocks.clear();
            st.blocks.push(running);
        } else {
            st.blocks.clear();
        }
        let is_busy = st.is_running() || st.is_alt_screen();
        st.block_epoch += 1;
        // Also send form feed / clear screen in classic mode only when idle.
        drop(st);
        if !is_busy {
            self.write_bytes(b"\x0c");
        }
    }

    pub fn toggle_block_collapsed(&self, block_id: u64) {
        let mut st = self.state.lock();
        if let Some(block) = st.blocks.iter_mut().find(|b| b.id == block_id) {
            block.collapsed = !block.collapsed;
        }
    }

    pub fn block_plain_text(&self, block_id: u64) -> Option<String> {
        let mut st = self.state.lock();
        let is_running = {
            let block = st.blocks.iter().find(|b| b.id == block_id)?;
            if !matches!(block.status, BlockStatus::Running) {
                return Some(block.plain_output());
            }
            true
        };
        if is_running {
            let (lines, _) = st.running_block_snapshot();
            Some(
                lines
                    .iter()
                    .map(StyledLine::plain_text)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        } else {
            None
        }
    }

    pub fn block_command(&self, block_id: u64) -> Option<String> {
        self.state
            .lock()
            .blocks
            .iter()
            .find(|b| b.id == block_id)
            .map(|b| b.command.clone())
    }

    pub fn cwd(&self) -> String {
        self.state.lock().cwd.clone()
    }

    pub fn snapshot_blocks(&self, max_blocks: usize) -> Vec<CommandBlock> {
        let st = self.state.lock();
        let skip = st.blocks.len().saturating_sub(max_blocks);
        st.blocks[skip..].to_vec()
    }

    #[cfg(all(test, unix))]
    pub fn child_pid(&self) -> Option<u32> {
        self.child.lock().as_ref().and_then(|c| c.process_id())
    }

    pub fn restore_blocks(&self, mut blocks: Vec<CommandBlock>) {
        if blocks.is_empty() {
            return;
        }
        let mut st = self.state.lock();
        for (i, block) in blocks.iter_mut().enumerate() {
            block.id = (i + 1) as u64;
        }
        st.next_block_id = (blocks.len() + 1) as u64;
        st.blocks = blocks;
        st.block_epoch += 1;
    }
}

impl Drop for TerminalEngine {
    fn drop(&mut self) {
        if let Some(child) = self.child.lock().take() {
            let slot = Arc::new(Mutex::new(Some(child)));
            let slot_bg = slot.clone();
            let spawned = std::thread::Builder::new()
                .name("termite-pty-reaper".to_string())
                .spawn(move || {
                    if let Some(mut c) = slot_bg.lock().take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                });
            if spawned.is_err()
                && let Some(mut c) = slot.lock().take()
            {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn assert_shell_captures_echo(shell_override: Option<&str>) {
        let engine =
            TerminalEngine::spawn_with_shell(None, shell_override, 80, 24).expect("spawn shell");

        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if engine.state.lock().integration_active {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            engine.state.lock().integration_active,
            "expected OSC 133 shell integration to activate for {:?}",
            shell_override
        );

        engine.submit_command("echo termite_ok");

        let cmd_deadline = Instant::now() + Duration::from_secs(10);
        let mut found = false;
        while Instant::now() < cmd_deadline {
            let st = engine.state.lock();
            if let Some(block) = st.blocks.iter().find(|b| {
                matches!(
                    b.status,
                    BlockStatus::Completed {
                        exit_code: Some(0),
                        ..
                    }
                ) && b.plain_output().contains("termite_ok")
            }) {
                assert!(!block.cwd.is_empty());
                found = true;
                break;
            }
            drop(st);
            std::thread::sleep(Duration::from_millis(50));
        }

        assert!(
            found,
            "expected completed block containing 'termite_ok' for {:?}",
            shell_override
        );
        assert!(!engine.cwd().is_empty());
    }

    #[test]
    fn spawns_default_shell_and_captures_completed_block() {
        assert_shell_captures_echo(None);
    }

    #[cfg(unix)]
    #[test]
    fn spawns_bash_and_captures_completed_block() {
        if Path::new("/bin/bash").is_file() {
            assert_shell_captures_echo(Some("/bin/bash"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn drop_terminates_child_and_reader_thread() {
        let engine = TerminalEngine::spawn_with_shell(None, None, 80, 24).expect("spawn shell");
        let pid = engine.child_pid().expect("child pid");
        let reader_flag = engine.reader_exited.clone();

        drop(engine);

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if reader_flag.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            reader_flag.load(Ordering::Acquire),
            "expected PTY reader thread to exit after dropping TerminalEngine (pid {pid})"
        );
    }

    #[cfg(unix)]
    #[test]
    fn zsh_integration_does_not_leak_lc_all() {
        if !Path::new("/bin/zsh").is_file() {
            return;
        }
        let engine =
            TerminalEngine::spawn_with_shell(None, Some("/bin/zsh"), 80, 24).expect("spawn zsh");

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if engine.state.lock().integration_active {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(engine.state.lock().integration_active);

        // Clear any runner-inherited LC_ALL first so the next precmd/urlencode cycle
        // proves `__termite_urlencode` does not leak `LC_ALL=C` back into the shell.
        engine.submit_command("unset LC_ALL");
        let unset_deadline = Instant::now() + Duration::from_secs(10);
        let mut unset_done = false;
        while Instant::now() < unset_deadline {
            let st = engine.state.lock();
            if st.blocks.iter().any(|b| {
                matches!(
                    b.status,
                    BlockStatus::Completed {
                        exit_code: Some(0),
                        ..
                    }
                )
            }) {
                unset_done = true;
                break;
            }
            drop(st);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(unset_done, "expected unset LC_ALL command to complete");

        engine.submit_command("echo \"LC_ALL=[${LC_ALL:-}]\"");
        let cmd_deadline = Instant::now() + Duration::from_secs(10);
        let mut found = false;
        while Instant::now() < cmd_deadline {
            let st = engine.state.lock();
            if st.blocks.iter().any(|b| {
                matches!(
                    b.status,
                    BlockStatus::Completed {
                        exit_code: Some(0),
                        ..
                    }
                ) && b.plain_output().contains("LC_ALL=[]")
            }) {
                found = true;
                break;
            }
            drop(st);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(found, "expected zsh LC_ALL to remain unset/unchanged");
    }

    #[cfg(unix)]
    #[test]
    fn bash_integration_preserves_nonzero_exit_with_custom_prompt_command() {
        if !Path::new("/bin/bash").is_file() {
            return;
        }
        let engine =
            TerminalEngine::spawn_with_shell(None, Some("/bin/bash"), 80, 24).expect("spawn bash");

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if engine.state.lock().integration_active {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(engine.state.lock().integration_active);

        // Emulate a user PROMPT_COMMAND hook returning 0 placed between start and end hooks.
        engine.submit_command("user_hook() { local rc=$?; echo HOOK_RC=$rc; }; PROMPT_COMMAND='__termite_precmd_start; user_hook; __termite_precmd_end'");
        let hook_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < hook_deadline {
            if engine
                .state
                .lock()
                .blocks
                .iter()
                .any(|b| matches!(b.status, BlockStatus::Completed { .. }))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        engine.submit_command("sh -c 'exit 19'");
        let cmd_deadline = Instant::now() + Duration::from_secs(10);
        let mut found = false;
        while Instant::now() < cmd_deadline {
            let st = engine.state.lock();
            if st.blocks.iter().any(|b| {
                matches!(
                    b.status,
                    BlockStatus::Completed {
                        exit_code: Some(19),
                        ..
                    }
                )
            }) {
                found = true;
                break;
            }
            drop(st);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(found, "expected bash block to preserve exit code 19");
    }

    #[test]
    fn incremental_live_snapshot_matches_extract_term_lines_and_handles_trailing_bg() {
        let mut st = TerminalState::new_headless(40, 5);
        st.apply_osc_event(OscEvent::CommandExecuted);
        // Leading empty lines, colored trailing background spaces, wide chars, and scrollback growth.
        st.apply_bytes(b"\r\n\r\nfirst line   \r\n\x1b[41mbg   \x1b[0m\r\nwide \xe6\x97\xa5\xe6\x9c\xac\r\n");
        let (snap1, trunc1) = st.force_live_snapshot();
        let (expected1, exp_trunc1) =
            extract_term_lines(&st.active_block_term.as_ref().unwrap().0, MAX_BLOCK_LINES);
        assert_eq!(trunc1, exp_trunc1);
        let to_plain = |lines: &[StyledLine]| {
            lines.iter().map(StyledLine::plain_text).collect::<Vec<_>>()
        };
        assert_eq!(to_plain(&snap1), to_plain(&expected1));
        assert_eq!(snap1[0].plain_text(), "first line");
        assert_eq!(snap1[1].plain_text(), "bg   ");

        for i in 0..12 {
            st.apply_bytes(format!("row {i:02}\r\n").as_bytes());
        }
        let (snap2, trunc2) = st.force_live_snapshot();
        let (expected2, exp_trunc2) =
            extract_term_lines(&st.active_block_term.as_ref().unwrap().0, MAX_BLOCK_LINES);
        assert_eq!(trunc2, exp_trunc2);
        assert_eq!(to_plain(&snap2), to_plain(&expected2));
    }

    #[test]
    fn alt_screen_and_disabled_capture_skip_active_block_term() {
        let mut st = TerminalState::new_headless(40, 8);
        st.apply_osc_event(OscEvent::CommandExecuted);
        st.apply_bytes(b"\x1b[?1049hfullscreen tui frame");
        assert!(st.blocks.last().unwrap().used_alt_screen);
        assert!(!st.live_dirty);

        st.capture_blocks = false;
        st.apply_osc_event(OscEvent::CommandExecuted);
        assert!(st.active_block_term.is_none());
    }
}
