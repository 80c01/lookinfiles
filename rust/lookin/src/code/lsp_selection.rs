//! textDocument/selectionRange: the ranges around one position, smallest
//! first (code/lsp_selection.rs)

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, cstr, strdup, GArray};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;
use crate::code::lsp_protocol::lsp_params_document;

const SELECTION_DEPTH_MAX: usize = 200;

/// LspSelection
#[repr(C)]
#[derive(Clone, Copy)]
struct LspSelection {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_selection_params(path: *const c_char, line: c_int, column: c_int) -> *mut c_char {
    // {"textDocument":{...}}
    let doc = lsp_params_document(path);
    let text = cstr(doc).unwrap_or_default();
    if text.last() != Some(&b'}') {
        return doc;
    }
    let out = [&text[..text.len() - 1], format!(",\"positions\":[{{\"line\":{},\"character\":{}}}]}}", line.max(0), column.max(0)).as_bytes()].concat();
    glib::g_free(doc.cast());
    strdup(&out)
}

/// A whole number >= 0 member of v, or -1
fn whole(v: Option<&JsonValue>, key: &[u8]) -> c_int {
    v.map_or(-1, |v| v.whole_member(key))
}

/// # Safety
/// `result` is NULL or a JsonValue.
pub unsafe extern "C" fn lsp_selection_parse(result: *const JsonValue) -> *mut GArray {
    let Some(result) = result.as_ref().filter(|r| r.kind() == jv::ARRAY && !r.is_empty()) else { return null_mut() };
    let mut out = Vec::new();
    let mut sel = result.item(0);
    let mut depth = 0;
    while let Some(cur) = sel.filter(|s| s.kind() == jv::OBJECT && depth < SELECTION_DEPTH_MAX) {
        let range = cur.get(b"range");
        let (start, end) = (range.and_then(|r| r.get(b"start")), range.and_then(|r| r.get(b"end")));
        let s = LspSelection {
            line: whole(start, b"line"),
            column: whole(start, b"character"),
            end_line: whole(end, b"line"),
            end_column: whole(end, b"character"),
        };
        if s.line >= 0 && s.column >= 0 && s.end_line >= 0 && s.end_column >= 0 {
            out.push(s);
        }
        sel = cur.get(b"parent");
        depth += 1;
    }
    if out.is_empty() {
        return null_mut();
    }
    glib::array_from(&out)
}
