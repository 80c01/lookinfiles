//! Expand / shrink selection without a language server
//! (code/selection_ranges.rs)
#![forbid(unsafe_code)]

use crate::code::code_symbol::CodeLang;

/// SelectionRange: byte offsets, end excluded
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionRange {
    pub start: usize,
    pub end: usize,
}

/// g_utf8_skip: the length of the character a lead byte starts
fn utf8_skip(b: u8) -> usize {
    match b {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        0xF8..=0xFB => 5,
        0xFC..=0xFD => 6,
        _ => 1,
    }
}

/// g_utf8_get_char() at byte i: (gunichar)-1 on a bad sequence; past the
/// end reads as NUL
fn get_char(s: &[u8], i: usize) -> u32 {
    let byte = |k: usize| s.get(k).copied().unwrap_or(0);
    let c = byte(i);
    let (len, mask) = match c {
        0x00..=0x7F => (1, 0x7F),
        _ if c & 0xE0 == 0xC0 => (2, 0x1F),
        _ if c & 0xF0 == 0xE0 => (3, 0x0F),
        _ if c & 0xF8 == 0xF0 => (4, 0x07),
        _ if c & 0xFC == 0xF8 => (5, 0x03),
        _ if c & 0xFE == 0xFC => (6, 0x01),
        _ => return u32::MAX,
    };
    let mut r = (c & mask) as u32;
    for k in 1..len {
        let b = byte(i + k);
        if b & 0xC0 != 0x80 {
            return u32::MAX;
        }
        r = (r << 6) | (b & 0x3F) as u32;
    }
    r
}

struct Text<'a> {
    bytes: &'a [u8],
    lang: CodeLang,
}

impl Text<'_> {
    fn word_char_at(&self, i: usize) -> bool {
        // g_utf8_get_char(): past the end reads as NUL
        self.lang.is_word_char(get_char(self.bytes, i))
    }
}

fn add(out: &mut Vec<SelectionRange>, start: usize, end: usize, at: usize) {
    if start < end && start <= at && end >= at {
        out.push(SelectionRange { start, end });
    }
}

fn is_quote(c: u8) -> bool {
    matches!(c, b'"' | b'\'' | b'`')
}

/// The end of the string opened at i (its closing quote), or 0 when it is
/// not closed on its line
fn string_end(text: &[u8], i: usize) -> usize {
    let q = text[i];
    let mut j = i + 1;
    while j < text.len() && text[j] != b'\n' {
        if text[j] == b'\\' {
            j += 1;
            if j >= text.len() || text[j] == b'\n' {
                return 0;
            }
        } else if text[j] == q {
            return j;
        }
        j += 1;
    }
    0
}

fn closer_of(c: u8) -> u8 {
    match c {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        _ => 0,
    }
}

/// The bracket closing the one opened at open, or len
fn matching_closer(text: &[u8], open: usize) -> usize {
    let mut stack = vec![closer_of(text[open])];
    let mut i = open + 1;
    while i < text.len() {
        let c = text[i];
        if is_quote(c) {
            let e = string_end(text, i);
            if e > 0 {
                i = e;
            }
        } else if closer_of(c) != 0 {
            stack.push(closer_of(c));
        } else if matches!(c, b')' | b']' | b'}') {
            if Some(&c) != stack.last() {
                break; // not balanced
            }
            stack.pop();
            if stack.is_empty() {
                break;
            }
        }
        i += 1;
    }
    if stack.is_empty() {
        i
    } else {
        text.len()
    }
}

impl Text<'_> {
    /// The ranges around at, smallest first, each containing the one before
    fn compute(&self, at: usize) -> Vec<SelectionRange> {
        let text = self.bytes;
        let len = text.len();
        let at = at.min(len);
        let mut all = Vec::new();
        // The word
        let (mut ws, mut we) = (at, at);
        while ws > 0 {
            // g_utf8_find_prev_char: back over continuation bytes
            let mut p = ws - 1;
            while p > 0 && text[p] & 0xC0 == 0x80 {
                p -= 1;
            }
            if text[p] & 0xC0 == 0x80 || !self.word_char_at(p) {
                break;
            }
            ws = p;
        }
        while we < len && self.word_char_at(we) {
            we += utf8_skip(text[we]);
        }
        add(&mut all, ws, we, at);
        // The line, without its indentation
        let (mut ls, mut le) = (at, at);
        while ls > 0 && text[ls - 1] != b'\n' {
            ls -= 1;
        }
        while le < len && text[le] != b'\n' {
            le += 1;
        }
        let mut indent = ls;
        while indent < le && matches!(text[indent], b' ' | b'\t') {
            indent += 1;
        }
        add(&mut all, indent, le, at);
        // Brackets open at at, outermost first; strings skipped
        let mut opens: Vec<usize> = Vec::new();
        let mut i = 0;
        while i < at {
            let c = text[i];
            if is_quote(c) {
                let e = string_end(text, i);
                if e > 0 && e < at {
                    i = e;
                } else if e >= at {
                    add(&mut all, i + 1, e, at); // at is in this string
                    add(&mut all, i, e + 1, at);
                    break;
                }
            } else if closer_of(c) != 0 {
                opens.push(i);
            } else if matches!(c, b')' | b']' | b'}') {
                if let Some(&o) = opens.last() {
                    if closer_of(text[o]) == c {
                        opens.pop();
                    }
                }
            }
            i += 1;
        }
        for &o in &opens {
            let c = matching_closer(text, o);
            if c < len {
                add(&mut all, o + 1, c, at);
                add(&mut all, o, c + 1, at);
            }
        }
        add(&mut all, 0, len, at);
        // Smallest first (then the later start), each containing the one before
        all.sort_by(|x, y| (x.end - x.start).cmp(&(y.end - y.start)).then(y.start.cmp(&x.start)));
        let mut out: Vec<SelectionRange> = Vec::new();
        for r in all {
            if let Some(last) = out.last() {
                if r.start > last.start || r.end < last.end || r == *last {
                    continue;
                }
            }
            out.push(r);
        }
        out
    }
}

/// The ranges around byte at of a text in a language (CodeLang), smallest
/// first
pub fn selection_ranges_compute(text: &[u8], at: usize, lang: CodeLang) -> Vec<SelectionRange> {
    (Text { bytes: text, lang }).compute(at)
}

/// The first range strictly holding start..end
pub fn selection_ranges_around(ranges: &[SelectionRange], start: usize, end: usize) -> Option<&SelectionRange> {
    ranges.iter().find(|r| r.start <= start && r.end >= end && (r.start != start || r.end != end))
}
