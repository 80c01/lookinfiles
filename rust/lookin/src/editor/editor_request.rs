//! Files opened in an editor tab at the request of modules that do not
//! depend on the editor, through the event bus (editor/editor_request.rs,
//! APP_EVENT_EDIT_PATH).

use crate::editor::editor::editor_open_at;
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::glib::{basename, cstring, printf_strs, take};
use std::ptr::null_mut;

/// APP_EVENT_EDIT_PATH: open app->edit_request_path (taken) in an editor
/// tab, or switch to its tab; a notice when it cannot be edited
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_edit_requested(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(path) = take(std::mem::replace(&mut (*app).edit_request_path, null_mut())) else { return };
    if editor_open_at(app, cstring(&path).as_ptr(), 0, 0).is_null() {
        let msg = printf_strs(&tr("Cannot edit “%s”"), &[basename(&path)]);
        app_notice(app, cstring(&msg).as_ptr(), 0);
    }
}
