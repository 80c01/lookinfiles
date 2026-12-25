//! textDocument/selectionRange: the ranges around one position, smallest
//! first (code/lsp_selection.rs)
#![forbid(unsafe_code)]

use crate::code::lsp_protocol::lsp_params_document;
use crate::formats::json_view::{self as jv, JsonValue};
use std::ffi::c_int;

const SELECTION_DEPTH_MAX: usize = 200;

/// A range of the server (its positions)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LspSelection {
    pub line: c_int,
    pub column: c_int,
    pub end_line: c_int,
    pub end_column: c_int,
}

/// The parameters of a request at line, column of a file
pub fn lsp_selection_params(path: &[u8], line: c_int, column: c_int) -> Vec<u8> {
    // {"textDocument":{...}}
    let text = lsp_params_document(path);
    if text.last() != Some(&b'}') {
        return text;
    }
    [
        &text[..text.len() - 1],
        format!(",\"positions\":[{{\"line\":{},\"character\":{}}}]}}", line.max(0), column.max(0)).as_bytes(),
    ]
    .concat()
}

/// A whole number >= 0 member of v, or -1
fn whole(v: Option<&JsonValue>, key: &[u8]) -> c_int {
    v.map_or(-1, |v| v.whole_member(key))
}

/// The chain of ranges of an answer, smallest first; None when there is none
pub fn lsp_selection_parse(result: Option<&JsonValue>) -> Option<Vec<LspSelection>> {
    let result = result.filter(|r| r.kind() == jv::ARRAY && !r.is_empty())?;
    let mut out = Vec::new();
    let mut sel = result.item(0);
    let mut depth = 0;
    while let Some(cur) = sel.filter(|s| s.kind() == jv::OBJECT && depth < SELECTION_DEPTH_MAX) {
        let range = cur.get(b"range");
        let (start, end) = (range.and_then(|r| r.get(b"start")), range.and_then(|r| r.get(b"end")));
        let s = LspSelection {
            line: whole(start, b"line"),
            column: whole(start, b"character"),
            end_line: whole(end, b"line"),
            end_column: whole(end, b"character"),
        };
        if s.line >= 0 && s.column >= 0 && s.end_line >= 0 && s.end_column >= 0 {
            out.push(s);
        }
        sel = cur.get(b"parent");
        depth += 1;
    }
    if out.is_empty() {
        return None;
    }
    Some(out)
}
