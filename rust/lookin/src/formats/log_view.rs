//! Log file preview (src/formats/log_view.h)

use crate::preview::preview_doc::{self as doc, PreviewDoc};
use crate::glib;
use std::ffi::{c_char, c_int, c_uint};

// LogLevel
const NONE: c_int = 0;
const DEBUG: c_int = 1;
const INFO: c_int = 2;
const WARNING: c_int = 3;
const ERROR: c_int = 4;

/// LOG_VIEW_MAX_LINES
const MAX_LINES: u32 = 5000;

/// LogStats
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LogStats {
    pub lines: c_uint,
    pub errors: c_uint,
    pub warnings: c_uint,
}

fn digits(p: &[u8], n: usize) -> bool {
    p.len() >= n && p[..n].iter().all(u8::is_ascii_digit)
}

fn at(p: &[u8], i: usize) -> u8 {
    p.get(i).copied().unwrap_or(0)
}

/// "10:00:00" with optional fraction at the start of p: its length or 0
fn clock_length(p: &[u8]) -> usize {
    if !(digits(p, 2) && at(p, 2) == b':' && digits(&p[3..], 2)) {
        return 0;
    }
    let mut n = 5;
    if at(p, n) == b':' && digits(&p[n + 1..], 2) {
        n += 3;
    }
    if matches!(at(p, n), b'.' | b',') {
        let k = n + 1 + p[n + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if k > n + 1 {
            n = k;
        }
    }
    n
}

/// Time zone after a time: "Z", "+02:00", "+0200", " UTC"
fn zone_length(p: &[u8]) -> usize {
    if at(p, 0) == b'Z' {
        return 1;
    }
    if p.len() >= 5 && matches!(p[0], b'+' | b'-') && digits(&p[1..], 2) {
        if p.len() >= 6 && p[3] == b':' && digits(&p[4..], 2) {
            return 6;
        }
        return if digits(&p[3..], 2) { 5 } else { 0 };
    }
    if p.starts_with(b" UTC") {
        4
    } else {
        0
    }
}

const MONTHS: [&[u8; 3]; 12] = [b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec"];

pub fn timestamp_length(line: &[u8]) -> usize {
    let bracket = at(line, 0) == b'[';
    let start = bracket as usize;
    let p = &line[start..];
    let rest = p.len();
    let mut n = 0;
    // 2026-10-29[T ]10:00:00[.123][Z]
    if digits(p, 4) && rest > 10 && matches!(p[4], b'-' | b'/') && digits(&p[5..], 2) && p[7] == p[4] && digits(&p[8..], 2) {
        n = 10;
        if matches!(at(p, n), b'T' | b' ') {
            let c = clock_length(&p[n + 1..]);
            if c > 0 {
                n += 1 + c;
                n += zone_length(&p[n..]);
            }
        }
    } else if rest >= 15 {
        // syslog: "Oct 29 10:00:00"
        if MONTHS.iter().any(|m| p.starts_with(*m)) && p[3] == b' ' && (p[4] == b' ' || p[4].is_ascii_digit()) && p[5].is_ascii_digit() && p[6] == b' ' {
            let c = clock_length(&p[7..]);
            n = if c > 0 { 7 + c } else { 0 };
        }
    }
    if n == 0 {
        // 10:00:00.123 alone, or an epoch time 1761732000[.123]
        n = clock_length(p);
        if n == 0 && digits(p, 10) && (rest == 10 || !p[10].is_ascii_digit()) {
            n = 10;
            if at(p, n) == b'.' {
                n += 1 + p[n + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            }
        }
    }
    if n == 0 {
        0
    } else if bracket {
        if at(line, start + n) == b']' {
            start + n + 1
        } else {
            0
        }
    } else {
        n
    }
}

const LEVELS: [(&str, c_int); 18] = [
    ("ERROR", ERROR),
    ("ERR", ERROR),
    ("FATAL", ERROR),
    ("CRITICAL", ERROR),
    ("CRIT", ERROR),
    ("PANIC", ERROR),
    ("SEVERE", ERROR),
    ("EMERG", ERROR),
    ("ALERT", ERROR),
    ("FAILED", ERROR),
    ("FAIL", ERROR),
    ("WARNING", WARNING),
    ("WARN", WARNING),
    ("INFO", INFO),
    ("NOTICE", INFO),
    ("DEBUG", DEBUG),
    ("TRACE", DEBUG),
    ("VERBOSE", DEBUG),
];

/// The level of a line, the start and length of its level word
pub fn line_level(line: &[u8]) -> (c_int, usize, usize) {
    let len = line.len();
    let from = timestamp_length(line);
    let to = len.min(from + 80);
    let mut i = from;
    while i < to {
        if !line[i].is_ascii_alphabetic() || (i > 0 && line[i - 1].is_ascii_alphanumeric()) {
            i += 1;
            continue;
        }
        let j = i + line[i..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
        if j < len && (line[j].is_ascii_alphanumeric() || line[j] == b'_') {
            i = j + 1;
            continue;
        }
        // Upper case words, or Title / lower case inside brackets / before ':'
        let word = &line[i..j];
        let upper = word.iter().all(u8::is_ascii_uppercase);
        let marked = (i > 0 && matches!(line[i - 1], b'[' | b'<')) || (j < len && matches!(line[j], b']' | b':' | b'>'));
        if upper || marked {
            if let Some(&(_, level)) = LEVELS.iter().find(|(w, _)| word.eq_ignore_ascii_case(w.as_bytes())) {
                return (level, i, j - i);
            }
        }
        i = j + 1;
    }
    (NONE, 0, 0)
}

/// # Safety
/// `line` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn log_view_timestamp_length(line: *const c_char, len: usize) -> usize {
    if line.is_null() || len == 0 {
        return 0;
    }
    timestamp_length(std::slice::from_raw_parts(line.cast(), len))
}

/// # Safety
/// `line` holds len bytes; `word_start` and `word_len` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn log_view_line_level(line: *const c_char, len: usize, word_start: *mut usize, word_len: *mut usize) -> c_int {
    let line = if line.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(line.cast(), len) };
    let (level, start, n) = line_level(line);
    if level != NONE {
        if !word_start.is_null() {
            *word_start = start;
        }
        if !word_len.is_null() {
            *word_len = n;
        }
    }
    level
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes; `stats` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn log_view_append(d: *mut PreviewDoc, text: *const c_char, len: usize, stats: *mut LogStats) {
    let text: &[u8] = if text.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
    // Start of the last MAX_LINES lines
    let mut start = len;
    let mut count = 0;
    while start > 0 {
        let k = start - 1;
        if text[k] == b'\n' && k + 1 < len {
            count += 1;
            if count >= MAX_LINES {
                start = k + 1;
                break;
            }
        }
        start = k;
    }
    let mut s = LogStats::default();
    let mut rest = &text[start..];
    while !rest.is_empty() {
        let nl = rest.iter().position(|&c| c == b'\n');
        let line = &rest[..nl.unwrap_or(rest.len())];
        let shown = line.strip_suffix(b"\r").unwrap_or(line);
        let line_start = doc::preview_doc_offset(d);
        doc::append(d, shown);
        doc::append(d, b"\n");
        s.lines += 1;
        let ts = timestamp_length(shown);
        if ts > 0 {
            let chars = glib::utf8_strlen(&shown[..ts]) as c_int;
            doc::preview_doc_add_span(d, line_start, line_start + chars, doc::STYLE_DIM);
        }
        let (level, ws, wl) = line_level(shown);
        if level != NONE {
            let a = line_start + glib::utf8_strlen(&shown[..ws]) as c_int;
            let style = match level {
                ERROR => doc::STYLE_ERROR,
                WARNING => doc::STYLE_WARNING,
                INFO => doc::STYLE_INFO,
                _ => doc::STYLE_DIM,
            };
            doc::preview_doc_add_span(d, a, a + wl as c_int, style);
            if level == ERROR || level == WARNING {
                doc::preview_doc_add_span(d, a, a + wl as c_int, doc::STYLE_BOLD);
            }
            s.errors += (level == ERROR) as c_uint;
            s.warnings += (level == WARNING) as c_uint;
        }
        match nl {
            Some(n) => rest = &rest[n + 1..],
            None => break,
        }
    }
    if !stats.is_null() {
        *stats = s;
    }
}
