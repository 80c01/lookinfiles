//! Files opened in an editor tab at the request of modules that do not
//! depend on the editor, through the event bus (src/editor/editor_request.h,
//! APP_EVENT_EDIT_PATH).

use crate::editor::editor::editor_open_at;
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::tr;
use gtk4::glib::ffi as glib;
use std::ptr::null_mut;

/// APP_EVENT_EDIT_PATH: open app->edit_request_path (taken) in an editor
/// tab, or switch to its tab; a notice when it cannot be edited
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn editor_edit_requested(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let path = std::mem::replace(&mut (*app).edit_request_path, null_mut());
    if path.is_null() {
        return;
    }
    if editor_open_at(app, path, 0, 0).is_null() {
        let name = glib::g_path_get_basename(path);
        let msg = glib::g_strdup_printf(tr("Cannot edit “%s”").as_ptr(), name);
        app_notice(app, msg, 0);
        glib::g_free(msg.cast());
        glib::g_free(name.cast());
    }
    glib::g_free(path.cast());
}
