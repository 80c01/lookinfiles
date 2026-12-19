//! The workspace edits of language servers (rename, code actions,
//! workspace/applyEdit) and the text edits of formatting
//! (code/code_edits.rs): an open tab's buffer is changed (one undo
//! step), a file not open is rewritten on a worker thread (vfs: remote
//! files too).

use crate::code::lsp_edit::lsp_edit_apply;
use crate::code::lsp_protocol::lsp_column_to_byte;
use crate::code::lsp_protocol::{LspFileEdits, LspTextEdit, LspWorkspaceEdit};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_get_contents;
use crate::editor::editor::editor_find_tab;
use crate::editor::file_save::file_save_text;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::null_mut;

/// Called once the edits are applied: how many edits, in how many files,
/// and the files that could not be read or written
pub type CodeEditsDoneFunc = Box<dyn FnOnce(*mut AppData, c_uint, c_uint, c_uint)>;

/// The text of line in buf (no newline; "" out of range)
pub fn code_edits_line(buf: &gtk4::TextBuffer, line: c_int) -> glib::GString {
    if line < 0 || line >= buf.line_count() {
        return glib::GString::new();
    }
    let Some(s) = buf.iter_at_line(line) else { return glib::GString::new() };
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    s.slice(&e)
}

/// The iterator at line, index (byte), both clamped
fn iter_at(buf: &gtk4::TextBuffer, lines: c_int, line: c_int, index: c_int) -> gtk4::TextIter {
    let mut it = buf.iter_at_line(line.clamp(0, lines - 1)).unwrap_or_else(|| buf.end_iter());
    let mut eol = it;
    if !eol.ends_line() {
        eol.forward_to_line_end();
    }
    it.set_line_index(index.clamp(0, eol.line_index()));
    it
}

/// Apply edits (server columns; utf8: the server counts bytes) to buf as
/// one user action, the last first; how many were applied
pub fn code_edits_apply_buffer(buf: &gtk4::TextBuffer, edits: &[LspTextEdit], utf8: bool) -> c_uint {
    if edits.is_empty() {
        return 0;
    }
    // Byte columns
    let mut list: Vec<(c_int, c_int, c_int, c_int, &CStr)> = edits
        .iter()
        .map(|te| {
            let sc = lsp_column_to_byte(code_edits_line(buf, te.start_line).as_bytes(), te.start_col, utf8);
            let ec = lsp_column_to_byte(code_edits_line(buf, te.end_line).as_bytes(), te.end_col, utf8);
            (te.start_line, sc, te.end_line, ec, te.new_text.as_c_str())
        })
        .collect();
    // The last first (a stable sort, as g_array_sort())
    list.sort_by(|a, b| (b.0, b.1, b.2, b.3).cmp(&(a.0, a.1, a.2, a.3)));

    let lines = buf.line_count();
    buf.begin_user_action();
    for &(sl, sc, el, ec, text) in &list {
        let mut s = iter_at(buf, lines, sl, sc);
        let mut e = iter_at(buf, lines, el, ec);
        buf.delete(&mut s, &mut e);
        buf.insert(&mut s, &String::from_utf8_lossy(text.to_bytes()));
    }
    buf.end_user_action();
    list.len() as c_uint
}

/// The contents of a file (vfs: remote files too), up to a NUL byte as the
/// C code read them
fn read_file(path: &CStr) -> Option<Vec<u8>> {
    let mut content: *mut c_char = null_mut();
    let mut len: usize = 0;
    // SAFETY: a C string and locations; the contents are copied, then freed
    unsafe {
        if vfs_file_get_contents(path.as_ptr(), 64 * 1024 * 1024, &mut content, &mut len, null_mut()) == 0 {
            return None;
        }
        let text = crate::glib::cstr(content).unwrap_or_default().to_vec();
        glib::ffi::g_free(content.cast());
        Some(text)
    }
}

/// Rewrite files (on a worker): (edits, files) applied, files failed
fn write_files(files: &[LspFileEdits], utf8: bool) -> (c_uint, c_uint, c_uint) {
    let (mut edits, mut done, mut failed) = (0, 0, 0);
    for fe in files {
        let Some(content) = read_file(&fe.path) else {
            failed += 1;
            continue;
        };
        let Ok(updated) = lsp_edit_apply(&content, &fe.edits, utf8) else {
            failed += 1;
            continue;
        };
        if file_save_text(fe.path.as_bytes(), &updated).is_ok() {
            done += 1;
            edits += fe.edits.len() as c_uint;
        } else {
            failed += 1;
        }
    }
    (edits, done, failed)
}

/// Apply edit: its open files at once, the others on a worker; done (may
/// be None) is called once all are, at once when every file is open
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn code_edits_apply(app: *mut AppData, edit: &LspWorkspaceEdit, utf8: bool, done: Option<CodeEditsDoneFunc>) {
    let (mut edits, mut done_files) = (0, 0);
    let mut files = Vec::new(); // a copy for the worker
    for fe in &edit.files {
        if fe.edits.is_empty() {
            continue;
        }
        let open = editor_find_tab(app, fe.path.as_ptr());
        if !open.is_null() && !(*open).buffer.is_null() {
            let buf: gtk4::TextBuffer = from_glib_none((*open).buffer);
            edits += code_edits_apply_buffer(&buf, &fe.edits, utf8);
            done_files += 1;
        } else {
            files.push(fe.clone());
        }
    }
    if files.is_empty() {
        if let Some(done) = done {
            done(app, edits, done_files, 0);
        }
        return;
    }
    let n = files.len() as c_uint;
    glib::MainContext::default().spawn_local(async move {
        let written = gio::spawn_blocking(move || write_files(&files, utf8)).await;
        let (e, f, failed) = written.unwrap_or((0, 0, n));
        if let Some(done) = done {
            done(app, edits + e, done_files + f, failed);
        }
    });
}
