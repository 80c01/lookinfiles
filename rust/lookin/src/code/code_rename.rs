//! Multi-file symbol rename via LSP textDocument/prepareRename and
//! textDocument/rename (code/code_rename.rs, docs/code-nav.md): an
//! AppDialog asks the new name, the workspace edit is applied to the open
//! tabs and the files (code_edits.rs), a summary is shown.

#![forbid(unsafe_code)]

use crate::code::code_edits::{code_edits_apply, code_edits_line};
use crate::code::code_intel::{
    code_intel_prepare_rename, code_intel_rename, code_intel_supports_rename, code_intel_utf8_positions,
    PrepareRenameAnswer,
};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspWorkspaceEdit;
use crate::core::app_events::{emit, notice, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorTab};
use crate::editor::editor_defs::{app_window, tab_alive, tab_buffer, tab_path};
use crate::gettext::{ntr, tr};
use crate::glib::{cstring, printf, strip, Arg};
use crate::widgets::dialog::{is_open, AppDialog, APP_RESPONSE_CANCEL};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;
use std::rc::Weak;

const RESPONSE_RENAME: c_int = 1;

struct RenameCtx {
    app: App,
    tab: Weak<EditorTab>,
    message: CodeNavMessageFunc,
    line: c_int,
    col: c_int, // byte index
    old_name: Vec<u8>,
    utf8: bool,
}

/// Say msg to tab through message, when the tab is still open
fn say(app: App, tab: &Tab, message: CodeNavMessageFunc, msg: &CStr) {
    if let Some(message) = message {
        if tab_alive(app, tab) {
            message(tab, msg);
        }
    }
}

fn report_msg(ctx: &RenameCtx, msg: &CStr) {
    if let Some(tab) = ctx.tab.upgrade() {
        say(ctx.app, &tab, ctx.message, msg);
    }
}

/// After the edits: the summary
fn finish_rename_summary(ctx: &RenameCtx, new_name: &[u8], total_edits: c_uint, total_files: c_uint, failed: c_uint) {
    let e_str = printf(&ntr("%u edit", "%u edits", total_edits as u64), &[Arg::U(total_edits)]);
    let f_str = printf(&ntr("%u file", "%u files", total_files as u64), &[Arg::U(total_files)]);
    let (old, new, e_str, f_str) = (cstring(&ctx.old_name), cstring(new_name), cstring(&e_str), cstring(&f_str));
    let summary = if failed > 0 {
        let args = [
            Arg::S(old.to_bytes()),
            Arg::S(new.to_bytes()),
            Arg::S(e_str.to_bytes()),
            Arg::S(f_str.to_bytes()),
            Arg::U(failed),
        ];
        cstring(&printf(&tr("Renamed “%1$s” to “%2$s” (%3$s in %4$s; %5$u failed)"), &args))
    } else {
        let args = [Arg::S(old.to_bytes()), Arg::S(new.to_bytes()), Arg::S(e_str.to_bytes()), Arg::S(f_str.to_bytes())];
        cstring(&printf(&tr("Renamed “%1$s” to “%2$s” (%3$s in %4$s)"), &args))
    };
    notice(ctx.app, Some(summary.to_bytes()), false);
    report_msg(ctx, &summary);
    emit(ctx.app, APP_EVENT_FILES_CHANGED);
    emit(ctx.app, APP_EVENT_STATUS_CHANGED);
}

/// The edit of the server: applied, then the summary
fn on_rename_edits(app: App, ctx: RenameCtx, new_name: Vec<u8>, edit: Option<&LspWorkspaceEdit>) {
    let Some(edit) = edit.filter(|e| !e.files.is_empty()) else {
        report_msg(&ctx, &tr("No rename edits returned by language server"));
        return;
    };
    let utf8 = ctx.utf8;
    let done = Box::new(move |_app, edits, files, failed| finish_rename_summary(&ctx, &new_name, edits, files, failed));
    code_edits_apply(app, edit, utf8, Some(done));
}

/// The name of the entry, sent to the server; the dialog closed
fn submit_rename(dialog: &AppDialog, entry: &gtk4::Entry, slot: &RefCell<Option<RenameCtx>>) {
    let text = entry.text();
    let next = strip(text.as_bytes()).to_vec();
    let Some(ctx) = slot.borrow_mut().take_if(|ctx| !next.is_empty() && next != ctx.old_name) else {
        dialog.destroy();
        return;
    };
    dialog.destroy();
    let app = ctx.app;
    let Some(tab) = ctx.tab.upgrade().filter(|t| tab_alive(app, t)) else {
        report_msg(&ctx, &tr("Could not send rename request to language server"));
        return;
    };
    let name = cstring(&next);
    let ctx = Rc::new(RefCell::new(Some(ctx)));
    let answered = ctx.clone();
    let answer = Box::new(move |app, _tab: &Tab, edit: Option<&LspWorkspaceEdit>| {
        if let Some(ctx) = answered.take() {
            on_rename_edits(app, ctx, next, edit);
        }
    });
    if !code_intel_rename(
        app,
        &tab,
        ctx.borrow().as_ref().map_or(0, |c| c.line),
        ctx.borrow().as_ref().map_or(0, |c| c.col),
        name.as_bytes(),
        answer,
    ) {
        if let Some(ctx) = ctx.take() {
            report_msg(&ctx, &tr("Could not send rename request to language server"));
        }
    }
}

