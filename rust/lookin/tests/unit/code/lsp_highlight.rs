//! lsp_highlight: textDocument/documentHighlight parsed (the kinds, the
//! default kind, ranges without an end left out).

use crate::support::Suite;
use lookin::code::lsp_highlight::lsp_highlight_parse;
use lookin::formats::json_view::{json_value_free, json_value_parse, JsonValue};
use lookin::glib::{array_items, g_array_unref};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "lsp_highlight",
    display: false,
    cases: &[("parse", parse_case), ("null", null)],
    ..Suite::BASE
};

// LspHighlightKind (src/code/lsp_highlight.h)
const LSP_HIGHLIGHT_TEXT: c_int = 1;
const LSP_HIGHLIGHT_READ: c_int = 2;
const LSP_HIGHLIGHT_WRITE: c_int = 3;

/// LspHighlight (src/code/lsp_highlight.h)
#[repr(C)]
#[derive(Clone, Copy)]
struct LspHighlight {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
    kind: c_int,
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
        "[{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":7}},\"kind\":3},",
        "{\"range\":{\"start\":{\"line\":5,\"character\":1},\"end\":{\"line\":5,\"character\":4}}},",
        "{\"range\":{\"start\":{\"line\":6,\"character\":4},\"end\":{\"line\":6,\"character\":4}}},",
        "{\"range\":{\"start\":{\"line\":7}}},",
        "{\"range\":{\"start\":{\"line\":8,\"character\":0},\"end\":{\"line\":9,\"character\":2}},\"kind\":2}]"
    ));
    // SAFETY: a parsed value; the array holds LspHighlight
    unsafe {
        let r = lsp_highlight_parse(v);
        assert!(!r.is_null());
        let items: &[LspHighlight] = array_items(r);
        assert_eq!(items.len(), 3);
        let a = &items[0];
        assert_eq!(a.line, 2);
        assert_eq!(a.column, 4);
        assert_eq!(a.end_line, 2);
        assert_eq!(a.end_column, 7);
        assert_eq!(a.kind, LSP_HIGHLIGHT_WRITE);
        let b = &items[1];
        assert_eq!(b.kind, LSP_HIGHLIGHT_TEXT); // the default
        let c = &items[2];
        assert_eq!(c.end_line, 9);
        assert_eq!(c.kind, LSP_HIGHLIGHT_READ);
        g_array_unref(r);
    }
    free(v);
}

fn null() {
    // SAFETY: parsed values or NULL
    unsafe {
        let v = parse("null");
        let r = lsp_highlight_parse(v);
        assert!(!r.is_null());
        assert_eq!((*r).len, 0);
        g_array_unref(r);
        free(v);
        let v = parse("{\"a\":1}");
        assert!(lsp_highlight_parse(v).is_null());
        free(v);
        assert!(lsp_highlight_parse(std::ptr::null()).is_null());
    }
}
