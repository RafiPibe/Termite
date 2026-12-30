//! Core PTY + alacritty_terminal + CommandBlock engine.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, VoidListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use portable_pty::{Child, MasterPty, PtySize, native_pty_system};

use crate::osc::{OscChunk, OscEvent, OscScanner};
use crate::shell_integration;

const MAX_BLOCKS: usize = 200;
const MAX_BLOCK_LINES: usize = 2_000;
const MAIN_SCROLLBACK: usize = 5_000;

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
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug)]
pub struct StyledLine {
    pub spans: Vec<StyledSpan>,
}

impl StyledLine {
    pub fn from_plain(text: String) -> Self {
        if text.is_empty() {
            return Self { spans: Vec::new() };
        }
        Self {
            spans: vec![StyledSpan {
                text,
                fg: Color::Named(NamedColor::Foreground),
                bg: None,
                bold: false,
                italic: false,
                underline: false,
            }],
        }
    }

    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        for span in &self.spans {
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
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    inbox: Arc<Mutex<EventInbox>>,
    wakeup_tx: async_channel::Sender<()>,
}

impl EventListener for TermEventProxy {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                if let Some(mut w) = self.writer.try_lock() {
                    let _ = w.write_all(text.as_bytes());
                    let _ = w.flush();
                } else {
                    let mut w = self.writer.lock();
                    let _ = w.write_all(text.as_bytes());
                    let _ = w.flush();
                }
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
    live_dirty: bool,
    cached_live_snapshot: (Arc<[StyledLine]>, usize),
    pub blocks: Vec<CommandBlock>,
    next_block_id: u64,
    pub shell_ready: bool,
    pub integration_active: bool,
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
    fn apply_chunk(&mut self, chunk: OscChunk) {
        match chunk {
            OscChunk::Bytes(bytes) => {
                self.main_processor.advance(&mut self.main_term, &bytes);
                let alt_active = self.main_term.mode().contains(TermMode::ALT_SCREEN);
                if let Some((block_term, block_proc)) = &mut self.active_block_term {
                    block_proc.advance(block_term, &bytes);
                    self.live_dirty = true;
                    let block_alt = block_term.mode().contains(TermMode::ALT_SCREEN);
                    if (alt_active || block_alt)
                        && let Some(last) = self.blocks.last_mut()
                        && matches!(last.status, BlockStatus::Running)
                    {
                        last.used_alt_screen = true;
                    }
                }
            }
            OscChunk::Event(ev) => self.apply_osc_event(ev),
        }
        self.drain_inbox();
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

    fn apply_osc_event(&mut self, ev: OscEvent) {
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

                let config = Config {
                    scrolling_history: MAX_BLOCK_LINES,
                    ..Default::default()
                };
                let size = GridSize::new(self.cols, self.rows);
                self.active_block_term = Some((Term::new(config, &size, VoidListener), Processor::new()));
                self.live_dirty = false;
                self.cached_live_snapshot = (Arc::from([]), 0);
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
            self.live_dirty = false;
            self.cached_live_snapshot = (Arc::from([]), 0);
            self.block_epoch += 1;
        }
    }

