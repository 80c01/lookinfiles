//! editor_lines: comment toggling (by path or name, unknown comments, the
//! cursor following the text), moving lines up and down (stops at the
//! ends, the selection following), duplicating up and down, deleting
//! (middle, last lines, the whole text), each one undo step.

use crate::support::display::no_display;
use crate::support::editor::{buffer as buf, buffer_tab};
use crate::support::gui::buffer_text;
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::TextBuffer;
use lookin::core::app_types::Tab;
use lookin::editor::editor_lines::*;

pub const SUITE: Suite = Suite {
    name: "editor_lines",
    display: true,
    cases: &[("comment", comment), ("move", move_), ("duplicate", duplicate), ("delete", delete)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn check_text(b: &TextBuffer, want: &str) {
    assert_eq!(buffer_text(b, true), want);
}

fn cursor(b: &TextBuffer) -> i32 {
    b.iter_at_mark(&b.get_insert()).offset()
}

fn bound(b: &TextBuffer) -> i32 {
    b.iter_at_mark(&b.selection_bound()).offset()
}

fn place(b: &TextBuffer, ins: i32, sel: i32) {
    b.select_range(&b.iter_at_offset(ins), &b.iter_at_offset(sel));
}

fn tab_new(path: Option<&str>, name: &str, t: &str) -> Tab {
    let tab = buffer_tab(None, path.unwrap_or_default(), t);
    tab.path.set(path.map(str::as_bytes));
    tab.name.set(Some(name.as_bytes()));
    tab
}

fn toggle(tab: &Tab) -> bool {
    editor_lines_toggle_comment(tab) != 0
}

fn mv(tab: &Tab, dir: i32) -> bool {
    editor_lines_move(tab, dir) != 0
}

fn dup(tab: &Tab, dir: i32) {
    editor_lines_duplicate(tab, dir);
}

fn del(tab: &Tab) {
    editor_lines_delete(tab);
}

fn comment() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/main.c"), "main.c", "int a;\n  int b;\nint c;\n");
    let b = &buf(&tab);
    place(b, 3, 3); // in "int a;"
    assert!(toggle(&tab));
    check_text(b, "// int a;\n  int b;\nint c;\n");
    assert_eq!(cursor(b), 6); // follows the text
    assert!(b.can_undo());
    b.undo();
    check_text(b, "int a;\n  int b;\nint c;\n");
    // Two lines, the selection ending at a line start leaves that line out
    place(b, 0, 16);
    assert!(toggle(&tab));
    check_text(b, "// int a;\n//   int b;\nint c;\n");
    assert_eq!(cursor(b), 0); // at a line start: stays
                              // All commented: uncommented
    place(b, 0, 22);
    assert!(toggle(&tab));
    check_text(b, "int a;\n  int b;\nint c;\n");
    // By name when there is no path; unknown comments: FALSE
    let tab = tab_new(None, "x.py", "a = 1\n");
    place(&buf(&tab), 0, 0);
    assert!(toggle(&tab));
    check_text(&buf(&tab), "# a = 1\n");
    let tab = tab_new(Some("/p/notes.txt"), "notes.txt", "words\n");
    assert!(!toggle(&tab));
    check_text(&buf(&tab), "words\n");
    assert!(!buf(&tab).can_undo());
    // The path decides over the name
    let tab = tab_new(Some("/p/tool.py"), "main.c", "a = 1\n");
    place(&buf(&tab), 0, 0);
    assert!(toggle(&tab));
    check_text(&buf(&tab), "# a = 1\n");
    // Nothing to change (blank lines): no edit, no undo step
    let tab = tab_new(Some("/p/main.c"), "main.c", "  \n\t\nx;\n");
    place(&buf(&tab), 1, 4);
    assert!(toggle(&tab));
    check_text(&buf(&tab), "  \n\t\nx;\n");
    assert!(!buf(&tab).can_undo());
    // Both ends inside their lines: both follow the text
    let tab = tab_new(Some("/p/main.c"), "main.c", "int a;\nint b;\n");
    place(&buf(&tab), 2, 9); // "in|t a;" to "in|t b;"
    assert!(toggle(&tab));
    check_text(&buf(&tab), "// int a;\n// int b;\n");
    assert_eq!(cursor(&buf(&tab)), 5);
    assert_eq!(bound(&buf(&tab)), 15);
}

fn move_() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/a.txt"), "a.txt", "one\ntwo\nthree");
    let b = &buf(&tab);
    place(b, 5, 5); // "t|wo"
    assert!(!mv(&tab, 0));
    assert!(mv(&tab, -1));
    check_text(b, "two\none\nthree");
    assert_eq!(cursor(b), 1);
    assert!(!mv(&tab, -1)); // at the top
    assert!(mv(&tab, 1));
    assert!(mv(&tab, 1));
    check_text(b, "one\nthree\ntwo");
    assert_eq!(cursor(b), 11);
    assert!(!mv(&tab, 1)); // at the bottom
                           // A selection of two lines moves as one, the selection with it
    place(b, 0, 6);
    assert!(mv(&tab, 1));
    check_text(b, "two\none\nthree");
    assert_eq!(cursor(b), 4);
    assert_eq!(bound(b), 10);
    b.undo();
    check_text(b, "one\nthree\ntwo");
}

fn duplicate() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/a.txt"), "a.txt", "ab\ncd\n");
    let b = &buf(&tab);
    place(b, 1, 1);
    dup(&tab, 1);
    check_text(b, "ab\nab\ncd\n");
    assert_eq!(cursor(b), 4); // the lower copy
    dup(&tab, -1);
    check_text(b, "ab\nab\nab\ncd\n");
    assert_eq!(cursor(b), 4); // stays on the upper copy
    place(b, 6, 11);
    dup(&tab, 1);
    check_text(b, "ab\nab\nab\ncd\nab\ncd\n");
    assert_eq!(cursor(b), 12);
    assert_eq!(bound(b), 17);
}

fn delete() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/a.txt"), "a.txt", "alpha\nbeta\ngamma");
    let b = &buf(&tab);
    place(b, 8, 8); // "be|ta"
    del(&tab);
    check_text(b, "alpha\ngamma");
    assert_eq!(cursor(b), 8); // column 2 of the next line
    place(b, 10, 10); // the last line
    del(&tab);
    check_text(b, "alpha");
    assert_eq!(cursor(b), 4);
    del(&tab);
    check_text(b, "");
    b.undo();
    check_text(b, "alpha");
}
