//! textDocument/documentHighlight: the places of the symbol at the cursor
//! in its file (code/lsp_highlight.rs)
#![forbid(unsafe_code)]

use crate::formats::json_view::{self as jv, JsonValue};

/// How a symbol is used where it is highlighted
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HighlightKind {
    Text = 1,
    Read,
    Write,
}

/// One place of the symbol (server columns)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LspHighlight {
    pub line: i32,
    pub column: i32,
    pub end_line: i32,
    pub end_column: i32,
    pub kind: HighlightKind,
}

/// A whole number >= 0 member of v, or -1
fn whole(v: Option<&JsonValue>, key: &[u8]) -> i32 {
    v.map_or(-1, |v| v.whole_member(key))
}

/// The places of a documentHighlight result (null: none); None when the
/// result is neither null nor an array
pub fn lsp_highlight_parse(result: Option<&JsonValue>) -> Option<Vec<LspHighlight>> {
    let result = result?;
    match result.kind() {
        // null: none
        jv::KEYWORD => return Some(Vec::new()),
        jv::ARRAY => {}
        _ => return None,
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
            kind: HighlightKind::Text,
        };
        if h.line < 0 || h.column < 0 || h.end_line < 0 || h.end_column < 0 {
            continue;
        }
        if h.end_line < h.line || (h.end_line == h.line && h.end_column <= h.column) {
            continue;
        }
        match whole(item, b"kind") {
            2 => h.kind = HighlightKind::Read,
            3 => h.kind = HighlightKind::Write,
            _ => {}
        }
        out.push(h);
    }
    Some(out)
}
