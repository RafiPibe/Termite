//! Pure Rust CommonMark / GFM-style Markdown block & inline parser.
//!
//! Supports headings, paragraphs, fenced code blocks, blockquotes, ordered/unordered/task lists,
//! pipe tables, thematic breaks, bold/italic/strikethrough/inline code, and links.

use gpui::{Font, FontStyle, FontWeight, Hsla, StrikethroughStyle, TextRun, UnderlineStyle, px};

use crate::theme::Theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdInline {
    Text(String),
    Bold(Vec<MdInline>),
    Italic(Vec<MdInline>),
    Strike(Vec<MdInline>),
    Code(String),
    Link {
        children: Vec<MdInline>,
        url: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdListItem {
    pub indent: usize,
    pub checked: Option<bool>,
    pub inlines: Vec<MdInline>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdCalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl MdCalloutKind {
    pub fn label(self) -> &'static str {
        match self {
            MdCalloutKind::Note => "NOTE",
            MdCalloutKind::Tip => "TIP",
            MdCalloutKind::Important => "IMPORTANT",
            MdCalloutKind::Warning => "WARNING",
            MdCalloutKind::Caution => "CAUTION",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MdBlock {
    Heading {
        level: u8,
        centered: bool,
        inlines: Vec<MdInline>,
    },
    Paragraph {
        centered: bool,
        inlines: Vec<MdInline>,
    },
    Image {
        src: String,
        alt: String,
        width: Option<f32>,
        centered: bool,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    Blockquote(Vec<MdBlock>),
    Callout {
        kind: MdCalloutKind,
        blocks: Vec<MdBlock>,
    },
    List {
        ordered: bool,
        items: Vec<MdListItem>,
    },
    Table {
        headers: Vec<Vec<MdInline>>,
        rows: Vec<Vec<Vec<MdInline>>>,
    },
    ThematicBreak,
}

pub fn heading_slug(inlines: &[MdInline]) -> String {
    let mut raw = String::new();
    fn collect(nodes: &[MdInline], out: &mut String) {
        for n in nodes {
            match n {
                MdInline::Text(s) | MdInline::Code(s) => out.push_str(s),
                MdInline::Bold(c)
                | MdInline::Italic(c)
                | MdInline::Strike(c)
                | MdInline::Link { children: c, .. } => collect(c, out),
            }
        }
    }
    collect(inlines, &mut raw);
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
            last_dash = false;
        } else if !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdLinkRange {
    pub byte_start: usize,
    pub byte_end: usize,
    pub url: String,
}

/// Parses a Markdown document into block AST nodes.
pub fn parse_markdown(input: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = input.lines().collect();
    parse_block_lines(&lines)
}

fn parse_block_lines(lines: &[&str]) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~)
        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                let close_trimmed = lines[i].trim();
                if is_fence_close(close_trimmed, fence_char, fence_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Thematic break
        if is_thematic_break(trimmed) {
            blocks.push(MdBlock::ThematicBreak);
            i += 1;
            continue;
        }

        // ATX Heading (# .. ######)
        if let Some((level, rest)) = parse_atx_heading(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                centered: false,
                inlines: parse_inlines(rest),
            });
            i += 1;
            continue;
        }

        // GitHub-style HTML block (<p align="center">, <h1 align="center">, <img ...>, etc.)
        if let Some((consumed, mut html_blocks)) = try_parse_html_block(&lines[i..]) {
            blocks.append(&mut html_blocks);
            i += consumed;
            continue;
        }

        // Standalone Markdown image (![alt](url))
        if trimmed.starts_with("![")
            && let Some((label, url, next_idx)) = parse_link_at(trimmed, 0)
            && next_idx == trimmed.len()
        {
            blocks.push(MdBlock::Image {
                src: url,
                alt: label,
                width: None,
                centered: false,
            });
            i += 1;
            continue;
        }

        // Blockquote (> ...) or GitHub alert callout (> [!TIP])
        if trimmed.starts_with('>') {
            let mut inner_lines = Vec::new();
            while i < lines.len() {
                let cur = lines[i].trim_start();
                if let Some(rest) = cur.strip_prefix('>') {
                    inner_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
                    i += 1;
                } else {
                    break;
                }
            }
            if let Some(first) = inner_lines.first()
                && let Some(kind) = parse_callout_marker(first.trim())
            {
                blocks.push(MdBlock::Callout {
                    kind,
                    blocks: parse_block_lines(&inner_lines[1..]),
                });
            } else {
                blocks.push(MdBlock::Blockquote(parse_block_lines(&inner_lines)));
            }
            continue;
        }

        // GFM pipe table (header row + separator row)
        if i + 1 < lines.len() && looks_like_table_row(trimmed) && is_table_separator(lines[i + 1].trim())
        {
            let headers: Vec<Vec<MdInline>> = split_table_cells(trimmed)
                .into_iter()
                .map(|c| parse_inlines(c.trim()))
                .collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_trimmed = lines[i].trim();
                if row_trimmed.is_empty() || !row_trimmed.contains('|') {
                    break;
                }
                let mut cells: Vec<Vec<MdInline>> = split_table_cells(row_trimmed)
                    .into_iter()
                    .map(|c| parse_inlines(c.trim()))
                    .collect();
                cells.resize_with(headers.len(), Vec::new);
                rows.push(cells);
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // Ordered or unordered list
        if let Some((ordered, item)) = parse_list_line(line) {
            let mut items = vec![item];
            i += 1;
            while i < lines.len() {
                let cur = lines[i];
                if cur.trim().is_empty() {
                    if i + 1 < lines.len()
                        && let Some((next_ord, _)) = parse_list_line(lines[i + 1])
                        && next_ord == ordered
                    {
                        i += 1;
                        continue;
                    }
                    break;
                }
                if let Some((next_ord, next_item)) = parse_list_line(cur)
                    && next_ord == ordered
                {
                    items.push(next_item);
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::List { ordered, items });
            continue;
        }

        // Paragraph (accumulate contiguous non-blank plain lines)
        let mut para_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            let next_trimmed = next.trim();
            if next_trimmed.is_empty()
                || parse_fence_open(next_trimmed).is_some()
                || is_thematic_break(next_trimmed)
                || parse_atx_heading(next_trimmed).is_some()
                || starts_with_html_block_tag(next_trimmed)
                || next_trimmed.starts_with('>')
                || parse_list_line(next).is_some()
            {
                break;
            }
            para_lines.push(next_trimmed);
            i += 1;
        }
        blocks.push(MdBlock::Paragraph {
            centered: false,
            inlines: parse_inlines(&para_lines.join(" ")),
        });
    }

    blocks
}

fn starts_with_html_block_tag(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("<p")
        || lower.starts_with("<div")
        || lower.starts_with("<center")
        || lower.starts_with("<img")
        || (lower.starts_with("<h")
            && lower.as_bytes().get(2).is_some_and(|b| (b'1'..=b'6').contains(b)))
}

fn try_parse_html_block(lines: &[&str]) -> Option<(usize, Vec<MdBlock>)> {
    let first = lines.first()?.trim();
    if !starts_with_html_block_tag(first) {
        return None;
    }

    let lower_first = first.to_ascii_lowercase();
    // Standalone <img ...> tag
    if lower_first.starts_with("<img") {
        let mut raw = String::from(first);
        let mut used = 1usize;
        while !raw.contains('>') && used < lines.len() {
            raw.push(' ');
            raw.push_str(lines[used].trim());
            used += 1;
        }
        if let Some(img) = parse_html_img(&raw, false) {
            return Some((used, vec![img]));
        }
        return None;
    }

    // Tag name: p, div, center, h1..h6
    let tag_end = first[1..]
        .find(|c: char| c.is_whitespace() || c == '>')
        .map(|idx| 1 + idx)?;
    let tag_name = first[1..tag_end].to_ascii_lowercase();
    let close_tag = format!("</{tag_name}>");

    let mut combined = String::new();
    let mut used = 0usize;
    let mut found_close = false;
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            combined.push(' ');
        }
        combined.push_str(line.trim());
        used = idx + 1;
        if combined.to_ascii_lowercase().contains(&close_tag) {
            found_close = true;
            break;
        }
        if line.trim().is_empty() && idx > 0 {
            break;
        }
    }
    if !found_close {
        return None;
    }

    let open_end = combined.find('>')?;
    let open_tag = &combined[..=open_end];
    let centered = tag_name == "center"
        || open_tag.to_ascii_lowercase().contains("align=\"center\"")
        || open_tag.to_ascii_lowercase().contains("align='center'")
        || open_tag.to_ascii_lowercase().contains("text-align: center")
        || open_tag.to_ascii_lowercase().contains("text-align:center");

    let close_pos = combined.to_ascii_lowercase().rfind(&close_tag)?;
    let inner = combined[open_end + 1..close_pos].trim();

    let mut out = Vec::new();
    if let Some(img_start) = inner.to_ascii_lowercase().find("<img")
        && let Some(img_rel_end) = inner[img_start..].find('>')
    {
        let img_raw = &inner[img_start..=img_start + img_rel_end];
        if let Some(img_block) = parse_html_img(img_raw, centered) {
            out.push(img_block);
        }
        let remainder = format!(
            "{} {}",
            inner[..img_start].trim(),
            inner[img_start + img_rel_end + 1..].trim()
        );
        let cleaned = strip_simple_html_tags(remainder.trim());
        if !cleaned.is_empty() {
            out.push(MdBlock::Paragraph {
                centered,
                inlines: parse_inlines(&cleaned),
            });
        }
        return (!out.is_empty()).then_some((used, out));
    }

    let cleaned = strip_simple_html_tags(inner);
    if cleaned.is_empty() {
        return Some((used, out));
    }

    if let Some(level) = tag_name
        .strip_prefix('h')
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|l| (1..=6).contains(l))
    {
        out.push(MdBlock::Heading {
            level,
            centered,
            inlines: parse_inlines(&cleaned),
        });
    } else {
        out.push(MdBlock::Paragraph {
            centered,
            inlines: parse_inlines(&cleaned),
        });
    }

    Some((used, out))
}

