//! Shared UTF-8 / UTF-16 text editing, cursor navigation, IME, and paste helpers
//! used by both the command prompt editor and the Markdown editor.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

pub fn previous_grapheme(s: &str, offset: usize) -> usize {
    s.grapheme_indices(true)
        .rev()
        .find_map(|(idx, _)| (idx < offset).then_some(idx))
        .unwrap_or(0)
}

pub fn next_grapheme(s: &str, offset: usize) -> usize {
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

pub fn line_start_offset(s: &str, offset: usize) -> usize {
    s[..offset.min(s.len())]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0)
}

pub fn line_end_offset(s: &str, offset: usize) -> usize {
    let start = offset.min(s.len());
    s[start..]
        .find('\n')
        .map(|i| start + i)
        .unwrap_or(s.len())
}

pub fn advance_chars(s: &str, line_start: usize, line_end: usize, col: usize) -> usize {
    s[line_start..line_end]
        .char_indices()
        .nth(col)
        .map(|(i, _)| line_start + i)
        .unwrap_or(line_end)
}

pub fn utf8_offset_from_utf16(content: &str, offset: usize) -> usize {
    let mut utf8 = 0;
    let mut utf16 = 0;
    for ch in content.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

pub fn utf8_offset_to_utf16(content: &str, offset: usize) -> usize {
    let clamped = offset.min(content.len());
    content[..clamped].chars().map(char::len_utf16).sum()
}

pub fn utf8_range_from_utf16(content: &str, range_utf16: &Range<usize>) -> Range<usize> {
    utf8_offset_from_utf16(content, range_utf16.start)
        ..utf8_offset_from_utf16(content, range_utf16.end)
}

pub fn utf8_range_to_utf16(content: &str, range: &Range<usize>) -> Range<usize> {
    utf8_offset_to_utf16(content, range.start)..utf8_offset_to_utf16(content, range.end)
}

pub fn compute_marked_selection_utf8(
    content: &str,
    range_start: usize,
    new_text: &str,
    new_selected_range_utf16: Option<Range<usize>>,
) -> Range<usize> {
    let clamped_start = range_start.min(content.len());
    let insertion_start_utf16 = utf8_offset_to_utf16(content, clamped_start);
    let inserted_len_utf16 = new_text.encode_utf16().count();
    new_selected_range_utf16
        .map(|sel| {
            let s = insertion_start_utf16 + sel.start.min(inserted_len_utf16);
            let e = insertion_start_utf16 + sel.end.min(inserted_len_utf16);
            utf8_offset_from_utf16(content, s)..utf8_offset_from_utf16(content, e)
        })
        .unwrap_or_else(|| {
            let end = (clamped_start + new_text.len()).min(content.len());
            end..end
        })
}

pub fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn cursor_offset(selected_range: &Range<usize>, selection_reversed: bool) -> usize {
    if selection_reversed {
        selected_range.start
    } else {
        selected_range.end
    }
}

pub fn select_to_offset(
    selected_range: &Range<usize>,
    selection_reversed: bool,
    offset: usize,
) -> (Range<usize>, bool) {
    if selection_reversed {
        if offset < selected_range.end {
            (offset..selected_range.end, true)
        } else {
            (selected_range.end..offset, false)
        }
    } else if offset > selected_range.start {
        (selected_range.start..offset, false)
    } else {
        (offset..selected_range.start, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigates_graphemes_words_and_lines() {
        let s = "echo hello-world\nnext line";
        assert_eq!(previous_word_boundary(s, 16), 5);
        assert_eq!(next_word_boundary(s, 5), 16);
        assert_eq!(line_start_offset(s, 20), 17);
        assert_eq!(line_end_offset(s, 2), 16);
        assert_eq!(advance_chars(s, 17, s.len(), 4), 21);

        let emoji = "a🚀b";
        assert_eq!(next_grapheme(emoji, 0), 1);
        assert_eq!(next_grapheme(emoji, 1), 5);
        assert_eq!(previous_grapheme(emoji, 5), 1);
    }

    #[test]
    fn converts_utf16_ranges_and_normalizes_newlines() {
        let content = "🚀 日本語 café 你好 world";
        let range_start = "🚀 日本語 café ".len();
        let new_text = "你好";
        let sel = compute_marked_selection_utf8(content, range_start, new_text, Some(1..2));
        assert_eq!(&content[sel], "好");

        let clamped = compute_marked_selection_utf8(content, range_start, new_text, Some(0..999));
        assert_eq!(&content[clamped], "你好");

        let r_utf8 = range_start..range_start + new_text.len();
        let r_utf16 = utf8_range_to_utf16(content, &r_utf8);
        assert_eq!(utf8_range_from_utf16(content, &r_utf16), r_utf8);

        assert_eq!(normalize_line_endings("a\r\nb\rc\nd"), "a\nb\nc\nd");

        assert_eq!(cursor_offset(&(2..5), false), 5);
        assert_eq!(cursor_offset(&(2..5), true), 2);
        assert_eq!(select_to_offset(&(2..5), false, 1), (1..2, true));
        assert_eq!(select_to_offset(&(2..5), true, 8), (5..8, false));
    }
}
