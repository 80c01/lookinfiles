//! textDocument/foldingRange: whole-line ranges (code/lsp_fold.rs)
#![forbid(unsafe_code)]

use crate::code::fold_ranges::{fold_ranges_normalize, FoldRange};
use crate::code::lsp_protocol::lsp_params_document;
use crate::formats::json_view::{self as jv, JsonValue};
use std::ffi::c_int;

// FoldKind
const KIND_REGION: c_int = 0;
const KIND_COMMENT: c_int = 1;
const KIND_IMPORTS: c_int = 2;

/// The parameters of a request for a file
pub fn lsp_fold_params(path: &[u8]) -> Vec<u8> {
    lsp_params_document(path)
}

/// The ranges of an answer, normalized; None for a bad answer
pub fn lsp_fold_parse(result: Option<&JsonValue>, n_lines: c_int) -> Option<Vec<FoldRange>> {
    let Some(result) = result.filter(|r| r.kind() == jv::ARRAY) else {
        if result.is_some_and(|r| r.kind() == jv::KEYWORD) {
            // null: no ranges
            return Some(Vec::new());
        }
        return None;
    };
    let mut ranges = Vec::new();
    for item in (0..result.len()).filter_map(|i| result.item(i)) {
        let mut r =
            FoldRange { start: item.whole_member(b"startLine"), end: item.whole_member(b"endLine"), kind: KIND_REGION };
        if r.start < 0 || r.end < 0 {
            continue;
        }
        let k = item.get(b"kind").and_then(JsonValue::string);
        match k.as_deref() {
            Some(b"comment") => r.kind = KIND_COMMENT,
            Some(b"imports") => r.kind = KIND_IMPORTS,
            _ => {}
        }
        ranges.push(r);
    }
    fold_ranges_normalize(&mut ranges, n_lines);
    Some(ranges)
}
