//! Multi-file symbol rename via LSP textDocument/prepareRename and
//! textDocument/rename (code/code_rename.rs, docs/code-nav.md): an
//! AppDialog asks the new name, the workspace edit is applied to the open
//! tabs and the files (code_edits.rs), a summary is shown.
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_edits::{code_edits_apply, code_edits_line};
use crate::code::code_intel::{code_intel_prepare_rename, code_intel_rename, code_intel_supports_rename,
                              code_intel_utf8_positions};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspWorkspaceEdit;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ntr, tr_static};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open,
                             app_dialog_new_empty, app_dialog_present, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use crate::core::app_events::APP_EVENT_FILES_CHANGED;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const FALSE: Gboolean = 0;

const RESPONSE_RENAME: c_int = 1;
use crate::widgets::dialog::APP_RESPONSE_CANCEL;

struct RenameCtx {
    app: *mut AppData,
    tab: *mut EditorTab,
    message: CodeNavMessageFunc,
    line: c_int,
    col: c_int, // byte index
    old_name: *mut c_char,
    new_name: *mut c_char,
    utf8: Gboolean,
}

unsafe fn rename_ctx_free(ctx: *mut RenameCtx) {
    if ctx.is_null() {
        return;
    }
    let ctx = Box::from_raw(ctx);
    gffi::g_free(ctx.old_name.cast());
    gffi::g_free(ctx.new_name.cast());
}

unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !app.is_null() && !tab.is_null() && !gffi::g_list_find((*app).editors, tab.cast()).is_null()
}

