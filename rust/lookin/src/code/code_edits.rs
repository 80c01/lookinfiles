//! The workspace edits of language servers (rename, code actions,
//! workspace/applyEdit) and the text edits of formatting
//! (code/code_edits.rs): an open tab's buffer is changed (one undo
//! step), a file not open is rewritten on a worker thread (vfs: remote
//! files too).

use crate::editor::editor::editor_find_tab;
use crate::editor::file_save::file_save_text;
use crate::code::lsp_edit::lsp_edit_apply;
use crate::code::lsp_protocol::lsp_column_to_byte;
use crate::code::lsp_protocol::{LspFileEdits, LspTextEdit, LspWorkspaceEdit};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_get_contents;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// CodeEditsDoneFunc: applied: how many edits, in how many files, and the
/// files that could not be read or written
pub type CodeEditsDoneFunc =
    Option<unsafe extern "C" fn(app: *mut AppData, edits: c_uint, files: c_uint, failed: c_uint, data: *mut c_void)>;


/// An edit of an open buffer, byte columns
struct BufEdit {
    sl: c_int,
    sc: c_int,
    el: c_int,
    ec: c_int,
    text: *const c_char,
}

/// The text of line in buf (no newline; "" out of range). Caller frees.
///
/// # Safety
/// `buf` is a GtkTextBuffer.
pub unsafe extern "C" fn code_edits_line(buf: *mut gtk::GtkTextBuffer, line: c_int) -> *mut c_char {
    let lines = gtk::gtk_text_buffer_get_line_count(buf);
    if line < 0 || line >= lines {
        return gffi::g_strdup(c"".as_ptr());
    }
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(buf, &mut s, line);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    gtk::gtk_text_iter_get_slice(&s, &e)
}

/// The iterator at line, index (byte), both clamped
unsafe fn iter_at(buf: *mut gtk::GtkTextBuffer, it: &mut gtk::GtkTextIter, lines: c_int, line: c_int, index: c_int) {
    gtk::gtk_text_buffer_get_iter_at_line(buf, it, line.clamp(0, lines - 1));
    let mut eol = *it;
    if gtk::gtk_text_iter_ends_line(&eol) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut eol);
    }
    gtk::gtk_text_iter_set_line_index(it, index.clamp(0, gtk::gtk_text_iter_get_line_index(&eol)));
}

/// Apply edits (server columns; utf8: the server counts bytes) to buf as
/// one user action, the last first; how many were applied
///
/// # Safety
/// `buf` is NULL or a GtkTextBuffer.
pub unsafe fn code_edits_apply_buffer(buf: *mut gtk::GtkTextBuffer, edits: &[LspTextEdit], utf8: Gboolean) -> c_uint {
    if buf.is_null() || edits.is_empty() {
        return 0;
    }
    let mut list: Vec<BufEdit> = Vec::with_capacity(edits.len());
    for te in edits {
        let sline = code_edits_line(buf, te.start_line);
        let sc = lsp_column_to_byte(crate::glib::cstr(sline).unwrap_or_default(), te.start_col, utf8 != 0);
        gffi::g_free(sline.cast());
        let eline = code_edits_line(buf, te.end_line);
        let ec = lsp_column_to_byte(crate::glib::cstr(eline).unwrap_or_default(), te.end_col, utf8 != 0);
        gffi::g_free(eline.cast());
        list.push(BufEdit { sl: te.start_line, sc, el: te.end_line, ec, text: te.new_text.as_ptr() });
    }
    // The last first (a stable sort, as g_array_sort())
    list.sort_by(|a, b| (b.sl, b.sc, b.el, b.ec).cmp(&(a.sl, a.sc, a.el, a.ec)));

    let lines = gtk::gtk_text_buffer_get_line_count(buf);
    gtk::gtk_text_buffer_begin_user_action(buf);
    for be in &list {
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        iter_at(buf, &mut s, lines, be.sl, be.sc);
        iter_at(buf, &mut e, lines, be.el, be.ec);
        gtk::gtk_text_buffer_delete(buf, &mut s, &mut e);
        gtk::gtk_text_buffer_insert(buf, &mut s, be.text, -1);
    }
    gtk::gtk_text_buffer_end_user_action(buf);
    list.len() as c_uint
}

struct DiskJob {
    app: *mut AppData,
    utf8: Gboolean,
    files: Vec<LspFileEdits>, // written on the worker
    edits: c_uint,               // applied so far (open tabs, then the files)
    done_files: c_uint,
    failed: c_uint,
    done: CodeEditsDoneFunc,
    data: *mut c_void,
}

unsafe extern "C" fn disk_job_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut DiskJob));
}

unsafe extern "C" fn disk_worker(task: *mut gio::GTask, _src: *mut gobject::GObject, task_data: *mut c_void,
                                 _canc: *mut gio::GCancellable) {
    let j = &mut *(task_data as *mut DiskJob);
    for fe in &j.files {
        let mut content: *mut c_char = null_mut();
        let mut len: usize = 0;
        if vfs_file_get_contents(fe.path.as_ptr(), 64 * 1024 * 1024, &mut content, &mut len, null_mut()) == FALSE {
            j.failed += 1;
            continue;
        }
        let updated = lsp_edit_apply(crate::glib::cstr(content).unwrap_or_default(), &fe.edits, j.utf8 != 0);
        gffi::g_free(content.cast());
        let Ok(updated) = updated else {
            j.failed += 1;
            continue;
        };
        if file_save_text(fe.path.as_bytes(), &updated).is_ok() {
            j.done_files += 1;
            j.edits += fe.edits.len() as c_uint;
        } else {
            j.failed += 1;
        }
    }
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_disk_done(_src: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let j: *mut DiskJob = gio::g_task_get_task_data(res.cast()).cast();
    if j.is_null() {
        return;
    }
    let j = &*j;
    if let Some(done) = j.done {
        done(j.app, j.edits, j.done_files, j.failed, j.data);
    }
}

/// Apply edit: its open files at once, the others on a worker; done (may
/// be NULL) is called once all are, at once when every file is open
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn code_edits_apply(app: *mut AppData, edit: &LspWorkspaceEdit, utf8: Gboolean, done: CodeEditsDoneFunc,
                               data: *mut c_void) {
    let j = Box::into_raw(Box::new(DiskJob {
        app,
        utf8,
        files: Vec::new(),
        edits: 0,
        done_files: 0,
        failed: 0,
        done,
        data,
    }));
    for fe in &edit.files {
        if fe.edits.is_empty() {
            continue;
        }
        let open = editor_find_tab(app, fe.path.as_ptr());
        if !open.is_null() && !(*open).buffer.is_null() {
            (*j).edits += code_edits_apply_buffer((*open).buffer, &fe.edits, utf8);
            (*j).done_files += 1;
        } else {
            // A copy for the worker
            (*j).files.push(fe.clone());
        }
    }
    if (*j).files.is_empty() {
        if let Some(done) = done {
            done(app, (*j).edits, (*j).done_files, 0, data);
        }
        disk_job_free(j.cast());
        return;
    }
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_disk_done), null_mut());
    gio::g_task_set_task_data(task, j.cast(), Some(disk_job_free));
    gio::g_task_run_in_thread(task, Some(disk_worker));
    gobject::g_object_unref(task.cast());
}
