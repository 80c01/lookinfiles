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
use crate::code::code_nav::CodeNavMessageFunc;
use crate::code::code_symbol::{code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspWorkspaceEdit;
use crate::core::app_events::AppEvent;
use crate::core::app_events::{emit, notice};
use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorTab};
use crate::editor::editor_defs::app_window;
use crate::gettext::{ntr, tr};
use crate::glib::{printf, strip, Arg};
use crate::widgets::dialog::{is_open, AppDialog};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::RefCell;
use std::rc::Rc;
use std::rc::Weak;

const RESPONSE_RENAME: ResponseType = ResponseType::Other(1);

struct RenameCtx {
    app: App,
    tab: Weak<EditorTab>,
    message: CodeNavMessageFunc,
    line: i32,
    col: i32, // byte index
    old_name: Vec<u8>,
    utf8: bool,
}

/// Say msg to tab through message, when the tab is still open
fn say(app: App, tab: &Tab, message: CodeNavMessageFunc, msg: &str) {
    if let Some(message) = message {
        if app.editors.tab_alive(tab) {
            message(tab, msg);
        }
    }
}

impl RenameCtx {
    fn report(&self, msg: &str) {
        if let Some(tab) = self.tab.upgrade() {
            say(self.app, &tab, self.message, msg);
        }
    }

    /// After the edits: the summary
    fn finish_summary(&self, new_name: &[u8], total_edits: u32, total_files: u32, failed: u32) {
        let e_str = printf(&ntr("%u edit", "%u edits", total_edits as u64), &[Arg::U(total_edits)]);
        let f_str = printf(&ntr("%u file", "%u files", total_files as u64), &[Arg::U(total_files)]);
        let (old, new) = (&self.old_name, new_name);
        let summary = if failed > 0 {
            let args = [Arg::S(old), Arg::S(new), Arg::S(&e_str), Arg::S(&f_str), Arg::U(failed)];
            crate::glib::lossy(&printf(&tr("Renamed “%1$s” to “%2$s” (%3$s in %4$s; %5$u failed)"), &args))
        } else {
            let args = [Arg::S(old), Arg::S(new), Arg::S(&e_str), Arg::S(&f_str)];
            crate::glib::lossy(&printf(&tr("Renamed “%1$s” to “%2$s” (%3$s in %4$s)"), &args))
        };
        notice(self.app, Some(summary.as_bytes()), false);
        self.report(&summary);
        emit(self.app, AppEvent::FilesChanged);
        emit(self.app, AppEvent::StatusChanged);
    }
}

/// The edit of the server: applied, then the summary
fn on_rename_edits(app: App, ctx: RenameCtx, new_name: Vec<u8>, edit: Option<&LspWorkspaceEdit>) {
    let Some(edit) = edit.filter(|e| !e.files.is_empty()) else {
        ctx.report(&tr("No rename edits returned by language server"));
        return;
    };
    let utf8 = ctx.utf8;
    let done = Box::new(move |_app, edits, files, failed| ctx.finish_summary(&new_name, edits, files, failed));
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
    let Some(tab) = ctx.tab.upgrade().filter(|t| app.editors.tab_alive(t)) else {
        ctx.report(&tr("Could not send rename request to language server"));
        return;
    };
    let name = next.clone();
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
        &name,
        answer,
    ) {
        if let Some(ctx) = ctx.take() {
            ctx.report(&tr("Could not send rename request to language server"));
        }
    }
}

impl RenameCtx {
    /// The dialog asking the new name
    fn show_dialog(self) {
        let app = self.app;
        let Some(window) = app_window(app) else { return };
        if !self.tab.upgrade().is_some_and(|t| app.editors.tab_alive(&t)) || is_open(&window) {
            return;
        }
        let dialog = AppDialog::new(Some(&tr("Rename Symbol")), Some(&window));
        dialog.add_button(&tr("_Cancel"), ResponseType::Cancel);
        dialog.add_button(&tr("_Rename"), RESPONSE_RENAME);
        dialog.set_width(420);
        dialog.set_default_response(RESPONSE_RENAME);

        let area = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        area.set_margin_top(14);
        area.set_margin_bottom(14);
        area.set_margin_start(16);
        area.set_margin_end(16);
        dialog.content_area().append(&area);

        let prompt = printf(&tr("New name for “%s”:"), &[Arg::S(&self.old_name)]);
        let lbl = gtk4::Label::new(Some(&String::from_utf8_lossy(&prompt)));
        lbl.set_xalign(0.0);
        area.append(&lbl);

        let entry = gtk4::Entry::new();
        entry.set_text(&String::from_utf8_lossy(&self.old_name));
        entry.select_region(0, -1);
        let slot = Rc::new(RefCell::new(Some(self)));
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
}

/// The answer to prepareRename: the dialog, with the server's name of the
/// symbol when it gave one
fn on_prepare_done(tab: &Tab, mut ctx: RenameCtx, p: PrepareRenameAnswer) {
    if !p.ok {
        ctx.report(&tr("Cannot rename the symbol at the cursor"));
        return;
    }
    if let Some(placeholder) = p.placeholder.filter(|s| !s.is_empty()) {
        ctx.old_name = placeholder.as_bytes().to_vec();
    } else if p.start_line >= 0
        && p.start_line == p.end_line
        && p.end_col > p.start_col
        && ctx.app.editors.tab_alive(tab)
    {
        if let Some(buffer) = tab.buffer() {
            let line = code_edits_line(&buffer, p.start_line);
            let line = line.as_bytes();
            if p.end_col as usize <= line.len() {
                ctx.old_name = line[p.start_col as usize..p.end_col as usize].to_vec();
            }
        }
    }
    ctx.show_dialog();
}

/// Start renaming the symbol under the cursor of tab. Requires a running
/// language server that supports rename; message may be NULL.
pub fn code_rename_start(app: App, tab: &Tab, message: CodeNavMessageFunc) {
    let Some(buffer) = tab.buffer() else { return };
    let tell = |text: &str| {
        if let Some(message) = message {
            message(tab, text);
        }
    };
    if !tab.code_nav_is_code() {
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
    let lang = code_lang_from_name(&tab.path().unwrap_or_default());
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
            ctx.show_dialog();
        }
    }
}
