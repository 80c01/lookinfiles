//! Text edits of LSP and the identifiers of a buffer (code/lsp_edit.rs)
#![forbid(unsafe_code)]

use crate::code::code_symbol::code_is_word_char;
use crate::code::code_symbol::CodeLang;
use crate::code::lsp_protocol::{lsp_column_to_byte, LspTextEdit};
use crate::glib;
use std::collections::HashSet;
use std::ffi::{c_int, c_uint};

/// The byte offset of an LSP position
fn resolve_pos(text: &[u8], starts: &[usize], line: c_int, col: c_int, utf8: bool) -> usize {
    if line < 0 {
        return 0;
    }
    let line = line as usize;
    if line >= starts.len() {
        return text.len();
    }
    let ls = starts[line];
    let mut le = starts.get(line + 1).copied().unwrap_or(text.len());
    // Strip the line ending (\n or \r\n)
    if le > ls && text[le - 1] == b'\n' {
        le -= 1;
    }
    if le > ls && text[le - 1] == b'\r' {
        le -= 1;
    }
    let byte_col = lsp_column_to_byte(&text[ls..le], col, utf8);
    ls + byte_col.max(0) as usize
}

/// text (up to a NUL) with edits applied, or why they cannot be
pub fn lsp_edit_apply(text: &[u8], edits: &[LspTextEdit], utf8_positions: bool) -> Result<Vec<u8>, &'static str> {
    let t = glib::until_nul(text);
    if edits.is_empty() {
        return Ok(t.to_vec());
    }
    let starts: Vec<usize> =
        std::iter::once(0).chain(t.iter().enumerate().filter(|&(_, &c)| c == b'\n').map(|(i, _)| i + 1)).collect();
    // (start, end, order, new text)
    let mut resolved: Vec<(usize, usize, usize, &[u8])> = Vec::with_capacity(edits.len());
    for (i, te) in edits.iter().enumerate() {
        let s = resolve_pos(t, &starts, te.start_line, te.start_col, utf8_positions);
        let e = resolve_pos(t, &starts, te.end_line, te.end_col, utf8_positions);
        if e < s {
            return Err("Invalid edit range (end before start)");
        }
        resolved.push((s, e, i, te.new_text.as_bytes()));
    }
    resolved.sort_by_key(|&(s, e, o, _)| (s, e, o));
    if resolved.windows(2).any(|w| w[1].0 < w[0].1) {
        return Err("Overlapping text edits");
    }
    let mut out = Vec::with_capacity(t.len());
    let mut cursor = 0;
    for &(s, e, _, new_text) in &resolved {
        if s > cursor {
            out.extend_from_slice(&t[cursor..s]);
        }
        out.extend_from_slice(new_text);
        cursor = e;
    }
    if cursor < t.len() {
        out.extend_from_slice(&t[cursor..]);
    }
    Ok(out)
}

/// The identifiers of text matching prefix (up to a NUL): those starting
/// with it, then those starting with it in any case, then those holding it;
/// at most limit
pub fn lsp_edit_buffer_identifiers(text: &[u8], lang: CodeLang, prefix: &[u8], limit: c_uint) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let len = text.len();
    if len == 0 || limit == 0 {
        return out;
    }
    let t = text;
    let prefix = glib::until_nul(prefix);
    let pfx_low = prefix.to_ascii_lowercase();
    let word_char = |b: u8| code_is_word_char(lang, b as u32);
    let mut seen: HashSet<&[u8]> = HashSet::new();
    // (rank, word): 0 exact-case prefix, 1 any-case prefix, 2 substring
    let mut hits: Vec<(c_int, &[u8])> = Vec::new();
    let mut i = 0;
    while i < len {
        let b = t[i];
        if !word_char(b) || b.is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < len && word_char(t[i]) {
            i += 1;
        }
        let raw = &t[start..i];
        if raw.len() < 2 || raw.len() > 128 || (!prefix.is_empty() && raw == prefix) {
            continue;
        }
        // g_strndup(): up to a NUL
        let word = glib::until_nul(raw);
        if seen.contains(word) {
            continue;
        }
        let rank = if prefix.is_empty() || word.starts_with(prefix) {
            0
        } else {
            let low = word.to_ascii_lowercase();
            if low.starts_with(&pfx_low) {
                1
            } else if low.windows(pfx_low.len()).any(|w| w == &pfx_low[..]) {
                2
            } else {
                -1
            }
        };
        if rank >= 0 {
            seen.insert(word);
            hits.push((rank, word));
        }
    }
    hits.sort();
    for &(_, w) in hits.iter().take(limit as usize) {
        out.push(w.to_vec());
    }
    out
}