fn parse_html_img(tag: &str, centered: bool) -> Option<MdBlock> {
    let src = extract_html_attr(tag, "src")?;
    let alt = extract_html_attr(tag, "alt").unwrap_or_default();
    let width = extract_html_attr(tag, "width").and_then(|w| {
        w.trim_end_matches("px")
            .trim()
            .parse::<f32>()
            .ok()
    });
    Some(MdBlock::Image {
        src,
        alt,
        width,
        centered,
    })
}

fn extract_html_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let pos = lower.find(&needle)?;
    let rest = tag[pos + needle.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let end = rest[1..].find(quote)?;
        Some(rest[1..1 + end].to_string())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

fn parse_callout_marker(trimmed: &str) -> Option<MdCalloutKind> {
    match trimmed.to_ascii_uppercase().as_str() {
        "[!NOTE]" => Some(MdCalloutKind::Note),
        "[!TIP]" => Some(MdCalloutKind::Tip),
        "[!IMPORTANT]" => Some(MdCalloutKind::Important),
        "[!WARNING]" => Some(MdCalloutKind::Warning),
        "[!CAUTION]" => Some(MdCalloutKind::Caution),
        _ => None,
    }
}

fn strip_simple_html_tags(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after_lt = &rest[lt..];
        let lower_after = after_lt.to_ascii_lowercase();
        if lower_after.starts_with("<a ")
            && let Some(open_gt) = after_lt.find('>')
            && let Some(close_rel) = lower_after[open_gt + 1..].find("</a>")
        {
            let open_tag = &after_lt[..=open_gt];
            let inner = strip_simple_html_tags(&after_lt[open_gt + 1..open_gt + 1 + close_rel]);
            if let Some(href) = extract_html_attr(open_tag, "href") {
                out.push('[');
                out.push_str(&inner);
                out.push_str("](");
                out.push_str(&href);
                out.push(')');
            } else {
                out.push_str(&inner);
            }
            rest = &after_lt[open_gt + 1 + close_rel + 4..];
            continue;
        }
        if let Some(gt) = after_lt.find('>') {
            let tag = after_lt[..=gt].to_ascii_lowercase();
            if tag.starts_with("<br") {
                out.push(' ');
            }
            rest = &after_lt[gt + 1..];
        } else {
            out.push_str(after_lt);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let rest = trimmed[count..].trim();
    if first == '`' && rest.contains('`') {
        return None;
    }
    let lang = (!rest.is_empty()).then(|| {
        rest.split_whitespace()
            .next()
            .unwrap_or(rest)
            .to_string()
    });
    Some((first, count, lang))
}

fn is_fence_close(trimmed: &str, ch: char, open_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= open_len && trimmed[count..].trim().is_empty()
}

fn is_thematic_break(trimmed: &str) -> bool {
    let non_space: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    non_space.len() >= 3
        && matches!(non_space[0], '-' | '*' | '_')
        && non_space.iter().all(|&c| c == non_space[0])
}

fn parse_atx_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let cleaned = rest.trim().trim_end_matches('#').trim_end();
    Some((hashes as u8, cleaned))
}

fn looks_like_table_row(trimmed: &str) -> bool {
    trimmed.contains('|')
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('|') {
        return false;
    }
    let cells = split_table_cells(trimmed);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let c = cell.trim();
            let core = c.strip_prefix(':').unwrap_or(c);
            let core = core.strip_suffix(':').unwrap_or(core);
            core.len() >= 3 && core.bytes().all(|b| b == b'-')
        })
}

