//! side_diff: side-by-side alignment, fillers, UTF-8 intra-line spans,
//! hunks and budget fallback.

use crate::support::garray::{items, ptr_item, ptr_len};
use crate::support::{borrowed, Suite};
use lookin::formats::side_diff::{side_diff_compute, side_diff_free, SideDiffDoc, SideDiffRow, SideDiffSpan};

pub const SUITE: Suite = Suite {
    name: "side_diff",
    display: false,
    cases: &[
        ("identical_and_empty", identical_and_empty),
        ("add_remove_and_fillers", add_remove_and_fillers),
        ("modified_inline_utf8", modified_inline_utf8),
        ("crlf_equivalence", crlf_equivalence),
        ("large_edit_fallback", large_edit_fallback),
    ],
    ..Suite::BASE
};

// SideDiffKind (src/formats/side_diff.h)
const SIDE_DIFF_EQUAL: i32 = 0;
const SIDE_DIFF_ADDED: i32 = 1;
const SIDE_DIFF_REMOVED: i32 = 2;
const SIDE_DIFF_MODIFIED: i32 = 3;

/// A diff, freed with it
struct Diff(*mut SideDiffDoc);

impl Drop for Diff {
    fn drop(&mut self) {
        // SAFETY: a doc of side_diff_compute(), freed once
        unsafe { side_diff_free(self.0) };
    }
}

impl Diff {
    fn compute(a: &str, b: &str) -> Diff {
        // SAFETY: two texts of len bytes
        Diff(unsafe { side_diff_compute(a.as_ptr().cast(), a.len(), b.as_ptr().cast(), b.len()) })
    }
    fn get(&self) -> &SideDiffDoc {
        // SAFETY: a live doc
        unsafe { &*self.0 }
    }
    fn rows(&self) -> usize {
        // SAFETY: a live GPtrArray
        unsafe { ptr_len(self.get().rows.cast()) }
    }
    fn hunks(&self) -> u32 {
        // SAFETY: a live GArray
        unsafe { (*self.get().hunks.cast::<glib::ffi::GArray>()).len }
    }
    fn row(&self, i: usize) -> &SideDiffRow {
        // SAFETY: a live GPtrArray of SideDiffRow
        unsafe { ptr_item(self.get().rows.cast(), i) }
    }
}

fn s(p: *mut std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: a string of a live row (the case keeps its diff)
    unsafe { borrowed(p) }
}

fn identical_and_empty() {
    let d = Diff::compute("", "");
    assert_eq!(d.rows(), 0);
    assert_eq!(d.hunks(), 0);
    assert_eq!(d.get().added, 0);
    assert_eq!(d.get().removed, 0);

    let text = "alpha\nbeta\ngamma\n";
    let d = Diff::compute(text, text);
    assert_eq!(d.rows(), 3);
    assert_eq!(d.hunks(), 0);
    for i in 0..3 {
        let r = d.row(i);
        assert_eq!(r.kind, SIDE_DIFF_EQUAL);
        assert_eq!(r.left_line, i as i32 + 1);
        assert_eq!(r.right_line, i as i32 + 1);
    }
}

fn add_remove_and_fillers() {
    let d = Diff::compute("one\ntwo\nthree\n", "zero\none\nthree\nfour\n");
    assert_eq!(d.hunks(), 3);
    assert_eq!(d.get().added, 2);
    assert_eq!(d.get().removed, 1);
    assert_eq!(d.rows(), 5);

    let r0 = d.row(0);
    assert_eq!(r0.kind, SIDE_DIFF_ADDED);
    assert_eq!(r0.left_line, 0);
    assert_eq!(r0.right_line, 1);
    assert_eq!(s(r0.right_text), Some("zero"));

    let r2 = d.row(2);
    assert_eq!(r2.kind, SIDE_DIFF_REMOVED);
    assert_eq!(r2.left_line, 2);
    assert_eq!(r2.right_line, 0);
    assert_eq!(s(r2.left_text), Some("two"));

    let r4 = d.row(4);
    assert_eq!(r4.kind, SIDE_DIFF_ADDED);
    assert_eq!(r4.left_line, 0);
    assert_eq!(r4.right_line, 4);
    assert_eq!(s(r4.right_text), Some("four"));
}

fn modified_inline_utf8() {
    let d = Diff::compute("prefix café old suffix\n", "prefix café nouveau suffix\n");
    assert_eq!(d.rows(), 1);
    assert_eq!(d.hunks(), 1);
    assert_eq!(d.get().modified, 1);

    let r = d.row(0);
    assert_eq!(r.kind, SIDE_DIFF_MODIFIED);
    assert!(!r.left_spans.is_null());
    assert!(!r.right_spans.is_null());
    // SAFETY: GArrays of SideDiffSpan the row keeps
    let (ls, rs): (&[SideDiffSpan], &[SideDiffSpan]) = unsafe { (items(r.left_spans.cast()), items(r.right_spans.cast())) };
    let (left, right) = (s(r.left_text).unwrap(), s(r.right_text).unwrap());
    assert_eq!(&left.as_bytes()[ls[0].start as usize..ls[0].end as usize], b"old");
    assert_eq!(&right.as_bytes()[rs[0].start as usize..rs[0].end as usize], b"nouveau");
}

fn crlf_equivalence() {
    let d = Diff::compute("line1\r\nline2\r\n", "line1\nline2\n");
    assert_eq!(d.hunks(), 0);
    assert_eq!(d.rows(), 2);
}

fn large_edit_fallback() {
    let (mut a, mut b) = (String::new(), String::new());
    for i in 0..2500 {
        a.push_str(&format!("old-{i}\n"));
        b.push_str(&format!("new-{i}\n"));
    }
    let d = Diff::compute(&a, &b);
    assert_eq!(d.hunks(), 1);
    assert_eq!(d.rows(), 2500);
    assert_eq!(d.get().modified, 2500);
}