/// The dialog asking the new name
fn show_rename_dialog(ctx: RenameCtx) {
    let app = ctx.app;
    let Some(window) = app_window(app) else { return };
    if !ctx.tab.upgrade().is_some_and(|t| tab_alive(app, &t)) || is_open(&window) {
        return;
    }
    let dialog = AppDialog::new(Some(&tr("Rename Symbol").to_string_lossy()), Some(&window));
    dialog.add_button(&tr("_Cancel").to_string_lossy(), APP_RESPONSE_CANCEL);
    dialog.add_button(&tr("_Rename").to_string_lossy(), RESPONSE_RENAME);
    dialog.set_width(420);
    dialog.set_default_response(RESPONSE_RENAME);

    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    dialog.content_area().append(&area);

    let prompt = printf(&tr("New name for “%s”:"), &[Arg::S(&ctx.old_name)]);
    let lbl = gtk4::Label::new(Some(&String::from_utf8_lossy(&prompt)));
    lbl.set_xalign(0.0);
    area.append(&lbl);

    let entry = gtk4::Entry::new();
    entry.set_text(&String::from_utf8_lossy(&ctx.old_name));
    entry.select_region(0, -1);
    let slot = Rc::new(RefCell::new(Some(ctx)));
    entry.connect_activate(glib::clone!(
        #[strong]
        slot,
        #[weak]
        dialog,
        move |entry| {
            submit_rename(&dialog, entry, &slot);
        }
    ));
    area.append(&entry);

    dialog.connect_response(glib::clone!(
        #[weak]
        entry,
        move |dialog, response| {
            if response == RESPONSE_RENAME {
                submit_rename(dialog, &entry, &slot);
            } else {
                dialog.destroy();
            }
        }
    ));
    dialog.present();
    entry.grab_focus();
}

/// The answer to prepareRename: the dialog, with the server's name of the
/// symbol when it gave one
fn on_prepare_done(tab: &Tab, mut ctx: RenameCtx, p: PrepareRenameAnswer) {
    if !p.ok {
        report_msg(&ctx, &tr("Cannot rename the symbol at the cursor"));
        return;
    }
    if let Some(placeholder) = p.placeholder.filter(|s| !s.is_empty()) {
        ctx.old_name = placeholder.to_bytes().to_vec();
    } else if p.start_line >= 0 && p.start_line == p.end_line && p.end_col > p.start_col && tab_alive(ctx.app, tab) {
        if let Some(buffer) = tab_buffer(tab) {
            let line = code_edits_line(&buffer, p.start_line);
            let line = line.as_bytes();
            if p.end_col as usize <= line.len() {
                ctx.old_name = line[p.start_col as usize..p.end_col as usize].to_vec();
            }
        }
    }
    show_rename_dialog(ctx);
}

/// Start renaming the symbol under the cursor of tab. Requires a running
/// language server that supports rename; message may be NULL.
pub fn code_rename_start(app: App, tab: &Tab, message: CodeNavMessageFunc) {
    let Some(buffer) = tab_buffer(tab) else { return };
    let tell = |text: &CStr| {
        if let Some(message) = message {
            message(tab, text);
        }
    };
    if !code_nav_is_code(tab) {
        tell(&tr("No code navigation for this file type"));
        return;
    }
    if !code_intel_supports_rename(app, tab) {
        tell(&tr("Rename requires a running language server"));
        return;
    }

    let cur = buffer.iter_at_mark(&buffer.get_insert());
    let line = cur.line();
    let col = cur.line_index();

    let line_str = code_edits_line(&buffer, line);
    let lang = code_lang_from_name(&tab_path(tab).unwrap_or_default());
    let word = code_word_at(line_str.as_bytes(), col, lang)
        .map(|(ws, we)| line_str.as_bytes()[ws as usize..we as usize].to_vec());
    let Some(word) = word.filter(|w| !w.is_empty()) else {
        tell(&tr("No symbol at the cursor"));
        return;
    };

    let ctx = RenameCtx {
        app,
        tab: Rc::downgrade(tab),
        message,
        line,
        col,
        old_name: word,
        utf8: code_intel_utf8_positions(app, tab),
    };
    // The context comes back if the request cannot be sent
    let slot = Rc::new(RefCell::new(Some(ctx)));
    let answered = slot.clone();
    let answer = Box::new(move |_app, tab: &Tab, p: PrepareRenameAnswer| {
        if let Some(ctx) = answered.take() {
            on_prepare_done(tab, ctx, p);
        }
    });
    if !code_intel_prepare_rename(app, tab, line, col, answer) {
        if let Some(ctx) = slot.take() {
            show_rename_dialog(ctx);
        }
    }
}
