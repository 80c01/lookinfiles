//! lsp_highlight: textDocument/documentHighlight parsed (the kinds, the
//! default kind, ranges without an end left out).

use crate::support::Suite;
use lookin::code::lsp_highlight::{lsp_highlight_parse, LSP_HIGHLIGHT_READ, LSP_HIGHLIGHT_TEXT, LSP_HIGHLIGHT_WRITE};
use lookin::formats::json_view::JsonValue;

pub const SUITE: Suite = Suite {
    name: "lsp_highlight",
    display: false,
    cases: &[("parse", parse_case), ("null", null)],
    ..Suite::BASE
};

fn parse(json: &str) -> Box<JsonValue> {
    JsonValue::parse(json.as_bytes()).expect("JSON")
}

fn parse_case() {
    let v = parse(concat!(
        "[{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":7}},\"kind\":3},",
        "{\"range\":{\"start\":{\"line\":5,\"character\":1},\"end\":{\"line\":5,\"character\":4}}},",
        "{\"range\":{\"start\":{\"line\":6,\"character\":4},\"end\":{\"line\":6,\"character\":4}}},",
        "{\"range\":{\"start\":{\"line\":7}}},",
        "{\"range\":{\"start\":{\"line\":8,\"character\":0},\"end\":{\"line\":9,\"character\":2}},\"kind\":2}]"
    ));
    let items = lsp_highlight_parse(Some(&v)).expect("places");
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
}

fn null() {
    let v = parse("null");
    assert_eq!(lsp_highlight_parse(Some(&v)).expect("empty").len(), 0);
    let v = parse("{\"a\":1}");
    assert!(lsp_highlight_parse(Some(&v)).is_none());
    assert!(lsp_highlight_parse(None).is_none());
}
