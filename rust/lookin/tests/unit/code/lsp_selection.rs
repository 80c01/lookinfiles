//! lsp_selection: textDocument/selectionRange, its parameters and the
//! chain of ranges parsed, smallest first.

use crate::support::Suite;
use lookin::code::lsp_selection::{lsp_selection_params, lsp_selection_parse};
use lookin::formats::json_view::JsonValue;

pub const SUITE: Suite = Suite {
    name: "lsp_selection",
    display: false,
    cases: &[("parse", parse_case), ("empty", empty), ("params", params)],
    ..Suite::BASE
};

fn parse(json: &str) -> Box<JsonValue> {
    JsonValue::parse(json.as_bytes()).expect("JSON")
}

fn parse_case() {
    let v = parse(concat!(
        "[{\"range\":{\"start\":{\"line\":1,\"character\":4},\"end\":{\"line\":1,\"character\":7}},",
        "\"parent\":{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":2,\"character\":1}},",
        "\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}}}]"
    ));
    let items = lsp_selection_parse(Some(&v)).unwrap();
    assert_eq!(items.len(), 3);
    let a = &items[0];
    assert_eq!(a.line, 1);
    assert_eq!(a.column, 4);
    assert_eq!(a.end_column, 7);
    let c = &items[2];
    assert_eq!(c.end_line, 9);
}

fn empty() {
    let v = parse("[]");
    assert!(lsp_selection_parse(Some(&v)).is_none());
    let v = parse("null");
    assert!(lsp_selection_parse(Some(&v)).is_none());
    assert!(lsp_selection_parse(None).is_none());
}

fn params() {
    let p = String::from_utf8(lsp_selection_params(b"/tmp/a.c", 3, 5)).ok();
    assert_eq!(
        p.as_deref(),
        Some("{\"textDocument\":{\"uri\":\"file:///tmp/a.c\"},\"positions\":[{\"line\":3,\"character\":5}]}")
    );
}
