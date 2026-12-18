//! textDocument/documentHighlight: the places of the symbol at the cursor
//! in its file (code/lsp_highlight.rs)

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, GArray};
use std::ffi::c_int;
use std::ptr::null_mut;

// LspHighlightKind
const KIND_TEXT: c_int = 1;
const KIND_READ: c_int = 2;
const KIND_WRITE: c_int = 3;

/// LspHighlight
#[repr(C)]
#[derive(Clone, Copy)]
struct LspHighlight {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
    kind: c_int,
}

/// A whole number >= 0 member of v, or -1
fn whole(v: Option<&JsonValue>, key: &[u8]) -> c_int {
    v.map_or(-1, |v| v.whole_member(key))
}

/// # Safety
/// `result` is NULL or a JsonValue.
pub unsafe extern "C" fn lsp_highlight_parse(result: *const JsonValue) -> *mut GArray {
    let Some(result) = result.as_ref() else { return null_mut() };
    match result.kind() {
        // null: none
        jv::KEYWORD => return glib::array_from::<LspHighlight>(&[]),
        jv::ARRAY => {}
        _ => return null_mut(),
    }
    let mut out = Vec::new();
    for i in 0..result.len() {
        let item = result.item(i);
        let range = item.and_then(|i| i.get(b"range"));
        let (start, end) = (range.and_then(|r| r.get(b"start")), range.and_then(|r| r.get(b"end")));
        let mut h = LspHighlight {
            line: whole(start, b"line"),
            column: whole(start, b"character"),
            end_line: whole(end, b"line"),
            end_column: whole(end, b"character"),
            kind: KIND_TEXT,
        };
        if h.line < 0 || h.column < 0 || h.end_line < 0 || h.end_column < 0 {
            continue;
        }
        if h.end_line < h.line || (h.end_line == h.line && h.end_column <= h.column) {
            continue;
        }
        let kind = whole(item, b"kind");
        if kind == KIND_READ || kind == KIND_WRITE {
            h.kind = kind;
        }
        out.push(h);
    }
    glib::array_from(&out)
}
