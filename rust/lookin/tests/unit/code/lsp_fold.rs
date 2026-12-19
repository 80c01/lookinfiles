//! lsp_fold: textDocument/foldingRange, its parameters and the ranges
//! parsed (sorted, one per line, clamped, the kinds).

use crate::support::Suite;
use lookin::code::lsp_fold::{lsp_fold_params, lsp_fold_parse};
use lookin::formats::json_view::JsonValue;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "lsp_fold",
    display: false,
    cases: &[("parse", parse_case), ("null", null), ("params", params)],
    ..Suite::BASE
};

// FoldKind (code/fold_ranges.rs)
const FOLD_KIND_COMMENT: c_int = 1;
const FOLD_KIND_IMPORTS: c_int = 2;

fn parse(json: &str) -> Box<JsonValue> {
    JsonValue::parse(json.as_bytes()).expect("JSON")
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
    let items = lsp_fold_parse(Some(&v), 20).unwrap();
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
}

fn null() {
    let v = parse("null");
    assert_eq!(lsp_fold_parse(Some(&v), -1).map(|r| r.len()), Some(0));
    let v = parse("{\"a\":1}");
    assert!(lsp_fold_parse(Some(&v), -1).is_none());
    assert!(lsp_fold_parse(None, -1).is_none());
}

fn params() {
    let p = String::from_utf8(lsp_fold_params(b"/tmp/a b.c")).ok();
    assert_eq!(p.as_deref(), Some("{\"textDocument\":{\"uri\":\"file:///tmp/a%20b.c\"}}"));
}
