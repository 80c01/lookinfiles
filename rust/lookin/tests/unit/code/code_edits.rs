//! code_edits: a line of a buffer ("" out of range); edits applied to a
//! buffer the last first (several on a line), UTF-16 columns of a server
//! converted, out-of-range places clamped, one undo for all; a workspace
//! edit applied to an open tab at once and to a closed file on a worker,
//! done called with the counts, a missing file counted as failed.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{set_text, text};
use crate::support::widget_tree::unref;
use crate::support::{cstr, owned, set_contents, tmp_dir, Suite};
use glib::ffi as gf;
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use lookin::code::code_edits::*;
use lookin::code::lsp_protocol::*;
use lookin::core::app_types::{AppData, EditorTab};
use std::cell::Cell;
use std::ffi::{c_uint, c_void, CStr};
use std::ptr::null_mut;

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

fn line_of(buf: *mut GtkTextBuffer, l: i32) -> Option<String> {
    // SAFETY: a live buffer; the result handed over
    unsafe { owned(code_edits_line(buf, l)) }
}

fn apply_buffer(buf: *mut GtkTextBuffer, edits: &[LspTextEdit], utf8: bool) -> c_uint {
    // SAFETY: a live buffer
    unsafe { code_edits_apply_buffer(buf, edits, utf8.into()) }
}

fn line() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    let buf = unsafe { g::gtk_text_buffer_new(null_mut()) };
    set_text(buf, "one\ntwo\n");
    assert_eq!(line_of(buf, 1).as_deref(), Some("two"));
    assert_eq!(line_of(buf, 2).as_deref(), Some(""));
    assert_eq!(line_of(buf, 3).as_deref(), Some(""));
    assert_eq!(line_of(buf, -1).as_deref(), Some(""));
    // Before the first line: empty, not the last line
    set_text(buf, "one\ntwo");
    assert_eq!(line_of(buf, -1).as_deref(), Some(""));
    assert_eq!(line_of(buf, 2).as_deref(), Some(""));
    unref(buf);
}

fn buffer() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    let buf = unsafe { g::gtk_text_buffer_new(null_mut()) };
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_set_enable_undo(buf, 1) };
    set_text(buf, "int a = b;\nint c;\n");
    // Given first to last: applied last first, so the places hold
    let edits = [edit_new(0, 4, 0, 5, Some("alpha")), edit_new(0, 8, 0, 9, Some("beta")), edit_new(1, 4, 1, 5, Some("gamma"))];
    assert_eq!(apply_buffer(buf, &edits, true), 3);
    assert_eq!(text(buf), "int alpha = beta;\nint gamma;\n");
    // One undo takes all back
    // SAFETY: a live buffer
    unsafe {
        assert_ne!(g::gtk_text_buffer_get_can_undo(buf), 0);
        g::gtk_text_buffer_undo(buf);
    }
    assert_eq!(text(buf), "int a = b;\nint c;\n");

    // UTF-16 columns: 𝄞 counts two, é one
    set_text(buf, "𝄞é x\n");
    let edits = [edit_new(0, 4, 0, 5, Some("y"))];
    assert_eq!(apply_buffer(buf, &edits, false), 1);
    assert_eq!(text(buf), "𝄞é y\n");

    // Out of range: clamped to the line ends and the last line (an end line
    // past the buffer reads as empty, its column 0: "cd" goes)
    set_text(buf, "ab\ncd");
    let edits = [edit_new(1, 9, 7, 9, Some("!")), edit_new(0, 1, 0, 1, None)];
    assert_eq!(apply_buffer(buf, &edits, true), 2);
    assert_eq!(text(buf), "ab\n!");
    assert_eq!(apply_buffer(buf, &[], true), 0);
    unref(buf);
}

thread_local! {
    static GOT: Cell<(c_uint, c_uint, c_uint)> = const { Cell::new((0, 0, 0)) };
    static GOT_CALLS: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_done(_app: *mut AppData, edits: c_uint, files: c_uint, failed: c_uint, data: *mut c_void) {
    // SAFETY: the case passes a C string
    assert_eq!(unsafe { CStr::from_ptr(data.cast()) }.to_str(), Ok("data"));
    GOT.set((edits, files, failed));
    GOT_CALLS.set(GOT_CALLS.get() + 1);
}

fn file_edits(path: &std::path::Path, edits: Vec<LspTextEdit>) -> LspFileEdits {
    LspFileEdits { path: cstr(path.to_str().unwrap()), edits }
}

fn apply(app: *mut AppData, e: &LspWorkspaceEdit) {
    // SAFETY: the app, a workspace edit, a C string for the callback
    unsafe { code_edits_apply(app, e, 1, Some(on_done), c"data".as_ptr() as *mut c_void) };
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
    // SAFETY: a zeroed AppData and tab, freed at the end; the edits handed
    // to their arrays
    unsafe {
        let tab = gf::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = gstr(open_path.to_str().unwrap());
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*tab).buffer, "in the tab\n");
        (*app).editors = gf::g_list_append(null_mut(), tab.cast());

        // Only the open tab: done at once
        let mut e = LspWorkspaceEdit::default();
        e.files.push(file_edits(&open_path, vec![edit_new(0, 0, 0, 2, Some("IN"))]));
        GOT_CALLS.set(0);
        apply(app, &e);
        assert_eq!(GOT_CALLS.get(), 1);
        assert_eq!(GOT.get(), (1, 1, 0));
        assert_eq!(text((*tab).buffer), "IN the tab\n");

        // A closed file and a missing one: on a worker
        e.files.push(file_edits(&disk_path, vec![edit_new(0, 4, 0, 7, Some("new")), edit_new(1, 4, 1, 8, Some("new2"))]));
        e.files.push(file_edits(&missing, vec![edit_new(0, 0, 0, 0, Some("x"))]));
        e.files.push(file_edits(&disk_path, Vec::new())); // no edits: skipped
        GOT_CALLS.set(0);
        apply(app, &e);
        drop(e);
        assert_eq!(GOT_CALLS.get(), 0);
        let deadline = gf::g_get_monotonic_time() + 10 * gf::G_USEC_PER_SEC as i64;
        while GOT_CALLS.get() == 0 && gf::g_get_monotonic_time() < deadline {
            if gf::g_main_context_iteration(null_mut(), 0) == 0 {
                gf::g_usleep(1000);
            }
        }
        assert_eq!(GOT_CALLS.get(), 1);
        assert_eq!(GOT.get(), (3, 2, 1));
        assert_eq!(std::fs::read_to_string(&disk_path).unwrap(), "int new;\nint new2;\n");
        assert_eq!(std::fs::read_to_string(&open_path).unwrap(), "on disk\n"); // the tab was edited, not the file
        assert!(!missing.exists());
        assert_eq!(text((*tab).buffer), "IN the tab\n"); // edited again

        gf::g_list_free((*app).editors);
        unref((*tab).buffer);
        gf::g_free((*tab).path.cast());
        gf::g_free(tab.cast());
        gf::g_free(app.cast());
    }
    let _ = std::fs::remove_dir_all(&dir);
}
