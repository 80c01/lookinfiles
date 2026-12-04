//! Text edits of LSP and the identifiers of a buffer (src/code/lsp_edit.h)

use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

// GIOErrorEnum
const IO_ERROR_INVALID_ARGUMENT: c_int = 13;

/// LspTextEdit (lsp_protocol.h)
#[repr(C)]
struct LspTextEdit {
    start_line: c_int,
    start_col: c_int,
    end_line: c_int,
    end_col: c_int,
    new_text: *mut c_char,
}

extern "C" {
    fn lsp_column_to_byte(line: *const c_char, len: isize, column: c_int, utf8: Gboolean) -> c_int;
    fn code_is_word_char(lang: c_int, c: u32) -> Gboolean;
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

/// The byte offset of an LSP position
unsafe fn resolve_pos(text: &[u8], starts: &[usize], line: c_int, col: c_int, utf8: Gboolean) -> usize {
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
    let byte_col = lsp_column_to_byte(text.as_ptr().add(ls).cast(), (le - ls) as isize, col, utf8);
    ls + byte_col.max(0) as usize
}

unsafe fn fail(error: *mut *mut c_void, msg: &std::ffi::CStr) -> *mut c_char {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_ARGUMENT, msg.as_ptr());
    null_mut()
}

/// # Safety
/// `text` is NULL or a C string; `edits` NULL or an array of LspTextEdit*
/// (NULL items skipped); `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn lsp_edit_apply(text: *const c_char, edits: *mut GPtrArray, utf8_positions: Gboolean, error: *mut *mut c_void) -> *mut c_char {
    let t = cstr(text).unwrap_or_default();
    let edits = glib::ptr_array_items::<LspTextEdit>(edits);
    if edits.is_empty() {
        return strdup(t);
    }
    let starts: Vec<usize> = std::iter::once(0).chain(t.iter().enumerate().filter(|&(_, &c)| c == b'\n').map(|(i, _)| i + 1)).collect();
    // (start, end, order, new text)
    let mut resolved: Vec<(usize, usize, usize, &[u8])> = Vec::with_capacity(edits.len());
    for (i, &te) in edits.iter().enumerate() {
        let Some(te) = te.as_ref() else { continue };
        let s = resolve_pos(t, &starts, te.start_line, te.start_col, utf8_positions);
        let e = resolve_pos(t, &starts, te.end_line, te.end_col, utf8_positions);
        if e < s {
            return fail(error, c"Invalid edit range (end before start)");
        }
        resolved.push((s, e, i, cstr(te.new_text).unwrap_or_default()));
    }
    resolved.sort_by_key(|&(s, e, o, _)| (s, e, o));
    if resolved.windows(2).any(|w| w[1].0 < w[0].1) {
        return fail(error, c"Overlapping text edits");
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
    strdup(&out)
}

/// # Safety
/// `text` is NULL or len bytes; `prefix` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn lsp_edit_buffer_identifiers(text: *const c_char, len: usize, lang: c_int, prefix: *const c_char, limit: c_uint) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    if text.is_null() || len == 0 || limit == 0 {
        return out;
    }
    let t = std::slice::from_raw_parts(text as *const u8, len);
    let prefix = cstr(prefix).unwrap_or_default();
    let pfx_low = prefix.to_ascii_lowercase();
    let word_char = |b: u8| code_is_word_char(lang, b as u32) != 0;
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
        glib::g_ptr_array_add(out, strdup(w).cast());
    }
    out
}
