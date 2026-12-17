//! lsp_selection: textDocument/selectionRange, its parameters and the
//! chain of ranges parsed, smallest first.

use crate::support::{owned, Suite};
use lookin::code::lsp_selection::{lsp_selection_params, lsp_selection_parse};
use lookin::formats::json_view::{json_value_free, json_value_parse, JsonValue};
use lookin::glib::{array_items, g_array_unref};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "lsp_selection",
    display: false,
    cases: &[("parse", parse_case), ("empty", empty), ("params", params)],
    ..Suite::BASE
};

/// LspSelection (src/code/lsp_selection.h)
#[repr(C)]
#[derive(Clone, Copy)]
struct LspSelection {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
}

fn parse(json: &str) -> *mut JsonValue {
    // SAFETY: json holds json.len() bytes
    let v = unsafe { json_value_parse(json.as_ptr().cast(), json.len(), std::ptr::null_mut()) };
    assert!(!v.is_null());
    v
}

fn free(v: *mut JsonValue) {
    // SAFETY: a value of parse()
    unsafe { json_value_free(v) };
}

fn parse_case() {
    let v = parse(concat!(
        "[{\"range\":{\"start\":{\"line\":1,\"character\":4},\"end\":{\"line\":1,\"character\":7}},",
        "\"parent\":{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":2,\"character\":1}},",
        "\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}}}]"
    ));
    // SAFETY: a parsed value; the array holds LspSelection
    unsafe {
        let r = lsp_selection_parse(v);
        assert!(!r.is_null());
        let items: &[LspSelection] = array_items(r);
        assert_eq!(items.len(), 3);
        let a = &items[0];
        assert_eq!(a.line, 1);
        assert_eq!(a.column, 4);
        assert_eq!(a.end_column, 7);
        let c = &items[2];
        assert_eq!(c.end_line, 9);
        g_array_unref(r);
    }
    free(v);
}

fn empty() {
    // SAFETY: parsed values or NULL
    unsafe {
        let v = parse("[]");
        assert!(lsp_selection_parse(v).is_null());
        free(v);
        let v = parse("null");
        assert!(lsp_selection_parse(v).is_null());
        free(v);
        assert!(lsp_selection_parse(std::ptr::null()).is_null());
    }
}

fn params() {
    // SAFETY: a C string; the result is handed over
    let p = unsafe { owned(lsp_selection_params(c"/tmp/a.c".as_ptr(), 3, 5)) };
    assert_eq!(
        p.as_deref(),
        Some("{\"textDocument\":{\"uri\":\"file:///tmp/a.c\"},\"positions\":[{\"line\":3,\"character\":5}]}")
    );
}
