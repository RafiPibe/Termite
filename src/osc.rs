//! Streaming OSC (Operating System Command) scanner for shell integration.
//!
//! Recognizes:
//! - OSC 133;A -> PromptStart
//! - OSC 133;B -> PromptEnd
//! - OSC 133;C[;...] -> CommandExecuted
//! - OSC 133;D[;<code>] -> CommandFinished
//! - OSC 633;E;<cmd> -> CommandLine (with `\\n` unescaped to `\n`)
//! - OSC 7;file://<host><path> -> Cwd (percent-decoded)
//! - OSC 9;9;<path> -> Cwd (Windows Terminal / ConEmu / PowerShell)

const MAX_OSC_LEN: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscEvent {
    PromptStart,
    PromptEnd,
    CommandExecuted,
    CommandFinished { exit_code: Option<i32> },
    CommandLine(String),
    Cwd(String),
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscChunk {
    Bytes(Vec<u8>),
    Event(OscEvent),
}

pub enum OscSlice<'a> {
    Bytes(&'a [u8]),
    Event(OscEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanState {
    Ground,
    Escape,
    OscBody,
    OscEscape,
}

#[derive(Clone, Debug)]
pub struct OscScanner {
    state: ScanState,
    buf: Vec<u8>,
    overflowed: bool,
}

impl Default for OscScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl OscScanner {
    pub fn new() -> Self {
        Self {
            state: ScanState::Ground,
            buf: Vec::with_capacity(256),
            overflowed: false,
        }
    }

    #[cfg(test)]
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<OscEvent> {
        self.feed_chunks(bytes)
            .into_iter()
            .filter_map(|chunk| match chunk {
                OscChunk::Event(ev) => Some(ev),
                OscChunk::Bytes(_) => None,
            })
            .collect()
    }

    /// Splits a raw PTY byte stream into ordered zero-copy byte slices and recognized OSC events.
    /// Uses SIMD byte searches (`memchr`) to skip plain output without heap allocations.
    pub fn scan_chunks(&mut self, bytes: &[u8], mut on_item: impl FnMut(OscSlice<'_>)) {
        let mut i = 0usize;
        let mut seg_start = 0usize;

        while i < bytes.len() {
            match self.state {
                ScanState::Ground => {
                    if let Some(rel) = memchr::memchr(0x1b, &bytes[i..]) {
                        self.state = ScanState::Escape;
                        i += rel + 1;
                    } else {
                        break;
                    }
                }
                ScanState::Escape => {
                    match bytes[i] {
                        b']' => {
                            self.buf.clear();
                            self.overflowed = false;
                            self.state = ScanState::OscBody;
                        }
                        0x1b => {
                            self.state = ScanState::Escape;
                        }
                        _ => {
                            self.state = ScanState::Ground;
                        }
                    }
                    i += 1;
                }
                ScanState::OscBody => match memchr::memchr2(0x07, 0x1b, &bytes[i..]) {
                    None => {
                        if !self.overflowed {
                            let tail = &bytes[i..];
                            let avail = MAX_OSC_LEN - self.buf.len();
                            if tail.len() <= avail {
                                self.buf.extend_from_slice(tail);
                            } else {
                                self.overflowed = true;
                            }
                        }
                        break;
                    }
                    Some(rel) => {
                        let term_idx = i + rel;
                        if !self.overflowed && rel > 0 {
                            let slice = &bytes[i..term_idx];
                            let avail = MAX_OSC_LEN - self.buf.len();
                            if slice.len() <= avail {
                                self.buf.extend_from_slice(slice);
                            } else {
                                self.overflowed = true;
                            }
                        }
                        if bytes[term_idx] == 0x07 {
                            if !self.overflowed
                                && let Some(ev) = parse_osc(&self.buf)
                            {
                                if seg_start <= term_idx {
                                    on_item(OscSlice::Bytes(&bytes[seg_start..=term_idx]));
                                }
                                seg_start = term_idx + 1;
                                on_item(OscSlice::Event(ev));
                            }
                            self.buf.clear();
                            self.overflowed = false;
                            self.state = ScanState::Ground;
                        } else {
                            self.state = ScanState::OscEscape;
                        }
                        i = term_idx + 1;
                    }
                },
                ScanState::OscEscape => {
                    match bytes[i] {
                        b'\\' => {
                            if !self.overflowed
                                && let Some(ev) = parse_osc(&self.buf)
                            {
                                if seg_start <= i {
                                    on_item(OscSlice::Bytes(&bytes[seg_start..=i]));
                                }
                                seg_start = i + 1;
                                on_item(OscSlice::Event(ev));
                            }
                            self.buf.clear();
                            self.overflowed = false;
                            self.state = ScanState::Ground;
                        }
                        b']' => {
                            self.buf.clear();
                            self.overflowed = false;
                            self.state = ScanState::OscBody;
                        }
                        0x1b => {
                            self.state = ScanState::OscEscape;
                        }
                        _ => {
                            self.buf.clear();
                            self.overflowed = false;
                            self.state = ScanState::Ground;
                        }
                    }
                    i += 1;
                }
            }
        }

        if seg_start < bytes.len() {
            on_item(OscSlice::Bytes(&bytes[seg_start..]));
        }
    }

    /// Splits a raw PTY byte stream into ordered byte slices and recognized OSC events.
    /// Recognized integration sequences (133/633/7) are still emitted in raw bytes so
    /// the main terminal parser sees them normally, while block capture can cleanly
    /// start/stop strictly at event boundaries without prompt leakage.
    #[cfg(test)]
    pub fn feed_chunks(&mut self, bytes: &[u8]) -> Vec<OscChunk> {
        let mut out = Vec::new();
        self.scan_chunks(bytes, |item| match item {
            OscSlice::Bytes(slice) => out.push(OscChunk::Bytes(slice.to_vec())),
            OscSlice::Event(ev) => out.push(OscChunk::Event(ev)),
        });
        out
    }
}

fn parse_osc(raw: &[u8]) -> Option<OscEvent> {
    let text = std::str::from_utf8(raw).ok()?;
    let (code, rest) = text.split_once(';')?;
    match code {
        "133" => parse_osc_133(rest),
        "633" => parse_osc_633(rest),
        "7" => parse_osc_7(rest),
        "9" => parse_osc_9(rest),
        _ => None,
    }
}

fn parse_osc_133(rest: &str) -> Option<OscEvent> {
    let mut parts = rest.split(';');
    let kind = parts.next()?;
    match kind {
        "A" => Some(OscEvent::PromptStart),
        "B" => Some(OscEvent::PromptEnd),
        "C" => Some(OscEvent::CommandExecuted),
        "D" => {
            let exit_code = parts.next().and_then(|s| {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    trimmed.parse::<i32>().ok()
                }
            });
            Some(OscEvent::CommandFinished { exit_code })
        }
        _ => None,
    }
}

fn parse_osc_633(rest: &str) -> Option<OscEvent> {
    let (kind, payload) = rest.split_once(';')?;
    match kind {
        "E" => Some(OscEvent::CommandLine(unescape_command_line(payload))),
        _ => None,
    }
}

fn unescape_command_line(payload: &str) -> String {
    let mut out = String::with_capacity(payload.len());
    let mut chars = payload.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                _ => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_osc_7(rest: &str) -> Option<OscEvent> {
    let after_scheme = rest.strip_prefix("file://")?;
    let path_start = after_scheme.find('/')?;
    let encoded_path = &after_scheme[path_start..];
    Some(OscEvent::Cwd(normalize_osc7_path(percent_decode(encoded_path))))
}

fn normalize_osc7_path(decoded: String) -> String {
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && (bytes.len() == 3 || bytes[3] == b'/')
    {
        let stripped = &decoded[1..];
        #[cfg(windows)]
        {
            return stripped.replace('/', "\\");
        }
        #[cfg(not(windows))]
        {
            return stripped.to_string();
        }
    }
    decoded
}

fn parse_osc_9(rest: &str) -> Option<OscEvent> {
    let cwd = rest.strip_prefix("9;")?.trim();
    if cwd.is_empty() {
        None
    } else {
        Some(OscEvent::Cwd(cwd.to_string()))
    }
}

pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + b - b'a'),
        b'A'..=b'F' => Some(10 + b - b'A'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osc_133_bel_and_st() {
        let mut scanner = OscScanner::new();
        let evs = scanner.feed(
            b"\x1b]133;A\x07\x1b]133;B\x1b\\\x1b]133;C;extra\x07\x1b]133;D;0\x07\x1b]133;D;127\x1b\\\x1b]133;D\x07",
        );
        assert_eq!(
            evs,
            vec![
                OscEvent::PromptStart,
                OscEvent::PromptEnd,
                OscEvent::CommandExecuted,
                OscEvent::CommandFinished { exit_code: Some(0) },
                OscEvent::CommandFinished {
                    exit_code: Some(127)
                },
                OscEvent::CommandFinished { exit_code: None },
            ]
        );
    }

    #[test]
    fn handles_split_chunks() {
        let mut scanner = OscScanner::new();
        assert!(scanner.feed(b"hello \x1b").is_empty());
        assert!(scanner.feed(b"]133;").is_empty());
        let evs = scanner.feed(b"D;42\x1b");
        assert!(evs.is_empty());
        let evs = scanner.feed(b"\\trailing");
        assert_eq!(
            evs,
            vec![OscEvent::CommandFinished {
                exit_code: Some(42)
            }]
        );
    }

    #[test]
    fn decodes_osc_7_percent_encoded_spaces() {
        let mut scanner = OscScanner::new();
        let evs = scanner.feed(b"\x1b]7;file://MacBook.local/Users/me/Le%20Projects/Termite\x07");
        assert_eq!(
            evs,
            vec![OscEvent::Cwd("/Users/me/Le Projects/Termite".to_string())]
        );
    }

    #[test]
    fn decodes_osc_7_windows_drive_and_osc_9_9() {
        let mut scanner = OscScanner::new();
        let evs = scanner.feed(
            b"\x1b]7;file://PC/C:/Users/me/My%20Docs\x07\x1b]7;file:///C%3A/Projects\x07\x1b]9;9;C:\\Users\\me\\Projects\x07",
        );
        #[cfg(windows)]
        let expected = vec![
            OscEvent::Cwd(r"C:\Users\me\My Docs".to_string()),
            OscEvent::Cwd(r"C:\Projects".to_string()),
            OscEvent::Cwd(r"C:\Users\me\Projects".to_string()),
        ];
        #[cfg(not(windows))]
        let expected = vec![
            OscEvent::Cwd("C:/Users/me/My Docs".to_string()),
            OscEvent::Cwd("C:/Projects".to_string()),
            OscEvent::Cwd(r"C:\Users\me\Projects".to_string()),
        ];
        assert_eq!(evs, expected);
    }

    #[test]
    fn unescapes_osc_633_multiline_command() {
        let mut scanner = OscScanner::new();
        let evs = scanner.feed(b"\x1b]633;E;echo one\\necho two\\\\three\x07");
        assert_eq!(
            evs,
            vec![OscEvent::CommandLine("echo one\necho two\\three".to_string())]
        );
    }

    #[test]
    fn ignores_csi_and_unknown_osc() {
        let mut scanner = OscScanner::new();
        let evs = scanner.feed(b"\x1b[31mred text\x1b[0m\x1b]0;Window Title\x07\x1b]999;foo\x07");
        assert!(evs.is_empty());
    }

    #[test]
    fn drops_overflowed_osc_without_panic() {
        let mut scanner = OscScanner::new();
        let mut payload = Vec::from(&b"\x1b]633;E;"[..]);
        payload.extend(std::iter::repeat_n(b'a', MAX_OSC_LEN + 100));
        payload.push(0x07);
        payload.extend_from_slice(b"\x1b]133;A\x07");
        let evs = scanner.feed(&payload);
        assert_eq!(evs, vec![OscEvent::PromptStart]);
    }

    #[test]
    fn scan_chunks_matches_across_arbitrary_chunk_sizes() {
        let stream = b"plain text\x1b]133;A\x07prompt\x1b]633;E;echo hi\\nbye\x1b\\\x1b]133;C\x07out\x1b]7;file://h/tmp\x07\x1b\x1b]133;D;7\x1b\\end\x1b]999;ignored\x07";
        let collect = |chunk_size: usize| -> (Vec<u8>, Vec<OscEvent>) {
            let mut scanner = OscScanner::new();
            let mut all_bytes = Vec::new();
            let mut events = Vec::new();
            for c in stream.chunks(chunk_size) {
                scanner.scan_chunks(c, |item| match item {
                    OscSlice::Bytes(b) => all_bytes.extend_from_slice(b),
                    OscSlice::Event(ev) => events.push(ev),
                });
            }
            (all_bytes, events)
        };
        let expected = collect(stream.len());
        assert_eq!(expected.0, stream);
        assert_eq!(expected.1.len(), 5);
        for size in [1, 2, 3, 7, 13, 64] {
            let got = collect(size);
            assert_eq!(got, expected, "mismatch for chunk size {size}");
        }
    }
}
