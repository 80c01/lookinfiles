//! Workspace bookmarks (see workspace/session_bookmark.rs): the current
//! workspace saved under a name in the bookmarks, opened again in a new
//! workspace with a click.

use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::bookmark_message;
use crate::explorer::bookmarks::{bookmarks_add_session, bookmarks_loaded};
use crate::gettext::tr;
use crate::glib::{self as g, basename, strip};
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::workspace::session::{session_open_workspace, session_save_workspace};
use crate::workspace::session_store::{session_snapshot_new_id, session_snapshot_path, session_target_id,
                                      session_target_make};
use gtk4::glib;
use gtk4::prelude::*;

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    // SAFETY: the application (step 6); its window NULL or a live window
    let w: Option<gtk4::Widget> = unsafe { glib::translate::from_glib_none((*app).window.cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

/// Name of the bookmark to create; None when cancelled
fn ask_name(app: *mut AppData, initial: &str) -> Option<String> {
    let dlg = AppDialog::new(Some(&tr_text("Save Workspace as Bookmark")), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = dlg.add_button(&tr_text("_Save"), APP_RESPONSE_OK);
    ok.add_css_class("suggested-action");
    dlg.set_default_response(APP_RESPONSE_OK);
    dlg.set_width(480);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);

    let label = gtk4::Label::new(Some(&tr_text("Name")));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    bx.append(&label);
    let entry = gtk4::Entry::new();
    entry.set_text(initial);
    entry.set_activates_default(true);
    bx.append(&entry);
    let hint = gtk4::Label::new(Some(&tr_text(
        "Keeps this workspace's folder, open editor tabs and panels. Opening the bookmark restores them in a new workspace.",
    )));
    hint.set_wrap(true);
    hint.set_max_width_chars(60);
    hint.set_xalign(0.0);
    hint.add_css_class("dim-label");
    bx.append(&hint);

    let name = (dlg.run(Some(&entry)) == APP_RESPONSE_OK).then(|| {
        let text = entry.text();
        let name = String::from_utf8_lossy(strip(text.as_bytes())).into_owned();
        if name.is_empty() { initial.to_string() } else { name }
    });
    dlg.destroy();
    name
}

/// Ask for a name, save the current workspace and add the bookmark
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn session_bookmark_save(app: *mut AppData) {
    if !bookmarks_loaded(app) {
        return;
    }
    let a = &*app;
    let ws = a.session_save_ws.get().clamp(0, (a.num_workspaces.get() - 1).max(0));
    // The current workspace keeps its folder in app->base_dir until it is left
    let dir = g::cstr(if ws == a.current_ws.get() { a.base_dir } else { a.workspaces[ws as usize].base_dir }).unwrap_or_default();
    if dir.is_empty() {
        bookmark_message(app, &tr_text("Save Workspace"), &tr_text("This workspace has no folder to save."),
                         &tr_text("_Close"), None);
        return;
    }
    let initial = String::from_utf8_lossy(basename(dir)).into_owned();
    let Some(name) = ask_name(app, &initial) else { return };

    let id = session_snapshot_new_id();
    let result = match (session_snapshot_path(&id), session_target_make(&id)) {
        (Some(path), Some(target)) => session_save_workspace(app, ws, &path).map(|()| target),
        _ => Err(None),
    };
    match result {
        Ok(target) => bookmarks_add_session(app, name.as_bytes(), &target),
        Err(e) => {
            let reason = e.map_or_else(|| tr_text("unknown error"), |e| e.message().to_string());
            let msg = g::printf_strs(&tr("Could not save the workspace:\n%s"), &[reason.as_bytes()]);
            bookmark_message(app, &tr_text("Save Workspace"), &String::from_utf8_lossy(&msg), &tr_text("_Close"), None);
        }
    }
}

/// Open the workspace of app->session_open_target in a new workspace (the
/// target is taken); a message says why when it cannot be opened
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn session_bookmark_open(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let target = g::take(std::mem::replace(&mut (*app).session_open_target, std::ptr::null_mut()));
    let path = target.as_deref().and_then(session_target_id).and_then(session_snapshot_path);
    let result = path.map_or(Err(None), |p| session_open_workspace(app, &p));
    if let Err(e) = result {
        let reason = e.map_or_else(|| tr_text("unknown error"), |e| e.message().to_string());
        let msg = g::printf_strs(&tr("Could not open this workspace:\n%s"), &[reason.as_bytes()]);
        bookmark_message(app, &tr_text("Open Workspace"), &String::from_utf8_lossy(&msg), &tr_text("_Close"), None);
    }
}
