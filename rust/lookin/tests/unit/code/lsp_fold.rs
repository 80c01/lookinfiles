//! lsp_fold: textDocument/foldingRange, its parameters and the ranges
//! parsed (sorted, one per line, clamped, the kinds).

use crate::support::{owned, Suite};
use lookin::code::fold_ranges::FoldRange;
use lookin::code::lsp_fold::{lsp_fold_params, lsp_fold_parse};
use lookin::formats::json_view::{json_value_free, json_value_parse, JsonValue};
use lookin::glib::{array_items, g_array_unref};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "lsp_fold",
    display: false,
    cases: &[("parse", parse_case), ("null", null), ("params", params)],
    ..Suite::BASE
};

// FoldKind (src/code/fold_ranges.h)
const FOLD_KIND_COMMENT: c_int = 1;
const FOLD_KIND_IMPORTS: c_int = 2;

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
        "[{\"startLine\":4,\"endLine\":9},",
        "{\"startLine\":0,\"startCharacter\":2,\"endLine\":2,\"kind\":\"comment\"},",
        "{\"startLine\":4,\"endLine\":6},",
        "{\"startLine\":11,\"endLine\":11},",
        "{\"startLine\":12,\"endLine\":40,\"kind\":\"imports\"},",
        "{\"endLine\":3}]"
    ));
    // SAFETY: a parsed value; the array holds FoldRange
    unsafe {
        let r = lsp_fold_parse(v, 20);
        assert!(!r.is_null());
        let items: &[FoldRange] = array_items(r);
        assert_eq!(items.len(), 3);
        let a = &items[0];
        assert_eq!(a.start, 0);
        assert_eq!(a.end, 2);
        assert_eq!(a.kind, FOLD_KIND_COMMENT);
        let b = &items[1];
        assert_eq!(b.start, 4);
        assert_eq!(b.end, 9); // the longest of the same line
        let c = &items[2];
        assert_eq!(c.end, 19); // clamped
        assert_eq!(c.kind, FOLD_KIND_IMPORTS);
        g_array_unref(r);
    }
    free(v);
}

fn null() {
    // SAFETY: parsed values or NULL
    unsafe {
        let v = parse("null");
        let r = lsp_fold_parse(v, -1);
        assert!(!r.is_null());
        assert_eq!((*r).len, 0);
        g_array_unref(r);
        free(v);
        let v = parse("{\"a\":1}");
        assert!(lsp_fold_parse(v, -1).is_null());
        free(v);
        assert!(lsp_fold_parse(std::ptr::null(), -1).is_null());
    }
}

fn params() {
    // SAFETY: a C string; the result is handed over
    let p = unsafe { owned(lsp_fold_params(c"/tmp/a b.c".as_ptr())) };
    assert_eq!(p.as_deref(), Some("{\"textDocument\":{\"uri\":\"file:///tmp/a%20b.c\"}}"));
}
