//! textDocument/selectionRange: the ranges around one position, smallest
//! first (src/code/lsp_selection.h)

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, cstr, strdup, GArray};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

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

extern "C" {
    fn lsp_params_document(path: *const c_char) -> *mut c_char;
}

/// # Safety
/// `path` is a C string.
#[no_mangle]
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

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_selection_parse(result: *const JsonValue) -> *mut GArray {
    if result.is_null() || jv::json_value_get_type(result) != jv::ARRAY || jv::json_value_get_length(result) == 0 {
        return null_mut();
    }
    let mut out = Vec::new();
    let mut sel = jv::json_value_get_item(result, 0);
    let mut depth = 0;
    while !sel.is_null() && jv::json_value_get_type(sel) == jv::OBJECT && depth < SELECTION_DEPTH_MAX {
        let range = jv::member(sel, c"range");
        let (start, end) = (jv::member(range, c"start"), jv::member(range, c"end"));
        let s = LspSelection {
            line: jv::whole_member(start, c"line"),
            column: jv::whole_member(start, c"character"),
            end_line: jv::whole_member(end, c"line"),
            end_column: jv::whole_member(end, c"character"),
        };
        if s.line >= 0 && s.column >= 0 && s.end_line >= 0 && s.end_column >= 0 {
            out.push(s);
        }
        sel = jv::json_value_get(sel, c"parent".as_ptr());
        depth += 1;
    }
    if out.is_empty() {
        return null_mut();
    }
    glib::array_from(&out)
}
