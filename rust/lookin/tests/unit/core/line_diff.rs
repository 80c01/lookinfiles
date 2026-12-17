//! line_diff: per-line change marks of a text against its previous version.

use crate::support::Suite;
use lookin::core::line_diff::{line_diff_count_lines, line_diff_marks};

pub const SUITE: Suite = Suite {
    name: "line_diff",
    display: false,
    cases: &[
        ("count_lines", count_lines),
        ("unchanged", unchanged),
        ("added", added),
        ("modified", modified),
        ("deleted", deleted),
        ("several_hunks", several_hunks),
        ("large_change_budget", large_change_budget),
    ],
    ..Suite::BASE
};

// LineDiffMark (src/core/line_diff.h)
const LINE_DIFF_ADDED: u8 = 1 << 0;
const LINE_DIFF_MODIFIED: u8 = 1 << 1;
const LINE_DIFF_DELETED_ABOVE: u8 = 1 << 2;
const LINE_DIFF_DELETED_BELOW: u8 = 1 << 3;

/// The marks of new_text against old_text
fn marks(old_text: &str, new_text: &str) -> Vec<u8> {
    let mut n = 0u32;
    // SAFETY: two texts of len bytes; the marks handed over (NULL when none)
    unsafe {
        let m = line_diff_marks(old_text.as_ptr().cast(), old_text.len(), new_text.as_ptr().cast(), new_text.len(), &mut n);
        let v = if n == 0 { Vec::new() } else { std::slice::from_raw_parts(m, n as usize).to_vec() };
        glib::ffi::g_free(m.cast());
        v
    }
}

/// Marks of new_text against old_text as a string, one character per line:
/// '.' unchanged, 'A' added, 'M' modified, then '^' / 'v' for a deletion
/// above / below the line.
fn marks_of(old_text: &str, new_text: &str) -> String {
    let mut s = String::new();
    for m in marks(old_text, new_text) {
        s.push(if m & LINE_DIFF_ADDED != 0 {
            'A'
        } else if m & LINE_DIFF_MODIFIED != 0 {
            'M'
        } else {
            '.'
        });
        if m & LINE_DIFF_DELETED_ABOVE != 0 {
            s.push('^');
        }
        if m & LINE_DIFF_DELETED_BELOW != 0 {
            s.push('v');
        }
    }
    s
}

#[allow(non_snake_case)]
fn ASSERT_MARKS(old_text: &str, new_text: &str, expected: &str) {
    assert_eq!(marks_of(old_text, new_text), expected);
}

fn count(text: &str) -> u32 {
    // SAFETY: text holds len bytes
    unsafe { line_diff_count_lines(text.as_ptr().cast(), text.len()) }
}

fn count_lines() {
    assert_eq!(count(""), 0);
    assert_eq!(count("a"), 1);
    assert_eq!(count("a\n"), 1);
    assert_eq!(count("a\nb"), 2);
    assert_eq!(count("\n\n"), 2);
}

fn unchanged() {
    ASSERT_MARKS("a\nb\nc\n", "a\nb\nc\n", "...");
    ASSERT_MARKS("a\nb\nc\n", "a\nb\nc", "..."); // end of line not compared
}

fn added() {
    ASSERT_MARKS("a\nc\n", "a\nb\nc\n", ".A.");
    ASSERT_MARKS("a\n", "x\ny\na\n", "AA.");
    ASSERT_MARKS("a\n", "a\nx\n", ".A");
    ASSERT_MARKS("", "x\ny\n", "AA");
}

fn modified() {
    ASSERT_MARKS("a\nb\nc\n", "a\nB\nc\n", ".M.");
    ASSERT_MARKS("a\nb\nc\n", "a\nB\nB2\nc\n", ".MM.");
}

fn deleted() {
    ASSERT_MARKS("a\nb\nc\n", "a\nc\n", "..^");
    ASSERT_MARKS("a\nb\nc\n", "b\nc\n", ".^.");
    ASSERT_MARKS("a\nb\nc\n", "a\nb\n", "..v");
    ASSERT_MARKS("a\nb\n", "", "");
}

fn several_hunks() {
    ASSERT_MARKS("1\n2\n3\n4\n5\n6\n7\n", "1\nX\n3\n4\n6\n7\nY\n", ".M...^.A");
}

fn large_change_budget() {
    // Far beyond the edit budget: the changed region is one modified block
    let mut old_text = String::from("head\n");
    let mut new_text = String::from("head\n");
    for i in 0..3000 {
        old_text.push_str(&format!("old {i}\n"));
        new_text.push_str(&format!("new {i}\n"));
    }
    old_text.push_str("tail\n");
    new_text.push_str("tail\n");
    let m = marks(&old_text, &new_text);
    assert_eq!(m.len(), 3002);
    assert_eq!(m[0], 0);
    assert_eq!(m[1], LINE_DIFF_MODIFIED);
    assert_eq!(m[3000], LINE_DIFF_MODIFIED);
    assert_eq!(m[3001], 0);
}
