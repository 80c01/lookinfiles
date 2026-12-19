//! Multi-file symbol rename via LSP textDocument/prepareRename and
//! textDocument/rename (code/code_rename.rs, docs/code-nav.md): an
//! AppDialog asks the new name, the workspace edit is applied to the open
//! tabs and the files (code_edits.rs), a summary is shown.

use crate::code::code_edits::{code_edits_apply, code_edits_line};
use crate::code::code_intel::{code_intel_prepare_rename, code_intel_rename, code_intel_supports_rename,
                              code_intel_utf8_positions, PrepareRenameAnswer};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspWorkspaceEdit;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::gettext::{ntr, tr};
use crate::glib::{cstr, cstring, printf, strip, Arg};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_is_open,
                             app_dialog_new_empty, app_dialog_present, app_dialog_set_default_response,
                             app_dialog_set_width, APP_RESPONSE_CANCEL};
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;

const RESPONSE_RENAME: c_int = 1;

struct RenameCtx {
    app: *mut AppData,
    tab: *mut EditorTab,
    message: CodeNavMessageFunc,
    line: c_int,
    col: c_int, // byte index
    old_name: Vec<u8>,
    utf8: bool,
}

/// Whether tab is still open
///
/// # Safety
/// `app` is NULL or the application's data.
unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !app.is_null() && !tab.is_null() && !gtk4::glib::ffi::g_list_find((*app).editors, tab.cast()).is_null()
}

/// Say msg to tab through message, when the tab is still open
///
/// # Safety
/// `app` is NULL or the application's data; message takes a tab.
unsafe fn say(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, msg: &CStr) {
    if let Some(message) = message {
        if tab_alive(app, tab) {
            message(tab, msg.as_ptr());
        }
    }
}

fn report_msg(ctx: &RenameCtx, msg: &CStr) {
    // SAFETY: the context's application, tab and message function
    unsafe { say(ctx.app, ctx.tab, ctx.message, msg) };
}

/// After the edits: the summary
fn finish_rename_summary(ctx: &RenameCtx, new_name: &[u8], total_edits: c_uint, total_files: c_uint, failed: c_uint) {
    let e_str = printf(&ntr("%u edit", "%u edits", total_edits as u64), &[Arg::U(total_edits)]);
    let f_str = printf(&ntr("%u file", "%u files", total_files as u64), &[Arg::U(total_files)]);
    let (old, new, e_str, f_str) = (cstring(&ctx.old_name), cstring(new_name), cstring(&e_str), cstring(&f_str));
    // SAFETY: the formats take these arguments (more than printf() takes);
    // the context's application, tab and message function
    unsafe {
        use gtk4::glib::ffi::g_strdup_printf;
        let summary = if failed > 0 {
            g_strdup_printf(tr("Renamed “%1$s” to “%2$s” (%3$s in %4$s; %5$u failed)").as_ptr(), old.as_ptr(), new.as_ptr(),
                            e_str.as_ptr(), f_str.as_ptr(), failed)
        } else {
            g_strdup_printf(tr("Renamed “%1$s” to “%2$s” (%3$s in %4$s)").as_ptr(), old.as_ptr(), new.as_ptr(), e_str.as_ptr(),
                            f_str.as_ptr())
        };
        let summary = cstring(&crate::glib::take(summary).unwrap_or_default());
        app_notice(ctx.app, summary.as_ptr(), 0);
        say(ctx.app, ctx.tab, ctx.message, &summary);
        app_emit(ctx.app, APP_EVENT_FILES_CHANGED);
        app_emit(ctx.app, APP_EVENT_STATUS_CHANGED);
    }
}

/// The edit of the server: applied, then the summary
fn on_rename_edits(app: *mut AppData, ctx: RenameCtx, new_name: Vec<u8>, edit: Option<&LspWorkspaceEdit>) {
    let Some(edit) = edit.filter(|e| !e.files.is_empty()) else {
        report_msg(&ctx, &tr("No rename edits returned by language server"));
        return;
    };
    let utf8 = ctx.utf8;
    let done = Box::new(move |_app, edits, files, failed| finish_rename_summary(&ctx, &new_name, edits, files, failed));
    // SAFETY: the application of the answer
    unsafe { code_edits_apply(app, edit, utf8, Some(done)) };
}

/// The name of the entry, sent to the server; the dialog closed
///
/// # Safety
/// `dialog` is the dialog of the entry.
unsafe fn submit_rename(dialog: *mut gtk4::ffi::GtkWidget, entry: &gtk4::Entry, slot: &RefCell<Option<RenameCtx>>) {
    let text = entry.text();
    let next = strip(text.as_bytes()).to_vec();
    let Some(ctx) = slot.borrow_mut().take_if(|ctx| !next.is_empty() && next != ctx.old_name) else {
        app_dialog_destroy(dialog.cast());
        return;
    };
    app_dialog_destroy(dialog.cast());
    let (app, tab) = (ctx.app, ctx.tab);
    if !tab_alive(app, tab) {
        report_msg(&ctx, &tr("Could not send rename request to language server"));
        return;
    }
    let name = cstring(&next);
    let ctx = Rc::new(RefCell::new(Some(ctx)));
    let answered = ctx.clone();
    let answer = Box::new(move |app, _tab, edit: Option<&LspWorkspaceEdit>| {
        if let Some(ctx) = answered.take() {
            on_rename_edits(app, ctx, next, edit);
        }
    });
    if code_intel_rename(app, tab, ctx.borrow().as_ref().map_or(0, |c| c.line), ctx.borrow().as_ref().map_or(0, |c| c.col),
                         name.as_ptr(), answer) == 0
    {
        if let Some(ctx) = ctx.take() {
            report_msg(&ctx, &tr("Could not send rename request to language server"));
        }
    }
}

