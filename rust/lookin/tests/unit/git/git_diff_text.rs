//! git_diff_text: a text cut after its lines with the note of how many are
//! left out (a last line without a line break counted, nothing cut when it
//! fits), and a patch laid out with the tags of its lines (the +/-
//! lines of a commit message plain, the tags made once). Needs a display for
//! the text buffer.

use crate::support::display::no_display;
use crate::support::gui::{buffer_text, tags_at};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use lookin::git::git_diff_text::{git_diff_text_cut, git_diff_text_show};

pub const SUITE: Suite = Suite {
    name: "git_diff_text",
    display: true,
    cases: &[("cut", cut), ("show", show)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn cut_of(text: &str, max: u32) -> Option<String> {
    Some(String::from_utf8(git_diff_text_cut(text.as_bytes(), max)).unwrap())
}

fn cut() {
    assert_eq!(cut_of("a\nb\nc\n", 3).as_deref(), Some("a\nb\nc\n"));
    assert_eq!(cut_of("a\nb", 5).as_deref(), Some("a\nb"));
    assert_eq!(cut_of("a\nb\nc\nd\n", 2).as_deref(), Some("a\nb\n\n… 2 more lines not shown\n"));
    assert_eq!(cut_of("a\nb\nc", 2).as_deref(), Some("a\nb\n\n… 1 more line not shown\n"));
    // the last line without break: not counted
    assert_eq!(cut_of("a\nb\nc\nd", 2).as_deref(), Some("a\nb\n\n… 1 more line not shown\n"));
    assert_eq!(cut_of("x\n", 0).as_deref(), Some("\n… 1 more line not shown\n"));
    assert_eq!(cut_of("", 0).as_deref(), Some(""));
}

/// The name of the tag on line n ("" for none)
fn tag_of_line(buf: &gtk4::TextBuffer, n: i32) -> String {
    let mut tags = tags_at(buf, buf.iter_at_line(n).unwrap().offset());
    assert!(tags.len() <= 1);
    tags.pop().unwrap_or_default()
}

fn show_text(buf: &gtk4::TextBuffer, text: Option<&str>) {
    git_diff_text_show(buf, text.unwrap_or_default().as_bytes());
}

fn show() {
    if no_display() {
        return;
    }
    let buf = &gtk4::TextBuffer::new(None);
    let patch = "commit 123\nAuthor: Ann\nDate:   today\n\n    +not added\n -x\n\
diff --git a/f b/f\nindex 1..2\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n+new\n-old\n same";
    show_text(buf, Some(patch));
    const WANT: [&str; 14] = [
        "diff_header",
        "diff_header",
        "diff_header",
        "",
        "",
        "",
        "diff_dim",
        "diff_dim",
        "diff_dim",
        "diff_dim",
        "diff_hunk",
        "diff_add",
        "diff_del",
        "",
    ];
    for (i, want) in WANT.iter().enumerate() {
        assert_eq!(tag_of_line(buf, i as i32), *want);
    }
    let text = buffer_text(buf, false);
    assert_eq!(text, format!("{patch}\n"));
    let table = buf.tag_table();
    assert_eq!(table.size(), 5);
    assert_eq!(table.lookup("diff_header").unwrap().weight(), gtk4::pango::ffi::PANGO_WEIGHT_BOLD);
    // Again: the same tags, the text replaced
    show_text(buf, Some("+x"));
    assert_eq!(table.size(), 5);
    assert_eq!(buf.char_count(), 3);
    assert_eq!(tag_of_line(buf, 0), ""); // no diff yet: plain
    show_text(buf, None);
    assert_eq!(buf.char_count(), 0);
    show_text(buf, Some("x"));
    show_text(buf, Some(""));
    assert_eq!(buf.char_count(), 0);
}