fn split_table_cells(row: &str) -> Vec<&str> {
    let inner = row.strip_prefix('|').unwrap_or(row);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').collect()
}

fn parse_list_line(line: &str) -> Option<(bool, MdListItem)> {
    let indent_spaces = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    let indent = indent_spaces / 2;
    let trimmed = &line[indent_spaces..];

    let (ordered, after_marker) = if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        (false, rest)
    } else {
        let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let after_digits = &trimmed[digits..];
        let rest = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))?;
        (true, rest)
    };

    let (checked, text) = if let Some(rest) = after_marker.strip_prefix("[ ] ") {
        (Some(false), rest)
    } else if let Some(rest) = after_marker
        .strip_prefix("[x] ")
        .or_else(|| after_marker.strip_prefix("[X] "))
    {
        (Some(true), rest)
    } else {
        (None, after_marker)
    };

    Some((
        ordered,
        MdListItem {
            indent,
            checked,
            inlines: parse_inlines(text.trim()),
        },
    ))
}

/// Parses inline Markdown spans (code, links, bold, italic, strikethrough).
pub fn parse_inlines(input: &str) -> Vec<MdInline> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    let flush_buf = |buf: &mut String, out: &mut Vec<MdInline>| {
        if !buf.is_empty() {
            out.push(MdInline::Text(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        // Escaped punctuation
        if b == b'\\' && i + 1 < bytes.len() {
            let next = input[i + 1..].chars().next().unwrap();
            if matches!(
                next,
                '\\' | '`' | '*' | '_' | '{' | '}' | '[' | ']' | '(' | ')' | '#' | '+' | '-'
                    | '.' | '!' | '~' | '|'
            ) {
                buf.push(next);
                i += 1 + next.len_utf8();
                continue;
            }
        }

        // Inline code (`...`)
        if b == b'`'
            && let Some(rel_end) = input[i + 1..].find('`')
        {
            flush_buf(&mut buf, &mut out);
            let code = input[i + 1..i + 1 + rel_end].to_string();
            out.push(MdInline::Code(code));
            i = i + 1 + rel_end + 1;
            continue;
        }

        // Link ([text](url)) or image (![alt](url))
        if (b == b'[' || (b == b'!' && i + 1 < bytes.len() && bytes[i + 1] == b'['))
            && let Some((label, url, next_idx)) = parse_link_at(input, i)
        {
            flush_buf(&mut buf, &mut out);
            let children = if label.is_empty() {
                vec![MdInline::Text(url.clone())]
            } else {
                parse_inlines(&label)
            };
            out.push(MdInline::Link { children, url });
            i = next_idx;
            continue;
        }

        // Strikethrough (~~...~~)
        if input[i..].starts_with("~~")
            && let Some(rel_end) = input[i + 2..].find("~~")
            && rel_end > 0
        {
            flush_buf(&mut buf, &mut out);
            let inner = &input[i + 2..i + 2 + rel_end];
            out.push(MdInline::Strike(parse_inlines(inner)));
            i = i + 2 + rel_end + 2;
            continue;
        }

        // Bold + italic (***...*** or ___...___)
        if (input[i..].starts_with("***") || input[i..].starts_with("___"))
            && let delim = &input[i..i + 3]
            && let Some(rel_end) = input[i + 3..].find(delim)
            && rel_end > 0
        {
            flush_buf(&mut buf, &mut out);
            let inner = &input[i + 3..i + 3 + rel_end];
            out.push(MdInline::Bold(vec![MdInline::Italic(parse_inlines(inner))]));
            i = i + 3 + rel_end + 3;
            continue;
        }

        // Bold (**...** or __...__)
        if (input[i..].starts_with("**") || input[i..].starts_with("__"))
            && let delim = &input[i..i + 2]
            && let Some(rel_end) = input[i + 2..].find(delim)
            && rel_end > 0
        {
            flush_buf(&mut buf, &mut out);
            let inner = &input[i + 2..i + 2 + rel_end];
            out.push(MdInline::Bold(parse_inlines(inner)));
            i = i + 2 + rel_end + 2;
            continue;
        }

        // Italic (*...* or _..._)
        if (b == b'*' || b == b'_') && !is_word_boundary_underscore(input, i, b) {
            let delim = if b == b'*' { '*' } else { '_' };
            if let Some(rel_end) = find_closing_single(input, i + 1, delim)
                && rel_end > 0
            {
                flush_buf(&mut buf, &mut out);
                let inner = &input[i + 1..i + 1 + rel_end];
                out.push(MdInline::Italic(parse_inlines(inner)));
                i = i + 1 + rel_end + 1;
                continue;
            }
        }

        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    flush_buf(&mut buf, &mut out);
    out
}

fn is_word_boundary_underscore(input: &str, idx: usize, ch: u8) -> bool {
    if ch != b'_' || idx == 0 {
        return false;
    }
    input[..idx]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric())
}

fn find_closing_single(input: &str, start: usize, delim: char) -> Option<usize> {
    let slice = &input[start..];
    for (idx, ch) in slice.char_indices() {
        if ch == delim {
            if slice[idx + 1..].starts_with(delim) {
                continue;
            }
            if delim == '_'
                && slice[idx + 1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric())
            {
                continue;
            }
            return Some(idx);
        }
    }
    None
}

fn parse_link_at(input: &str, start: usize) -> Option<(String, String, usize)> {
    let bracket_start = if input[start..].starts_with("![") {
        start + 1
    } else {
        start
    };
    let bytes = input.as_bytes();
    let mut b_depth = 0usize;
    let mut close_bracket = None;
    let mut i = bracket_start;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => {
                b_depth += 1;
                i += 1;
            }
            b']' => {
                b_depth = b_depth.saturating_sub(1);
                if b_depth == 0 {
                    close_bracket = Some(i);
                    break;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    let close_bracket = close_bracket?;
    if !input[close_bracket + 1..].starts_with('(') {
        return None;
    }
    let url_start = close_bracket + 2;
    let mut p_depth = 1usize;
    let mut close_paren = None;
    let mut j = url_start;
    while j < bytes.len() {
        match bytes[j] {
            b'\\' => j += 2,
            b'(' => {
                p_depth += 1;
                j += 1;
            }
            b')' => {
                p_depth -= 1;
                if p_depth == 0 {
                    close_paren = Some(j);
                    break;
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    let close_paren = close_paren?;
    let label = input[bracket_start + 1..close_bracket].to_string();
    let url = input[url_start..close_paren].trim().to_string();
    Some((label, url, close_paren + 1))
}

/// Converts parsed inline Markdown into plain text, GPUI `TextRun`s, and link hit ranges.
pub fn inlines_to_styled_text(
    inlines: &[MdInline],
    base_font: &Font,
    mono_font: &Font,
    base_color: Hsla,
    bold_base: bool,
    theme: &Theme,
) -> (String, Vec<TextRun>, Vec<MdLinkRange>) {
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut links = Vec::new();

    append_inlines(
        inlines,
        base_font,
        mono_font,
        base_color,
        bold_base,
        false,
        false,
        None,
        theme,
        &mut text,
        &mut runs,
        &mut links,
    );

    (text, runs, links)
}

#[allow(clippy::too_many_arguments)]
fn append_inlines(
    inlines: &[MdInline],
    base_font: &Font,
    mono_font: &Font,
    base_color: Hsla,
    bold: bool,
    italic: bool,
    strike: bool,
    link_url: Option<&str>,
    theme: &Theme,
    text: &mut String,
    runs: &mut Vec<TextRun>,
    links: &mut Vec<MdLinkRange>,
) {
    let link_color: Hsla = gpui::rgb(0x60A5FA).into();
    let underline_style = link_url.map(|_| UnderlineStyle {
        thickness: px(1.0),
        color: Some(link_color),
        wavy: false,
    });

    for inline in inlines {
        match inline {
            MdInline::Text(s) => {
                if s.is_empty() {
                    continue;
                }
                let mut f = base_font.clone();
                if bold {
                    f.weight = FontWeight::BOLD;
                }
                if italic {
                    f.style = FontStyle::Italic;
                }
                let color = if link_url.is_some() {
                    link_color
                } else {
                    base_color
                };
                text.push_str(s);
                runs.push(TextRun {
                    len: s.len(),
                    font: f,
                    color,
                    underline: underline_style,
                    strikethrough: strike.then_some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(color),
                    }),
                    ..Default::default()
                });
            }
            MdInline::Bold(children) => append_inlines(
                children,
                base_font,
                mono_font,
                base_color,
                true,
                italic,
                strike,
                link_url,
                theme,
                text,
                runs,
                links,
            ),
            MdInline::Italic(children) => append_inlines(
                children,
                base_font,
                mono_font,
                base_color,
                bold,
                true,
                strike,
                link_url,
                theme,
                text,
                runs,
                links,
            ),
            MdInline::Strike(children) => append_inlines(
                children,
                base_font,
                mono_font,
                theme.text_muted.into(),
                bold,
                italic,
                true,
                link_url,
                theme,
                text,
                runs,
                links,
            ),
            MdInline::Code(code) => {
                if code.is_empty() {
                    continue;
                }
                let padded = format!(" {code} ");
                let code_color: Hsla = if link_url.is_some() {
                    link_color
                } else {
                    gpui::rgb(0x93C5FD).into()
                };
                text.push_str(&padded);
                runs.push(TextRun {
                    len: padded.len(),
                    font: mono_font.clone(),
                    color: code_color,
                    background_color: Some(gpui::rgba(0xFFFFFF14).into()),
                    underline: underline_style,
                    ..Default::default()
                });
            }
            MdInline::Link { children, url } => {
                let start = text.len();
                append_inlines(
                    children,
                    base_font,
                    mono_font,
                    link_color,
                    bold,
                    italic,
                    strike,
                    Some(url),
                    theme,
                    text,
                    runs,
                    links,
                );
                let end = text.len();
                if end > start {
                    links.push(MdLinkRange {
                        byte_start: start,
                        byte_end: end,
                        url: url.clone(),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_lists_code_quotes_and_tables() {
        let md = "\
# Termite

A **fast** terminal with `GPUI` and [GitHub](https://github.com/RafiPibe/Termite).

> Blockquote *line*

- [x] Blocks
- [ ] Split panes

| Key | Action |
| --- | --- |
| `⌘T` | New tab |

```rust
fn main() {}
```
";
        let blocks = parse_markdown(md);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MdBlock::Paragraph { .. }));
        assert!(matches!(blocks[2], MdBlock::Blockquote(_)));
        assert!(matches!(blocks[3], MdBlock::List { ordered: false, .. }));
        assert!(matches!(blocks[4], MdBlock::Table { .. }));
        assert!(matches!(
            &blocks[5],
            MdBlock::CodeBlock {
                lang: Some(l),
                code,
            } if l == "rust" && code == "fn main() {}"
        ));

        if let MdBlock::List { items, .. } = &blocks[3] {
            assert_eq!(items[0].checked, Some(true));
            assert_eq!(items[1].checked, Some(false));
        } else {
            panic!("expected list block");
        }

        if let MdBlock::Table { headers, rows } = &blocks[4] {
            assert_eq!(headers.len(), 2);
            assert_eq!(rows.len(), 1);
        } else {
            panic!("expected table block");
        }
    }

    #[test]
    fn does_not_break_snake_case_as_italic() {
        let inlines = parse_inlines("hello_world_test and *italic*");
        assert_eq!(
            inlines,
            vec![
                MdInline::Text("hello_world_test and ".to_string()),
                MdInline::Italic(vec![MdInline::Text("italic".to_string())]),
            ]
        );
    }

    #[test]
    fn parses_github_html_header_images_and_code_in_links() {
        let md = "\
<p align=\"center\">
  <img src=\"assets/termite-icon.png\" alt=\"Termite\" width=\"128\" />
</p>

<h1 align=\"center\">Termite</h1>

<p align=\"center\">
  A fast terminal.
</p>

Powered by [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal).
";
        let blocks = parse_markdown(md);
        assert_eq!(
            blocks[0],
            MdBlock::Image {
                src: "assets/termite-icon.png".to_string(),
                alt: "Termite".to_string(),
                width: Some(128.0),
                centered: true,
            }
        );
        assert!(matches!(
            &blocks[1],
            MdBlock::Heading {
                level: 1,
                centered: true,
                ..
            }
        ));
        assert!(matches!(&blocks[2], MdBlock::Paragraph { centered: true, .. }));
        if let MdBlock::Paragraph { inlines, .. } = &blocks[3] {
            assert!(matches!(
                &inlines[1],
                MdInline::Link { children, .. }
                if children == &vec![MdInline::Code("alacritty_terminal".to_string())]
            ));
        } else {
            panic!("expected paragraph with code link");
        }
    }

    #[test]
    fn parses_callouts_nested_links_html_anchors_and_slugs() {
        let md = "\
> [!TIP]
> Grant Full Disk Access.

> [!WARNING]
> Check this line.

Read [Rust](https://en.wikipedia.org/wiki/Rust_(programming_language)) and [![badge](b.png)](https://example.com).

<p align=\"center\"><a href=\"https://termite.dev\">Termite Home</a></p>
";
        let blocks = parse_markdown(md);
        assert!(matches!(
            &blocks[0],
            MdBlock::Callout {
                kind: MdCalloutKind::Tip,
                blocks: inner
            } if !inner.is_empty()
        ));
        assert!(matches!(
            &blocks[1],
            MdBlock::Callout {
                kind: MdCalloutKind::Warning,
                ..
            }
        ));
        if let MdBlock::Paragraph { inlines, .. } = &blocks[2] {
            assert!(matches!(
                &inlines[1],
                MdInline::Link { url, .. }
                if url == "https://en.wikipedia.org/wiki/Rust_(programming_language)"
            ));
            assert!(matches!(
                &inlines[3],
                MdInline::Link { url, .. } if url == "https://example.com"
            ));
        } else {
            panic!("expected paragraph with nested links");
        }
        if let MdBlock::Paragraph {
            centered: true,
            inlines,
        } = &blocks[3]
        {
            assert!(matches!(
                &inlines[0],
                MdInline::Link { url, .. } if url == "https://termite.dev"
            ));
        } else {
            panic!("expected centered html anchor paragraph");
        }
        assert_eq!(
            heading_slug(&parse_inlines("Getting Started (`macOS` & Linux)!")),
            "getting-started-macos-linux"
        );
    }
}
