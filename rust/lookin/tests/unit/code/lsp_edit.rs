//! lsp_edit: text edits applied (unsorted, UTF-16 positions, overlaps
//! rejected) and the identifiers of a buffer for completion.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::code::code_symbol::LANG_C;
use lookin::code::lsp_edit::{lsp_edit_apply, lsp_edit_buffer_identifiers};
use lookin::code::lsp_protocol::{lsp_text_edit_free, LspTextEdit};
use lookin::glib::{ptr_array_from, ptr_array_items, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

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

fn make_edit(sl: c_int, sc: c_int, el: c_int, ec: c_int, text: &str) -> *mut LspTextEdit {
    let t = cstr(text);
    // SAFETY: a zeroed LspTextEdit from g_malloc0, freed by lsp_text_edit_free
    unsafe {
        let e = glib::ffi::g_malloc0(std::mem::size_of::<LspTextEdit>()) as *mut LspTextEdit;
        (*e).start_line = sl;
        (*e).start_col = sc;
        (*e).end_line = el;
        (*e).end_col = ec;
        (*e).new_text = glib::ffi::g_strdup(t.as_ptr());
        e
    }
}

unsafe extern "C" fn free_edit(p: *mut c_void) {
    // SAFETY: an edit of make_edit()
    unsafe { lsp_text_edit_free(p.cast()) };
}

fn edits(items: &[*mut LspTextEdit]) -> *mut GPtrArray {
    ptr_array_from(items, free_edit)
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array the case owns
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

/// lsp_edit_apply(): the text, or the error's message
fn apply(src: &str, edits: *mut GPtrArray, utf8: bool) -> Result<String, String> {
    let s = cstr(src);
    let mut err: *mut glib::ffi::GError = null_mut();
    // SAFETY: a C string, an array of edits, an error location
    unsafe {
        let out = owned(lsp_edit_apply(s.as_ptr(), edits, utf8.into(), (&mut err as *mut *mut glib::ffi::GError).cast()));
        if !err.is_null() {
            assert!(out.is_none());
            let msg = borrowed((*err).message).unwrap_or("").to_string();
            glib::ffi::g_error_free(err);
            return Err(msg);
        }
        Ok(out.expect("a text when no error"))
    }
}

fn apply_multiple() {
    let src = "int foo(int x) {\n    return foo(x) + foo(1);\n}\n";
    // Deliberately unsorted order
    let e = edits(&[make_edit(1, 20, 1, 23, "bar_fn"), make_edit(0, 4, 0, 7, "bar_fn"), make_edit(1, 11, 1, 14, "bar_fn")]);
    assert_eq!(apply(src, e, true).as_deref(), Ok("int bar_fn(int x) {\n    return bar_fn(x) + bar_fn(1);\n}\n"));
    unref(e);
}

fn apply_utf16_emoji() {
    // "a😀b" => 'a'(1) + '😀'(2 UTF-16 units, 4 UTF-8 bytes) + 'b'(1)
    let src = "a\u{1F600}b\n";
    let e = edits(&[make_edit(0, 3, 0, 4, "Z")]);
    assert_eq!(apply(src, e, false).as_deref(), Ok("a\u{1F600}Z\n"));
    unref(e);
}

fn apply_overlap_rejected() {
    let src = "abcdef\n";
    let e = edits(&[make_edit(0, 1, 0, 4, "X"), make_edit(0, 3, 0, 5, "Y")]);
    assert!(apply(src, e, true).is_err());
    unref(e);
}

fn buffer_identifiers() {
    let src = concat!(
        "static int calc_total(int Calc_Sum, int my_calc_val, int calc) {\n",
        "    int calc_total = Calc_Sum + my_calc_val;\n",
        "    return calc_total + 42;\n",
        "}\n"
    );
    // SAFETY: src holds src.len() bytes; the array of strings handed over
    unsafe {
        let hits = lsp_edit_buffer_identifiers(src.as_ptr().cast(), src.len(), LANG_C, c"calc".as_ptr(), 10);
        let words: Vec<&str> = ptr_array_items::<c_char>(hits).iter().map(|&p| borrowed(p).unwrap()).collect();
        // Exact match "calc" excluded; exact-case prefix first, then ci-prefix, then substring
        assert_eq!(words.len(), 3);
        assert_eq!(words[0], "calc_total");
        assert_eq!(words[1], "Calc_Sum");
        assert_eq!(words[2], "my_calc_val");
        unref(hits);
    }
}
