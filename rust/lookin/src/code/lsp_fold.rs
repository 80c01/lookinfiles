//! textDocument/foldingRange: whole-line ranges (src/code/lsp_fold.h)

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, GArray};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

// FoldKind
const KIND_REGION: c_int = 0;
const KIND_COMMENT: c_int = 1;
const KIND_IMPORTS: c_int = 2;

/// FoldRange
#[repr(C)]
#[derive(Clone, Copy)]
struct FoldRange {
    start: c_int,
    end: c_int,
    kind: c_int,
}

extern "C" {
    fn lsp_params_document(path: *const c_char) -> *mut c_char;
    fn fold_ranges_normalize(ranges: *mut GArray, n_lines: c_int);
}

/// # Safety
/// `path` is a C string.
#[no_mangle]
pub unsafe extern "C" fn lsp_fold_params(path: *const c_char) -> *mut c_char {
    lsp_params_document(path)
}

/// # Safety
/// `result` is NULL or a JsonValue.
#[no_mangle]
pub unsafe extern "C" fn lsp_fold_parse(result: *const JsonValue, n_lines: c_int) -> *mut GArray {
    if result.is_null() || jv::json_value_get_type(result) != jv::ARRAY {
        if !result.is_null() && jv::json_value_get_type(result) == jv::KEYWORD {
            // null: no ranges
            return glib::array_from::<FoldRange>(&[]);
        }
        return null_mut();
    }
    let mut ranges = Vec::new();
    for i in 0..jv::json_value_get_length(result) {
        let item = jv::json_value_get_item(result, i);
        let mut r = FoldRange { start: jv::whole_member(item, c"startLine"), end: jv::whole_member(item, c"endLine"), kind: KIND_REGION };
        if r.start < 0 || r.end < 0 {
            continue;
        }
        let kind = jv::member(item, c"kind");
        let k = if kind.is_null() { None } else { glib::take(jv::json_value_dup_string(kind)) };
        match k.as_deref() {
            Some(b"comment") => r.kind = KIND_COMMENT,
            Some(b"imports") => r.kind = KIND_IMPORTS,
            _ => {}
        }
        ranges.push(r);
    }
    let out = glib::array_from(&ranges);
    fold_ranges_normalize(out, n_lines);
    out
}

