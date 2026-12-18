//! editor_lines: comment toggling (by path or name, unknown comments, the
//! cursor following the text), moving lines up and down (stops at the
//! ends, the selection following), duplicating up and down, deleting
//! (middle, last lines, the whole text), each one undo step.

use crate::support::app::gstr;
use crate::support::display::no_display;
use crate::support::text::{cursor_offset, iter, iter_at, set_text, text};
use crate::support::widget_tree::unref;
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use lookin::core::app_types::EditorTab;
use lookin::editor::editor_lines::*;
use std::ptr::null_mut;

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

fn check_text(b: *mut GtkTextBuffer, want: &str) {
    assert_eq!(text(b), want);
}

fn cursor(b: *mut GtkTextBuffer) -> i32 {
    cursor_offset(b)
}

fn bound(b: *mut GtkTextBuffer) -> i32 {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark(b, &mut it, g::gtk_text_buffer_get_selection_bound(b));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn place(b: *mut GtkTextBuffer, ins: i32, sel: i32) {
    let (a, z) = (iter_at(b, ins), iter_at(b, sel));
    // SAFETY: a live buffer, its iterators
    unsafe { g::gtk_text_buffer_select_range(b, &a, &z) };
}

fn can_undo(b: *mut GtkTextBuffer) -> bool {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_can_undo(b) != 0 }
}

fn undo(b: *mut GtkTextBuffer) {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_undo(b) };
}

fn tab_new(path: Option<&str>, name: &str, t: &str) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab, GTK started
    unsafe {
        let tab = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = path.map_or(null_mut(), gstr);
        (*tab).name = gstr(name);
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*tab).buffer, t);
        tab
    }
}

fn tab_free(tab: *mut EditorTab) {
    // SAFETY: a tab of tab_new(), freed once
    unsafe {
        unref((*tab).buffer);
        glib::ffi::g_free((*tab).path.cast());
        glib::ffi::g_free((*tab).name.cast());
        glib::ffi::g_free(tab.cast());
    }
}

fn buf(tab: *mut EditorTab) -> *mut GtkTextBuffer {
    // SAFETY: a live tab
    unsafe { (*tab).buffer }
}

fn toggle(tab: *mut EditorTab) -> bool {
    // SAFETY: NULL or a live tab
    unsafe { editor_lines_toggle_comment(tab) != 0 }
}

fn mv(tab: *mut EditorTab, dir: i32) -> bool {
    // SAFETY: a live tab
    unsafe { editor_lines_move(tab, dir) != 0 }
}

fn dup(tab: *mut EditorTab, dir: i32) {
    // SAFETY: NULL or a live tab
    unsafe { editor_lines_duplicate(tab, dir) };
}

fn del(tab: *mut EditorTab) {
    // SAFETY: NULL or a live tab
    unsafe { editor_lines_delete(tab) };
}

fn comment() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/main.c"), "main.c", "int a;\n  int b;\nint c;\n");
    let b = buf(tab);
    place(b, 3, 3); // in "int a;"
    assert!(toggle(tab));
    check_text(b, "// int a;\n  int b;\nint c;\n");
    assert_eq!(cursor(b), 6); // follows the text
    assert!(can_undo(b));
    undo(b);
    check_text(b, "int a;\n  int b;\nint c;\n");
    // Two lines, the selection ending at a line start leaves that line out
    place(b, 0, 16);
    assert!(toggle(tab));
    check_text(b, "// int a;\n//   int b;\nint c;\n");
    assert_eq!(cursor(b), 0); // at a line start: stays
    // All commented: uncommented
    place(b, 0, 22);
    assert!(toggle(tab));
    check_text(b, "int a;\n  int b;\nint c;\n");
    tab_free(tab);
    // By name when there is no path; unknown comments: FALSE
    let tab = tab_new(None, "x.py", "a = 1\n");
    place(buf(tab), 0, 0);
    assert!(toggle(tab));
    check_text(buf(tab), "# a = 1\n");
    tab_free(tab);
    let tab = tab_new(Some("/p/notes.txt"), "notes.txt", "words\n");
    assert!(!toggle(tab));
    check_text(buf(tab), "words\n");
    assert!(!can_undo(buf(tab)));
    tab_free(tab);
    assert!(!toggle(null_mut()));
    // The path decides over the name
    let tab = tab_new(Some("/p/tool.py"), "main.c", "a = 1\n");
    place(buf(tab), 0, 0);
    assert!(toggle(tab));
    check_text(buf(tab), "# a = 1\n");
    tab_free(tab);
    // Nothing to change (blank lines): no edit, no undo step
    let tab = tab_new(Some("/p/main.c"), "main.c", "  \n\t\nx;\n");
    place(buf(tab), 1, 4);
    assert!(toggle(tab));
    check_text(buf(tab), "  \n\t\nx;\n");
    assert!(!can_undo(buf(tab)));
    tab_free(tab);
    // Both ends inside their lines: both follow the text
    let tab = tab_new(Some("/p/main.c"), "main.c", "int a;\nint b;\n");
    place(buf(tab), 2, 9); // "in|t a;" to "in|t b;"
    assert!(toggle(tab));
    check_text(buf(tab), "// int a;\n// int b;\n");
    assert_eq!(cursor(buf(tab)), 5);
    assert_eq!(bound(buf(tab)), 15);
    tab_free(tab);
}

fn move_() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/a.txt"), "a.txt", "one\ntwo\nthree");
    let b = buf(tab);
    place(b, 5, 5); // "t|wo"
    assert!(!mv(tab, 0));
    assert!(mv(tab, -1));
    check_text(b, "two\none\nthree");
    assert_eq!(cursor(b), 1);
    assert!(!mv(tab, -1)); // at the top
    assert!(mv(tab, 1));
    assert!(mv(tab, 1));
    check_text(b, "one\nthree\ntwo");
    assert_eq!(cursor(b), 11);
    assert!(!mv(tab, 1)); // at the bottom
    // A selection of two lines moves as one, the selection with it
    place(b, 0, 6);
    assert!(mv(tab, 1));
    check_text(b, "two\none\nthree");
    assert_eq!(cursor(b), 4);
    assert_eq!(bound(b), 10);
    undo(b);
    check_text(b, "one\nthree\ntwo");
    tab_free(tab);
}

fn duplicate() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/a.txt"), "a.txt", "ab\ncd\n");
    let b = buf(tab);
    place(b, 1, 1);
    dup(tab, 1);
    check_text(b, "ab\nab\ncd\n");
    assert_eq!(cursor(b), 4); // the lower copy
    dup(tab, -1);
    check_text(b, "ab\nab\nab\ncd\n");
    assert_eq!(cursor(b), 4); // stays on the upper copy
    place(b, 6, 11);
    dup(tab, 1);
    check_text(b, "ab\nab\nab\ncd\nab\ncd\n");
    assert_eq!(cursor(b), 12);
    assert_eq!(bound(b), 17);
    dup(null_mut(), 1);
    tab_free(tab);
}

fn delete() {
    if no_display() {
        return;
    }
    let tab = tab_new(Some("/p/a.txt"), "a.txt", "alpha\nbeta\ngamma");
    let b = buf(tab);
    place(b, 8, 8); // "be|ta"
    del(tab);
    check_text(b, "alpha\ngamma");
    assert_eq!(cursor(b), 8); // column 2 of the next line
    place(b, 10, 10); // the last line
    del(tab);
    check_text(b, "alpha");
    assert_eq!(cursor(b), 4);
    del(tab);
    check_text(b, "");
    undo(b);
    check_text(b, "alpha");
    del(null_mut());
    tab_free(tab);
}
