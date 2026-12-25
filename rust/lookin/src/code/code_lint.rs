//! Built-in syntax diagnostics for structured formats (JSON, TOML, YAML,
//! XML) (code/code_lint.rs)
#![forbid(unsafe_code)]

use crate::code::lsp_protocol::LspDiagnostic;
use crate::code::lsp_protocol::Severity;
use crate::core::file_types::file_kind_from_name;
use crate::core::file_types::FileKind;
use crate::formats::json_view::json_view_append;
use crate::formats::toml_view::toml_view_append;
use crate::formats::xml_view::xml_view_append;
use crate::formats::yaml_view::yaml_view_append;
use crate::glib;
use crate::preview::preview_doc::OwnedDoc;

const MAX_BYTES: usize = 512 * 1024;
// LspSeverity

fn source_name(kind: FileKind) -> Option<&'static str> {
    match kind {
        FileKind::Json => Some("json"),
        FileKind::Toml => Some("toml"),
        FileKind::Yaml => Some("yaml"),
        FileKind::Xml => Some("xml"),
        _ => None,
    }
}

/// The source of the diagnostics of a file ("json"...), None when it has none
pub fn code_lint_source_name(path: &[u8]) -> Option<&'static str> {
    if path.is_empty() {
        return None;
    }
    source_name(file_kind_from_name(path))
}

/// Parse "line 3, column 5: msg" (or any localized variant with two
/// unsigned numbers before ':') into 0-based line/col and the message
fn parse_error_location(raw: &[u8]) -> (i32, i32, Vec<u8>) {
    if let Some(colon) = raw.iter().position(|&c| c == b':') {
        let mut nums = [0u32; 2];
        let mut found = 0;
        let mut p = 0;
        while p < colon && found < 2 {
            if raw[p].is_ascii_digit() {
                let mut v: u64 = 0;
                while p < colon && raw[p].is_ascii_digit() {
                    v = v.wrapping_mul(10).wrapping_add((raw[p] - b'0') as u64);
                    p += 1;
                }
                nums[found] = v.min(i32::MAX as u64) as u32;
                found += 1;
            } else {
                p += 1;
            }
        }
        if found >= 1 {
            let line = nums[0].saturating_sub(1) as i32;
            let col = if found >= 2 { nums[1].saturating_sub(1) as i32 } else { 0 };
            let mut m = colon + 1;
            while m < raw.len() && (raw[m] == b' ' || raw[m] == b'\t') {
                m += 1;
            }
            let msg = if m < raw.len() { raw[m..].to_vec() } else { raw.to_vec() };
            return (line, col, msg);
        }
    }
    (0, 0, raw.to_vec())
}

/// Byte slice [start, end) of 0-based line in text
fn line_bounds(text: &[u8], target: i32) -> Option<(usize, usize)> {
    let mut pos = 0;
    let mut line = 0;
    while line < target && pos < text.len() {
        let nl = text[pos..].iter().position(|&c| c == b'\n')?;
        pos += nl + 1;
        line += 1;
    }
    if line != target {
        return None;
    }
    let mut end = text[pos..].iter().position(|&c| c == b'\n').map_or(text.len(), |i| pos + i);
    if end > pos && text[end - 1] == b'\r' {
        end -= 1;
    }
    Some((pos, end))
}

/// Bytes of the UTF-8 character at s[0] (g_utf8_next_char())
fn char_len(b: u8) -> usize {
    match b {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

/// A 0-based character column to a byte column and a visible end column
/// covering the token at that point
fn resolve_span(text: &[u8], line: i32, char_col: i32) -> (i32, i32) {
    let Some((ls, le)) = line_bounds(text, line) else { return (0, 0) };
    let s = &text[ls..le];
    let end = s.len();
    let mut p = 0;
    let mut i = 0;
    while i < char_col && p < end {
        p += char_len(s[p]);
        i += 1;
    }
    p = p.min(end);
    let mut q = p;
    while q < end && !s[q].is_ascii_whitespace() && s[q] != b',' && s[q] != b'}' && s[q] != b']' {
        q += char_len(s[q]);
    }
    if q == p && q < end {
        q += char_len(s[q]);
    }
    (p as i32, q.min(end) as i32)
}

/// The diagnostics of a file's text (at most one: the first syntax error)
pub fn code_lint_check(path: &[u8], t: &[u8]) -> Vec<LspDiagnostic> {
    let mut out = Vec::new();
    let Some(src) = code_lint_source_name(path) else {
        return out;
    };
    if t.is_empty() || t.len() > MAX_BYTES {
        return out;
    }
    if t.iter().all(u8::is_ascii_whitespace) {
        return out;
    }
    let mut doc = OwnedDoc::new();
    // The error of the safe parsers ("line 3, column 7: missing >")
    let mut message: Option<Vec<u8>> = None;
    let ok = match file_kind_from_name(path) {
        FileKind::Json => match json_view_append(&mut doc.writer(), t) {
            Ok(_) => 1,
            Err(m) => {
                message = Some(m.message().as_bytes().to_vec()).filter(|m| !m.is_empty());
                0
            }
        },
        FileKind::Toml => match toml_view_append(&mut doc.writer(), t, false, None) {
            Ok(_) => 1,
            Err(m) => {
                message = Some(m.message().as_bytes().to_vec()).filter(|m| !m.is_empty());
                0
            }
        },
        FileKind::Yaml => match yaml_view_append(&mut doc.writer(), t, false, None) {
            Ok(_) => 1,
            Err(m) => {
                message = Some(m.message().as_bytes().to_vec()).filter(|m| !m.is_empty());
                0
            }
        },
        FileKind::Xml => match xml_view_append(&mut doc.writer(), t, false, None) {
            Ok(_) => 1,
            Err(m) => {
                message = Some(m.message().as_bytes().to_vec()).filter(|m| !m.is_empty());
                0
            }
        },
        _ => 1,
    };
    drop(doc);
    if ok == 0 && message.is_some() {
        let (line, char_col, msg) = match message.as_deref() {
            Some(r) => parse_error_location(r),
            None => (0, 0, Vec::new()),
        };
        let (col, end_col) = resolve_span(t, line, char_col);
        out.push(LspDiagnostic {
            line,
            column: col,
            end_line: line,
            end_column: end_col,
            severity: Severity::Error,
            message: glib::lossy(&msg),
            source: Some(src.to_owned()),
        });
    }
    out
}