/// The dialog asking the new name
///
/// # Safety
/// The context's application and tab are valid or the tab is closed.
unsafe fn show_rename_dialog(ctx: RenameCtx) {
    let app = ctx.app;
    if !tab_alive(app, ctx.tab) || (*app).window.is_null() || app_dialog_is_open((*app).window) != 0 {
        return;
    }
    let dialog = app_dialog_new_empty(tr("Rename Symbol").as_ptr(), (*app).window);
    app_dialog_add_button(dialog.cast(), tr("_Cancel").as_ptr(), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dialog.cast(), tr("_Rename").as_ptr(), RESPONSE_RENAME);
    app_dialog_set_width(dialog.cast(), 420);
    app_dialog_set_default_response(dialog.cast(), RESPONSE_RENAME);

    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    let content: gtk4::Box = from_glib_none(app_dialog_get_content_area(dialog.cast()).cast::<gtk4::ffi::GtkBox>());
    content.append(&area);

    let prompt = printf(&tr("New name for “%s”:"), &[Arg::S(&ctx.old_name)]);
    let lbl = gtk4::Label::new(Some(&String::from_utf8_lossy(&prompt)));
    lbl.set_xalign(0.0);
    area.append(&lbl);

    let entry = gtk4::Entry::new();
    entry.set_text(&String::from_utf8_lossy(&ctx.old_name));
    entry.select_region(0, -1);
    let slot = Rc::new(RefCell::new(Some(ctx)));
    entry.connect_activate(glib::clone!(#[strong] slot, move |entry| {
        // SAFETY: the entry lives in the dialog
        unsafe { submit_rename(dialog, entry, &slot) };
    }));
    area.append(&entry);

    let widget: gtk4::Widget = from_glib_none(dialog);
    widget.connect_local("response", false, glib::clone!(#[weak] entry, #[upgrade_or] None, move |args| {
        let response = args.get(1).and_then(|v| v.get::<c_int>().ok()).unwrap_or(0);
        // SAFETY: the dialog emitting the signal, with its entry
        unsafe {
            if response == RESPONSE_RENAME {
                submit_rename(dialog, &entry, &slot);
            } else {
                app_dialog_destroy(dialog.cast());
            }
        }
        None
    }));
    app_dialog_present(dialog.cast());
    entry.grab_focus();
}

/// The answer to prepareRename: the dialog, with the server's name of the
/// symbol when it gave one
fn on_prepare_done(tab: *mut EditorTab, mut ctx: RenameCtx, p: PrepareRenameAnswer) {
    if !p.ok {
        report_msg(&ctx, &tr("Cannot rename the symbol at the cursor"));
        return;
    }
    // SAFETY: the context's application and tab
    unsafe {
        if let Some(placeholder) = p.placeholder.filter(|s| !s.is_empty()) {
            ctx.old_name = placeholder.to_bytes().to_vec();
        } else if p.start_line >= 0 && p.start_line == p.end_line && p.end_col > p.start_col && tab_alive(ctx.app, tab) {
            let line = code_edits_line(&from_glib_none((*tab).buffer), p.start_line);
            let line = line.as_bytes();
            if p.end_col as usize <= line.len() {
                ctx.old_name = line[p.start_col as usize..p.end_col as usize].to_vec();
            }
        }
        show_rename_dialog(ctx);
    }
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
    let tell = |text: &str| {
        if let Some(message) = message {
            message(tab, tr(text).as_ptr());
        }
    };
    if code_nav_is_code(tab) == 0 {
        tell("No code navigation for this file type");
        return;
    }
    if code_intel_supports_rename(app, tab) == 0 {
        tell("Rename requires a running language server");
        return;
    }

    let buffer: gtk4::TextBuffer = from_glib_none((*tab).buffer);
    let cur = buffer.iter_at_mark(&buffer.get_insert());
    let line = cur.line();
    let col = cur.line_index();

    let line_str = code_edits_line(&buffer, line);
    let lang = code_lang_from_name(cstr((*tab).path).unwrap_or_default());
    let word = code_word_at(line_str.as_bytes(), col, lang).map(|(ws, we)| line_str.as_bytes()[ws as usize..we as usize].to_vec());
    let Some(word) = word.filter(|w| !w.is_empty()) else {
        tell("No symbol at the cursor");
        return;
    };

    let ctx = RenameCtx { app, tab, message, line, col, old_name: word, utf8: code_intel_utf8_positions(app, tab) != 0 };
    // The context comes back if the request cannot be sent
    let slot = Rc::new(RefCell::new(Some(ctx)));
    let answered = slot.clone();
    let answer = Box::new(move |_app, tab, p: PrepareRenameAnswer| {
        if let Some(ctx) = answered.take() {
            on_prepare_done(tab, ctx, p);
        }
    });
    if code_intel_prepare_rename(app, tab, line, col, answer) == 0 {
        if let Some(ctx) = slot.take() {
            show_rename_dialog(ctx);
        }
    }
}
