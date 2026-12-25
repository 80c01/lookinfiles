//! code_edits: a line of a buffer ("" out of range); edits applied to a
//! buffer the last first (several on a line), UTF-16 columns of a server
//! converted, out-of-range places clamped, one undo for all; a workspace
//! edit applied to an open tab at once and to a closed file on a worker,
//! done called with the counts, a missing file counted as failed.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, list_set, tab_text};
use crate::support::gui::buffer_text;
use crate::support::{cstr, set_contents, tmp_dir, wait_until, Suite};
use gtk4::prelude::*;
use gtk4::TextBuffer;
use lookin::code::code_edits::*;
use lookin::code::lsp_protocol::*;
use lookin::core::app_types::App;
use std::cell::Cell;
use std::ffi::c_uint;

pub const SUITE: Suite = Suite {
    name: "code_edits",
    display: true,
    cases: &[("line", line), ("buffer", buffer), ("workspace", workspace)],
    ..Suite::BASE
};

/// An edit (no text: "")
fn edit_new(sl: i32, sc: i32, el: i32, ec: i32, t: Option<&str>) -> LspTextEdit {
    LspTextEdit { start_line: sl, start_col: sc, end_line: el, end_col: ec, new_text: cstr(t.unwrap_or("")) }
}

fn line() {
    if no_display() {
        return;
    }
    let buf = TextBuffer::new(None);
    buf.set_text("one\ntwo\n");
    assert_eq!(code_edits_line(&buf, 1), "two");
    assert_eq!(code_edits_line(&buf, 2), "");
    assert_eq!(code_edits_line(&buf, 3), "");
    assert_eq!(code_edits_line(&buf, -1), "");
    // Before the first line: empty, not the last line
    buf.set_text("one\ntwo");
    assert_eq!(code_edits_line(&buf, -1), "");
    assert_eq!(code_edits_line(&buf, 2), "");
}

fn buffer() {
    if no_display() {
        return;
    }
    let buf = TextBuffer::new(None);
    buf.set_enable_undo(true);
    buf.set_text("int a = b;\nint c;\n");
    // Given first to last: applied last first, so the places hold
    let edits =
        [edit_new(0, 4, 0, 5, Some("alpha")), edit_new(0, 8, 0, 9, Some("beta")), edit_new(1, 4, 1, 5, Some("gamma"))];
    assert_eq!(code_edits_apply_buffer(&buf, &edits, true), 3);
    assert_eq!(buffer_text(&buf, true), "int alpha = beta;\nint gamma;\n");
    // One undo takes all back
    assert!(buf.can_undo());
    buf.undo();
    assert_eq!(buffer_text(&buf, true), "int a = b;\nint c;\n");

    // UTF-16 columns: 𝄞 counts two, é one
    buf.set_text("𝄞é x\n");
    let edits = [edit_new(0, 4, 0, 5, Some("y"))];
    assert_eq!(code_edits_apply_buffer(&buf, &edits, false), 1);
    assert_eq!(buffer_text(&buf, true), "𝄞é y\n");

    // Out of range: clamped to the line ends and the last line (an end line
    // past the buffer reads as empty, its column 0: "cd" goes)
    buf.set_text("ab\ncd");
    let edits = [edit_new(1, 9, 7, 9, Some("!")), edit_new(0, 1, 0, 1, None)];
    assert_eq!(code_edits_apply_buffer(&buf, &edits, true), 2);
    assert_eq!(buffer_text(&buf, true), "ab\n!");
    assert_eq!(code_edits_apply_buffer(&buf, &[], true), 0);
}

thread_local! {
    static GOT: Cell<(c_uint, c_uint, c_uint)> = const { Cell::new((0, 0, 0)) };
    static GOT_CALLS: Cell<i32> = const { Cell::new(0) };
}

fn on_done(data: &'static str) -> CodeEditsDoneFunc {
    Box::new(move |_app, edits, files, failed| {
        assert_eq!(data, "data");
        GOT.set((edits, files, failed));
        GOT_CALLS.set(GOT_CALLS.get() + 1);
    })
}

fn file_edits(path: &std::path::Path, edits: Vec<LspTextEdit>) -> LspFileEdits {
    LspFileEdits { path: cstr(path.to_str().unwrap()), edits }
}

fn apply(app: App, e: &LspWorkspaceEdit) {
    code_edits_apply(app, e, true, Some(on_done("data")));
}

fn workspace() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("edits-test-XXXXXX");
    let open_path = dir.join("open.c");
    let disk_path = dir.join("disk.c");
    let missing = dir.join("missing.c");
    set_contents(&open_path, "on disk\n");
    set_contents(&disk_path, "int old;\nint old2;\n");

    let app = app_new();
    let tab = buffer_tab(None, open_path.to_str().unwrap(), "in the tab\n");
    list_set(&app.editors, std::slice::from_ref(&tab));

    // Only the open tab: done at once
    let mut e = LspWorkspaceEdit::default();
    e.files.push(file_edits(&open_path, vec![edit_new(0, 0, 0, 2, Some("IN"))]));
    GOT_CALLS.set(0);
    apply(app, &e);
    assert_eq!(GOT_CALLS.get(), 1);
    assert_eq!(GOT.get(), (1, 1, 0));
    assert_eq!(tab_text(&tab), "IN the tab\n");

    // A closed file and a missing one: on a worker
    e.files.push(file_edits(&disk_path, vec![edit_new(0, 4, 0, 7, Some("new")), edit_new(1, 4, 1, 8, Some("new2"))]));
    e.files.push(file_edits(&missing, vec![edit_new(0, 0, 0, 0, Some("x"))]));
    e.files.push(file_edits(&disk_path, Vec::new())); // no edits: skipped
    GOT_CALLS.set(0);
    apply(app, &e);
    drop(e);
    assert_eq!(GOT_CALLS.get(), 0);
    wait_until(|| GOT_CALLS.get() != 0);
    assert_eq!(GOT_CALLS.get(), 1);
    assert_eq!(GOT.get(), (3, 2, 1));
    assert_eq!(std::fs::read_to_string(&disk_path).unwrap(), "int new;\nint new2;\n");
    assert_eq!(std::fs::read_to_string(&open_path).unwrap(), "on disk\n"); // the tab was edited, not the file
    assert!(!missing.exists());
    assert_eq!(tab_text(&tab), "IN the tab\n"); // edited again

    app.editors.borrow_mut().clear();
    let _ = std::fs::remove_dir_all(&dir);
}
