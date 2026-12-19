//! Workspace bookmarks (see workspace/session_bookmark.rs): the current
//! workspace saved under a name in the bookmarks, opened again in a new
//! workspace with a click.
//!
//! Written on the C API of GTK, as the C was.

use crate::workspace::session::{session_open_workspace, session_save_workspace};
use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::bookmark_message;
use crate::explorer::bookmarks::{bookmarks_add_session, bookmarks_loaded};
use crate::gettext::{tr, tr_static};
use crate::glib::FALSE;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_new_empty,
                             app_dialog_run, app_dialog_set_default_response, app_dialog_set_width};
use crate::workspace::session_store::{session_snapshot_new_id, session_snapshot_path, session_target_id,
                                      session_target_make};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use std::ffi::c_char;
use std::ptr::null_mut;

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The text of a C string ("" for NULL)
unsafe fn c_text(s: *const c_char) -> String {
    String::from_utf8_lossy(crate::glib::cstr(s).unwrap_or_default()).into_owned()
}

/// Name of the bookmark to create; NULL when cancelled (caller frees)
unsafe fn ask_name(app: *mut AppData, initial: *const c_char) -> *mut c_char {
    let dlg = app_dialog_new_empty(tr_static("Save Workspace as Bookmark"), (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    let ok = app_dialog_add_button(dlg.cast(), tr_static("_Save"), APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok, c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 480);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);

    let label = gtk::gtk_label_new(tr_static("Name"));
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);
    let entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text(entry.cast(), initial);
    gtk::gtk_entry_set_activates_default(entry.cast(), 1);
    gtk::gtk_box_append(bx.cast(), entry);
    let hint = gtk::gtk_label_new(tr_static("Keeps this workspace's folder, open editor tabs and panels. Opening the bookmark restores them in a new workspace."));
    gtk::gtk_label_set_wrap(hint.cast(), 1);
    gtk::gtk_label_set_max_width_chars(hint.cast(), 60);
    gtk::gtk_label_set_xalign(hint.cast(), 0.0);
    gtk::gtk_widget_add_css_class(hint, c"dim-label".as_ptr());
    gtk::gtk_box_append(bx.cast(), hint);

    let mut name: *mut c_char = null_mut();
    if app_dialog_run(dlg.cast(), entry) == APP_RESPONSE_OK {
        // g_strstrip() (a macro) of a copy
        name = gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(gtk::gtk_editable_get_text(entry.cast()))));
        if *name == 0 {
            gffi::g_free(name.cast());
            name = gffi::g_strdup(initial);
        }
    }
    app_dialog_destroy(dlg.cast());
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
    let ws = a.session_save_ws.clamp(0, (a.num_workspaces - 1).max(0));
    // The current workspace keeps its folder in app->base_dir until it is left
    let dir = if ws == a.current_ws { a.base_dir } else { (&a.workspaces)[ws as usize].base_dir };
    if dir.is_null() || *dir == 0 {
        bookmark_message(app, &tr_text("Save Workspace"), &tr_text("This workspace has no folder to save."),
                         &tr_text("_Close"), None);
        return;
    }
    let initial = gffi::g_path_get_basename(dir);
    let name = ask_name(app, initial);
    gffi::g_free(initial.cast());
    if name.is_null() {
        return;
    }

    let id = session_snapshot_new_id();
    let path = session_snapshot_path(&id);
    let target = session_target_make(&id).map(|t| crate::glib::cstring(&t));
    let mut err: *mut gffi::GError = null_mut();
    let saved = match (&path, &target) {
        (Some(path), Some(target)) if session_save_workspace(app, ws, path.as_ptr(), &mut err) != FALSE => Some(target),
        _ => None,
    };
    if let Some(target) = saved {
        bookmarks_add_session(app, crate::glib::cstr(name).unwrap_or_default(), target.as_bytes());
    } else {
        let format = tr("Could not save the workspace:\n%s");
        let msg = gffi::g_strdup_printf(format.as_ptr(), if err.is_null() { tr_static("unknown error") } else { (*err).message });
        bookmark_message(app, &tr_text("Save Workspace"), &c_text(msg), &tr_text("_Close"), None);
        gffi::g_free(msg.cast());
    }
    if !err.is_null() {
        gffi::g_error_free(err);
    }
    gffi::g_free(name.cast());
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
    let target = (*app).session_open_target;
    (*app).session_open_target = null_mut();
    let path = crate::glib::cstr(target).and_then(session_target_id).and_then(session_snapshot_path);
    let mut err: *mut gffi::GError = null_mut();
    if path.as_ref().is_none_or(|p| session_open_workspace(app, p.as_ptr(), &mut err) == FALSE) {
        let format = tr("Could not open this workspace:\n%s");
        let msg = gffi::g_strdup_printf(format.as_ptr(), if err.is_null() { tr_static("unknown error") } else { (*err).message });
        bookmark_message(app, &tr_text("Open Workspace"), &c_text(msg), &tr_text("_Close"), None);
        gffi::g_free(msg.cast());
    }
    if !err.is_null() {
        gffi::g_error_free(err);
    }
    gffi::g_free(target.cast());
}