unsafe fn report_msg(ctx: &RenameCtx, msg: *const c_char) {
    if let Some(message) = ctx.message {
        if tab_alive(ctx.app, ctx.tab) {
            message(ctx.tab, msg);
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn finish_rename_summary(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc,
                                old_name: *const c_char, new_name: *const c_char, total_edits: c_uint,
                                total_files: c_uint, failed: c_uint) {
    let e_str = gffi::g_strdup_printf(ntr("%u edit", "%u edits", total_edits as u64).as_ptr(), total_edits);
    let f_str = gffi::g_strdup_printf(ntr("%u file", "%u files", total_files as u64).as_ptr(), total_files);
    let summary = if failed > 0 {
        gffi::g_strdup_printf(tr_static("Renamed “%1$s” to “%2$s” (%3$s in %4$s; %5$u failed)"), old_name, new_name, e_str,
                              f_str, failed)
    } else {
        gffi::g_strdup_printf(tr_static("Renamed “%1$s” to “%2$s” (%3$s in %4$s)"), old_name, new_name, e_str, f_str)
    };
    app_notice(app, summary, FALSE);
    if let Some(message) = message {
        if tab_alive(app, tab) {
            message(tab, summary);
        }
    }
    gffi::g_free(summary.cast());
    gffi::g_free(e_str.cast());
    gffi::g_free(f_str.cast());
    app_emit(app, APP_EVENT_FILES_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// After the edits: the summary (ctx freed)
unsafe extern "C" fn on_renamed(app: *mut AppData, edits: c_uint, files: c_uint, failed: c_uint, data: *mut c_void) {
    let ctx = data as *mut RenameCtx;
    finish_rename_summary(app, (*ctx).tab, (*ctx).message, (*ctx).old_name, (*ctx).new_name, edits, files, failed);
    rename_ctx_free(ctx);
}

unsafe extern "C" fn on_rename_edits(app: *mut AppData, _tab: *mut EditorTab, edit: *mut c_void, data: *mut c_void) {
    let ctx = data as *mut RenameCtx;
    let edit = edit as *mut LspWorkspaceEdit;
    if edit.is_null() || (*edit).files.is_null() || (*(*edit).files).len == 0 {
        report_msg(&*ctx, tr_static("No rename edits returned by language server"));
        rename_ctx_free(ctx);
        return;
    }
    code_edits_apply(app, edit.cast(), (*ctx).utf8, Some(on_renamed), ctx.cast());
}

struct RenameDialog {
    ctx: *mut RenameCtx,
    dialog: *mut Widget,
    entry: *mut Widget,
}

unsafe extern "C" fn rename_dialog_free(data: *mut c_void) {
    let rd = Box::from_raw(data as *mut RenameDialog);
    if !rd.ctx.is_null() {
        rename_ctx_free(rd.ctx);
    }
}

unsafe fn submit_rename(rd: *mut RenameDialog) {
    let next = gffi::g_strdup(gtk::gtk_editable_get_text((*rd).entry.cast()));
    gffi::g_strchomp(gffi::g_strchug(next));
    if *next == 0 || gffi::g_strcmp0(next, (*(*rd).ctx).old_name) == 0 {
        gffi::g_free(next.cast());
        app_dialog_destroy((*rd).dialog.cast());
        return;
    }
    let ctx = (*rd).ctx;
    (*rd).ctx = null_mut(); // transferred to rename request
    (*ctx).new_name = next;
    app_dialog_destroy((*rd).dialog.cast());

    if !tab_alive((*ctx).app, (*ctx).tab)
       || code_intel_rename((*ctx).app, (*ctx).tab, (*ctx).line, (*ctx).col, (*ctx).new_name, Some(on_rename_edits),
                            ctx.cast())
          == FALSE
    {
        report_msg(&*ctx, tr_static("Could not send rename request to language server"));
        rename_ctx_free(ctx);
    }
}

unsafe extern "C" fn on_dialog_response(dialog: *mut Widget, response: c_int, data: *mut c_void) {
    if response == RESPONSE_RENAME {
        submit_rename(data as *mut RenameDialog);
        return;
    }
    app_dialog_destroy(dialog.cast());
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkEntry, data: *mut c_void) {
    submit_rename(data as *mut RenameDialog);
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type EntryHandler = unsafe extern "C" fn(*mut gtk::GtkEntry, *mut c_void);
type ResponseHandler = unsafe extern "C" fn(*mut Widget, c_int, *mut c_void);

unsafe fn show_rename_dialog(ctx: *mut RenameCtx) {
    let app = (*ctx).app;
    if !tab_alive(app, (*ctx).tab) || (*app).window.is_null() || app_dialog_is_open((*app).window) != FALSE {
        rename_ctx_free(ctx);
        return;
    }
    let rd = Box::into_raw(Box::new(RenameDialog { ctx, dialog: null_mut(), entry: null_mut() }));

    (*rd).dialog = app_dialog_new_empty(tr_static("Rename Symbol"), (*app).window);
    app_dialog_add_button((*rd).dialog.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button((*rd).dialog.cast(), tr_static("_Rename"), RESPONSE_RENAME);
    app_dialog_set_width((*rd).dialog.cast(), 420);
    app_dialog_set_default_response((*rd).dialog.cast(), RESPONSE_RENAME);

    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(area, 14);
    gtk::gtk_widget_set_margin_bottom(area, 14);
    gtk::gtk_widget_set_margin_start(area, 16);
    gtk::gtk_widget_set_margin_end(area, 16);
    gtk::gtk_box_append(app_dialog_get_content_area((*rd).dialog.cast()).cast(), area);

    let prompt = gffi::g_strdup_printf(tr_static("New name for “%s”:"), (*ctx).old_name);
    let lbl = gtk::gtk_label_new(prompt);
    gffi::g_free(prompt.cast());
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_box_append(area.cast(), lbl);

    (*rd).entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text((*rd).entry.cast(), (*ctx).old_name);
    gtk::gtk_editable_select_region((*rd).entry.cast(), 0, -1);
    connect((*rd).entry.cast(), c"activate", on_entry_activate as EntryHandler as *const (), rd.cast());
    gtk::gtk_box_append(area.cast(), (*rd).entry);

    connect((*rd).dialog.cast(), c"response", on_dialog_response as ResponseHandler as *const (), rd.cast());
    gobject::g_object_set_data_full((*rd).dialog.cast(), c"rename-dialog".as_ptr(), rd.cast(), Some(rename_dialog_free));
    app_dialog_present((*rd).dialog.cast());
    gtk::gtk_widget_grab_focus((*rd).entry);
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn on_prepare_done(_app: *mut AppData, tab: *mut EditorTab, ok: Gboolean, placeholder: *const c_char,
                                     sl: c_int, sc: c_int, el: c_int, ec: c_int, data: *mut c_void) {
    let ctx = data as *mut RenameCtx;
    if ok == FALSE {
        report_msg(&*ctx, tr_static("Cannot rename the symbol at the cursor"));
        rename_ctx_free(ctx);
        return;
    }
    if !placeholder.is_null() && *placeholder != 0 {
        gffi::g_free((*ctx).old_name.cast());
        (*ctx).old_name = gffi::g_strdup(placeholder);
    } else if sl >= 0 && sl == el && ec > sc && tab_alive((*ctx).app, tab) {
        let line = code_edits_line((*tab).buffer, sl);
        let len = libc::strlen(line);
        if ec as usize <= len {
            gffi::g_free((*ctx).old_name.cast());
            (*ctx).old_name = gffi::g_strndup(line.add(sc as usize), (ec - sc) as usize);
        }
        gffi::g_free(line.cast());
    }
    show_rename_dialog(ctx);
}

/// Start renaming the symbol under the cursor of tab. Requires a running
/// language server that supports rename; message may be NULL.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn code_rename_start(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    if code_nav_is_code(tab) == FALSE {
        if let Some(message) = message {
            message(tab, tr_static("No code navigation for this file type"));
        }
        return;
    }
    if code_intel_supports_rename(app, tab) == FALSE {
        if let Some(message) = message {
            message(tab, tr_static("Rename requires a running language server"));
        }
        return;
    }

    let mut cur: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut cur, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    let line = gtk::gtk_text_iter_get_line(&cur);
    let col = gtk::gtk_text_iter_get_line_index(&cur);

    let line_str = code_edits_line((*tab).buffer, line);
    let (mut ws, mut we) = (0, 0);
    let lang = code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default());
    let word = if code_word_at(crate::glib::cstr(line_str).unwrap_or_default(), col, lang).map(|(s, e)| { ws = s; we = e; }).is_some() {
        gffi::g_strndup(line_str.add(ws as usize), (we - ws) as usize)
    } else {
        null_mut()
    };
    gffi::g_free(line_str.cast());
    if word.is_null() || *word == 0 {
        gffi::g_free(word.cast());
        if let Some(message) = message {
            message(tab, tr_static("No symbol at the cursor"));
        }
        return;
    }

    let ctx = Box::into_raw(Box::new(RenameCtx { app,
                                                 tab,
                                                 message,
                                                 line,
                                                 col,
                                                 old_name: word,
                                                 new_name: null_mut(),
                                                 utf8: code_intel_utf8_positions(app, tab) }));
    if code_intel_prepare_rename(app, tab, line, col, Some(on_prepare_done), ctx.cast()) == FALSE {
        show_rename_dialog(ctx);
    }
}
