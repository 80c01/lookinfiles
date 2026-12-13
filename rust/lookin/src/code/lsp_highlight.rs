//! textDocument/documentHighlight: the places of the symbol at the cursor
//! in its file (src/code/lsp_highlight.h)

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

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_highlight_parse(result: *const JsonValue) -> *mut GArray {
    if result.is_null() {
        return null_mut();
    }
    match jv::json_value_get_type(result) {
        // null: none
        jv::KEYWORD => return glib::array_from::<LspHighlight>(&[]),
        jv::ARRAY => {}
        _ => return null_mut(),
    }
    let mut out = Vec::new();
    for i in 0..jv::json_value_get_length(result) {
        let item = jv::json_value_get_item(result, i);
        let range = jv::member(item, c"range");
        let (start, end) = (jv::member(range, c"start"), jv::member(range, c"end"));
        let mut h = LspHighlight {
            line: jv::whole_member(start, c"line"),
            column: jv::whole_member(start, c"character"),
            end_line: jv::whole_member(end, c"line"),
            end_column: jv::whole_member(end, c"character"),
            kind: KIND_TEXT,
        };
        if h.line < 0 || h.column < 0 || h.end_line < 0 || h.end_column < 0 {
            continue;
        }
        if h.end_line < h.line || (h.end_line == h.line && h.end_column <= h.column) {
            continue;
        }
        let kind = jv::whole_member(item, c"kind");
        if kind == KIND_READ || kind == KIND_WRITE {
            h.kind = kind;
        }
        out.push(h);
    }
    glib::array_from(&out)
}
