//! Workspace bookmarks (see workspace/session_bookmark.rs): the current
//! workspace saved under a name in the bookmarks, opened again in a new
//! workspace with a click.

#![forbid(unsafe_code)]

use crate::core::app_slots::Slot;
use crate::core::app_types::App;
use crate::explorer::bookmark_dialog::bookmark_message;
use crate::explorer::bookmarks::{bookmarks_add_session, bookmarks_loaded};
use crate::gettext::tr;
use crate::glib::{self as g, basename, strip};
use crate::widgets::dialog::AppDialog;
use crate::workspace::session::{session_open_workspace, session_save_workspace, WorkspaceError};
use crate::workspace::session_store::{
    session_snapshot_new_id, session_snapshot_path, session_target_id, session_target_make,
};
use gtk4::prelude::*;
use gtk4::ResponseType;

/// Name of the bookmark to create; None when cancelled
fn ask_name(window: &Slot<gtk4::Window>, initial: &str) -> Option<String> {
    let dlg = AppDialog::new(Some(&tr("Save Workspace as Bookmark")), window.get().as_ref());
    dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
    let ok = dlg.add_button(&tr("_Save"), ResponseType::Ok);
    ok.add_css_class("suggested-action");
    dlg.set_default_response(ResponseType::Ok);
    dlg.set_width(480);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);

    let label = gtk4::Label::new(Some(&tr("Name")));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    bx.append(&label);
    let entry = gtk4::Entry::new();
    entry.set_text(initial);
    entry.set_activates_default(true);
    bx.append(&entry);
    let hint = gtk4::Label::new(Some(&tr(
        "Keeps this workspace's folder, open editor tabs and panels. Opening the bookmark restores them in a new workspace.",
    )));
    hint.set_wrap(true);
    hint.set_max_width_chars(60);
    hint.set_xalign(0.0);
    hint.add_css_class("dim-label");
    bx.append(&hint);

    let name = (dlg.run(Some(&entry)) == ResponseType::Ok).then(|| {
        let text = entry.text();
        let name = String::from_utf8_lossy(strip(text.as_bytes())).into_owned();
        if name.is_empty() {
            initial.to_string()
        } else {
            name
        }
    });
    dlg.destroy();
    name
}

/// Ask for a name, save the current workspace and add the bookmark
pub fn session_bookmark_save(app: App) {
    if !bookmarks_loaded(app) {
        return;
    }
    let ws = app.requests.session_save.get().clamp(0, (app.workspaces.count.get() - 1).max(0));
    // The current workspace keeps its folder in app.explorer.base_dir until it is left
    let dir = if ws == app.workspaces.current.get() {
        app.explorer.base_dir.get()
    } else {
        app.workspaces.layouts[ws as usize].base_dir.get()
    }
    .unwrap_or_default();
    if dir.is_empty() {
        bookmark_message(
            &app.frame.window,
            &tr("Save Workspace"),
            &tr("This workspace has no folder to save."),
            &tr("_Close"),
            None,
        );
        return;
    }
    let initial = String::from_utf8_lossy(basename(&dir)).into_owned();
    let Some(name) = ask_name(&app.frame.window, &initial) else { return };

    let id = session_snapshot_new_id();
    let result = match (session_snapshot_path(&id), session_target_make(&id)) {
        (Some(path), Some(target)) => session_save_workspace(app, ws, &path).map(|()| target),
        _ => Err(WorkspaceError::Unknown),
    };
    match result {
        Ok(target) => bookmarks_add_session(app, name.as_bytes(), &target),
        Err(e) => {
            let reason = e.to_string();
            let msg = g::printf_strs(&tr("Could not save the workspace:\n%s"), &[reason.as_bytes()]);
            bookmark_message(
                &app.frame.window,
                &tr("Save Workspace"),
                &String::from_utf8_lossy(&msg),
                &tr("_Close"),
                None,
            );
        }
    }
}

/// Open the workspace of app.requests.session_open in a new workspace (the
/// target is taken); a message says why when it cannot be opened
pub fn session_bookmark_open(app: App) {
    let target = app.requests.session_open.take();
    let path = target.as_deref().and_then(session_target_id).and_then(session_snapshot_path);
    let result = path.map_or(Err(WorkspaceError::Unknown), |p| session_open_workspace(app, &p));
    if let Err(e) = result {
        let reason = e.to_string();
        let msg = g::printf_strs(&tr("Could not open this workspace:\n%s"), &[reason.as_bytes()]);
        bookmark_message(&app.frame.window, &tr("Open Workspace"), &String::from_utf8_lossy(&msg), &tr("_Close"), None);
    }
}
