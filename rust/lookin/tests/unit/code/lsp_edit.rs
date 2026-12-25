//! lsp_edit: text edits applied (unsorted, UTF-16 positions, overlaps
//! rejected) and the identifiers of a buffer for completion.

use crate::support::{cstr, Suite};
use lookin::code::code_symbol::CodeLang;
use lookin::code::lsp_edit::{lsp_edit_apply, lsp_edit_buffer_identifiers};
use lookin::code::lsp_protocol::LspTextEdit;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "lsp_edit",
    display: false,
    cases: &[
        ("apply_multiple", apply_multiple),
        ("apply_utf16_emoji", apply_utf16_emoji),
        ("apply_overlap_rejected", apply_overlap_rejected),
        ("buffer_identifiers", buffer_identifiers),
    ],
    ..Suite::BASE
};

fn make_edit(sl: c_int, sc: c_int, el: c_int, ec: c_int, text: &str) -> LspTextEdit {
    LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text: cstr(text) }
}

/// lsp_edit_apply(): the text, or the error's message
fn apply(src: &str, edits: &[LspTextEdit], utf8: bool) -> Result<String, String> {
    lsp_edit_apply(src.as_bytes(), edits, utf8).map(|t| String::from_utf8(t).unwrap()).map_err(str::to_string)
}

fn apply_multiple() {
    let src = "int foo(int x) {\n    return foo(x) + foo(1);\n}\n";
    // Deliberately unsorted order
    let e = [make_edit(1, 20, 1, 23, "bar_fn"), make_edit(0, 4, 0, 7, "bar_fn"), make_edit(1, 11, 1, 14, "bar_fn")];
    assert_eq!(apply(src, &e, true).as_deref(), Ok("int bar_fn(int x) {\n    return bar_fn(x) + bar_fn(1);\n}\n"));
}

fn apply_utf16_emoji() {
    // "a😀b" => 'a'(1) + '😀'(2 UTF-16 units, 4 UTF-8 bytes) + 'b'(1)
    let src = "a\u{1F600}b\n";
    let e = [make_edit(0, 3, 0, 4, "Z")];
    assert_eq!(apply(src, &e, false).as_deref(), Ok("a\u{1F600}Z\n"));
}

fn apply_overlap_rejected() {
    let src = "abcdef\n";
    let e = [make_edit(0, 1, 0, 4, "X"), make_edit(0, 3, 0, 5, "Y")];
    assert!(apply(src, &e, true).is_err());
}

fn buffer_identifiers() {
    let src = concat!(
        "static int calc_total(int Calc_Sum, int my_calc_val, int calc) {\n",
        "    int calc_total = Calc_Sum + my_calc_val;\n",
        "    return calc_total + 42;\n",
        "}\n"
    );
    let hits = lsp_edit_buffer_identifiers(src.as_bytes(), CodeLang::C, b"calc", 10);
    let words: Vec<&str> = hits.iter().map(|w| std::str::from_utf8(w).unwrap()).collect();
    // Exact match "calc" excluded; exact-case prefix first, then ci-prefix, then substring
    assert_eq!(words.len(), 3);
    assert_eq!(words[0], "calc_total");
    assert_eq!(words[1], "Calc_Sum");
    assert_eq!(words[2], "my_calc_val");
}
