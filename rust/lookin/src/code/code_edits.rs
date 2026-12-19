//! The workspace edits of language servers (rename, code actions,
//! workspace/applyEdit) and the text edits of formatting
//! (code/code_edits.rs): an open tab's buffer is changed (one undo
//! step), a file not open is rewritten on a worker thread (vfs: remote
//! files too).

use crate::editor::editor::editor_find_tab;
use crate::editor::file_save::file_save_text;
use crate::code::lsp_edit::lsp_edit_apply;
use crate::code::lsp_protocol::lsp_column_to_byte;
use crate::code::lsp_protocol::{lsp_file_edits_free, lsp_text_edit_free, LspFileEdits, LspTextEdit,
                                      LspWorkspaceEdit};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_get_contents;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// CodeEditsDoneFunc: applied: how many edits, in how many files, and the
/// files that could not be read or written
pub type CodeEditsDoneFunc =
    Option<unsafe extern "C" fn(app: *mut AppData, edits: c_uint, files: c_uint, failed: c_uint, data: *mut c_void)>;

unsafe extern "C" fn text_edit_free(p: *mut c_void) {
    lsp_text_edit_free(p.cast());
}

unsafe extern "C" fn file_edits_free(p: *mut c_void) {
    lsp_file_edits_free(p.cast());
}

unsafe fn edits_of<'a, T>(a: *const gffi::GPtrArray) -> &'a [*mut T] {
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata as *const *mut T, (*a).len as usize)
    }
}

/// Deep copy of LspFileEdits* for background worker
unsafe fn copy_file_edits(src: &LspFileEdits) -> *mut LspFileEdits {
    let edits = gffi::g_ptr_array_new_with_free_func(Some(text_edit_free));
    for &te in edits_of::<LspTextEdit>(src.edits.cast()) {
        let te = &*te;
        let c = gffi::g_malloc0(std::mem::size_of::<LspTextEdit>()) as *mut LspTextEdit;
        *c = LspTextEdit { start_line: te.start_line, start_col: te.start_col, end_line: te.end_line,
                           end_col: te.end_col, new_text: gffi::g_strdup(te.new_text) };
        gffi::g_ptr_array_add(edits, c.cast());
    }
    let dst = gffi::g_malloc0(std::mem::size_of::<LspFileEdits>()) as *mut LspFileEdits;
    *dst = LspFileEdits { path: gffi::g_strdup(src.path), edits: edits.cast() };
    dst
}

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

/// Apply edits (LspTextEdit*, server columns; utf8: the server counts
/// bytes) to buf as one user action, the last first; how many were applied
///
/// # Safety
/// `buf` is NULL or a GtkTextBuffer; `edits` NULL or an array of
/// LspTextEdit.
pub unsafe extern "C" fn code_edits_apply_buffer(buf: *mut gtk::GtkTextBuffer, edits: *const gffi::GPtrArray,
                                                 utf8: Gboolean) -> c_uint {
    if buf.is_null() || edits.is_null() || (*edits).len == 0 {
        return 0;
    }
    let mut list: Vec<BufEdit> = Vec::with_capacity((*edits).len as usize);
    for &te in edits_of::<LspTextEdit>(edits) {
        let te = &*te;
        let sline = code_edits_line(buf, te.start_line);
        let sc = lsp_column_to_byte(crate::glib::cstr(sline).unwrap_or_default(), te.start_col, utf8 != 0);
        gffi::g_free(sline.cast());
        let eline = code_edits_line(buf, te.end_line);
        let ec = lsp_column_to_byte(crate::glib::cstr(eline).unwrap_or_default(), te.end_col, utf8 != 0);
        gffi::g_free(eline.cast());
        list.push(BufEdit { sl: te.start_line, sc, el: te.end_line, ec,
                            text: if te.new_text.is_null() { c"".as_ptr() } else { te.new_text } });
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
    files: *mut gffi::GPtrArray, // LspFileEdits* written on the worker
    edits: c_uint,               // applied so far (open tabs, then the files)
    done_files: c_uint,
    failed: c_uint,
    done: CodeEditsDoneFunc,
    data: *mut c_void,
}

unsafe extern "C" fn disk_job_free(data: *mut c_void) {
    let j = Box::from_raw(data as *mut DiskJob);
    if !j.files.is_null() {
        gffi::g_ptr_array_unref(j.files);
    }
}

unsafe extern "C" fn disk_worker(task: *mut gio::GTask, _src: *mut gobject::GObject, task_data: *mut c_void,
                                 _canc: *mut gio::GCancellable) {
    let j = &mut *(task_data as *mut DiskJob);
    for &fe in edits_of::<LspFileEdits>(j.files) {
        let fe = &*fe;
        let mut content: *mut c_char = null_mut();
        let mut len: usize = 0;
        if vfs_file_get_contents(fe.path, 64 * 1024 * 1024, &mut content, &mut len, null_mut()) == FALSE {
            j.failed += 1;
            continue;
        }
        let updated = lsp_edit_apply(content, fe.edits, j.utf8, null_mut());
        gffi::g_free(content.cast());
        if updated.is_null() {
            j.failed += 1;
            continue;
        }
        let saved = crate::glib::cstr(fe.path).zip(crate::glib::cstr(updated)).map(|(p, t)| file_save_text(p, t));
        if saved.is_some_and(|r| r.is_ok()) {
            j.done_files += 1;
            j.edits += (*fe.edits).len;
        } else {
            j.failed += 1;
        }
        gffi::g_free(updated.cast());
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
/// `app` is the application's data; `edit` NULL or a workspace edit.
pub unsafe extern "C" fn code_edits_apply(app: *mut AppData, edit: *const LspWorkspaceEdit, utf8: Gboolean,
                                          done: CodeEditsDoneFunc, data: *mut c_void) {
    let j = Box::into_raw(Box::new(DiskJob {
        app,
        utf8,
        files: gffi::g_ptr_array_new_with_free_func(Some(file_edits_free)),
        edits: 0,
        done_files: 0,
        failed: 0,
        done,
        data,
    }));
    let files = if edit.is_null() { null() } else { (*edit).files as *const gffi::GPtrArray };
    for &fe in edits_of::<LspFileEdits>(files) {
        if fe.is_null() || (*fe).path.is_null() || (*fe).edits.is_null() || (*(*fe).edits).len == 0 {
            continue;
        }
        let open = editor_find_tab(app, (*fe).path);
        if !open.is_null() && !(*open).buffer.is_null() {
            (*j).edits += code_edits_apply_buffer((*open).buffer, (*fe).edits.cast(), utf8);
            (*j).done_files += 1;
        } else {
            gffi::g_ptr_array_add((*j).files, copy_file_edits(&*fe).cast());
        }
    }
    if (*(*j).files).len == 0 {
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