    pub fn running_block_snapshot(&mut self) -> (Arc<[StyledLine]>, usize) {
        if self.live_dirty {
            if let Some((term, _)) = &self.active_block_term {
                let (lines, truncated) = extract_term_lines(term, MAX_BLOCK_LINES);
                self.cached_live_snapshot = (Arc::from(lines), truncated);
            } else {
                self.cached_live_snapshot = (Arc::from([]), 0);
            }
            self.live_dirty = false;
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

pub fn extract_term_lines<T>(term: &Term<T>, max_lines: usize) -> (Vec<StyledLine>, usize) {
    let grid = term.grid();
    let total = grid.total_lines();
    let screen = grid.screen_lines();
    let history = total.saturating_sub(screen);
    let cols = grid.columns();

    let first_line = -(history as i32);
    let last_line = screen as i32 - 1;

    let mut lines: Vec<StyledLine> = Vec::with_capacity(screen.min(64));

    for line_idx in first_line..=last_line {
        let mut spans: Vec<StyledSpan> = Vec::new();
        let mut cur_text = String::new();
        let mut cur_style: Option<(Color, Option<Color>, bool, bool, bool)> = None;

        for col_idx in 0..cols {
            let cell = &grid[Line(line_idx)][Column(col_idx)];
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
            let bold = cell.flags.contains(Flags::BOLD);
            let italic = cell.flags.contains(Flags::ITALIC);
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
            let style = (fg, bg_opt, bold, italic, underline);

            let ch = cell.c;
            if cur_style == Some(style) {
                cur_text.push(ch);
            } else {
                if let Some((pfg, pbg, pb, pi, pu)) = cur_style.take()
                    && !cur_text.is_empty()
                {
                    spans.push(StyledSpan {
                        text: std::mem::take(&mut cur_text),
                        fg: pfg,
                        bg: pbg,
                        bold: pb,
                        italic: pi,
                        underline: pu,
                    });
                }
                cur_style = Some(style);
                cur_text.push(ch);
            }

            if let Some(extras) = cell.zerowidth() {
                for &zw in extras {
                    cur_text.push(zw);
                }
            }
        }

        if let Some((pfg, pbg, pb, pi, pu)) = cur_style
            && !cur_text.is_empty()
        {
            spans.push(StyledSpan {
                text: cur_text,
                fg: pfg,
                bg: pbg,
                bold: pb,
                italic: pi,
                underline: pu,
            });
        }

        // Trim trailing default-background whitespace cells so block lines stay compact.
        while let Some(last) = spans.last_mut() {
            if last.bg.is_some() || last.underline {
                break;
            }
            let trimmed_len = last.text.trim_end_matches(' ').len();
            last.text.truncate(trimmed_len);
            if last.text.is_empty() {
                spans.pop();
            } else {
                break;
            }
        }

        lines.push(StyledLine { spans });
    }

    // Trim trailing completely empty lines.
    while lines.last().is_some_and(|l| l.spans.is_empty()) {
        lines.pop();
    }

    // Trim leading completely empty lines so output starts tight against the command header.
    let leading_empty = lines.iter().take_while(|l| l.spans.is_empty()).count();
    if leading_empty > 0 {
        lines.drain(0..leading_empty);
    }

    let truncated = if lines.len() > max_lines {
        let drop_count = lines.len() - max_lines;
        lines.drain(0..drop_count);
        drop_count
    } else {
        0
    };

    (lines, truncated)
}

pub struct TerminalEngine {
    pub state: Arc<Mutex<TerminalState>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    child: Mutex<Box<dyn Child + Send>>,
    pub wakeup_rx: async_channel::Receiver<()>,
}

impl TerminalEngine {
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
        let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(
            pair.master
                .take_writer()
                .context("failed to take PTY writer")?,
        ));
        let master: Arc<Mutex<Box<dyn MasterPty + Send>>> = Arc::new(Mutex::new(pair.master));

        let (wakeup_tx, wakeup_rx) = async_channel::bounded(1);
        let inbox = Arc::new(Mutex::new(EventInbox::default()));

        let proxy = TermEventProxy {
            writer: writer.clone(),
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

        let state = Arc::new(Mutex::new(TerminalState {
            main_term,
            main_processor: Processor::new(),
            active_block_term: None,
            live_dirty: false,
            cached_live_snapshot: (Arc::from([]), 0),
            blocks: Vec::new(),
            next_block_id: 1,
            shell_ready: false,
            integration_active: false,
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
        std::thread::Builder::new()
            .name("termite-pty-reader".to_string())
            .spawn(move || {
                let mut buf = [0u8; 8192];
                let mut scanner = OscScanner::new();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunks = scanner.feed_chunks(&buf[..n]);
                            {
                                let mut st = reader_state.lock();
                                for chunk in chunks {
                                    st.apply_chunk(chunk);
                                }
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
                let _ = reader_wakeup.try_send(());
            })
            .context("failed to spawn PTY reader thread")?;

        Ok(Self {
            state,
            writer,
            master,
            child: Mutex::new(child),
            wakeup_rx,
        })
    }

    pub fn write_bytes(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut writer = self.writer.lock();
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }

    pub fn submit_command(&self, cmd: &str) {
        let bracketed = {
            let mut st = self.state.lock();
            st.pending_submitted_command = Some(cmd.to_string());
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

    pub fn resize(&self, cols: usize, rows: usize) {
        let cols = cols.max(10);
        let rows = rows.max(3);
        let changed = {
            let mut st = self.state.lock();
            if st.cols == cols && st.rows == rows {
                false
            } else {
                st.cols = cols;
                st.rows = rows;
                let size = GridSize::new(cols, rows);
                st.main_term.resize(size);
                if let Some((block_term, _)) = &mut st.active_block_term {
                    block_term.resize(size);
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
        st.block_epoch += 1;
        // Also send form feed / clear screen in classic mode if idle.
        drop(st);
        self.write_bytes(b"\x0c");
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
        let mut child = self.child.lock();
        let _ = child.kill();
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
}
