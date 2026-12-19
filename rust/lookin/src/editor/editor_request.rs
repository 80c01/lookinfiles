//! Files opened in an editor tab at the request of modules that do not
//! depend on the editor, through the event bus (editor/editor_request.rs,
//! APP_EVENT_EDIT_PATH).

use crate::core::app_events::notice;
use crate::core::app_types::AppData;
use crate::editor::editor::editor_goto;
use crate::gettext::tr;
use crate::glib::{basename, printf_strs, take};

/// APP_EVENT_EDIT_PATH: open app->edit_request_path (taken) in an editor
/// tab, or switch to its tab; a notice when it cannot be edited (app NULL
/// or the application's data)
pub extern "C" fn editor_edit_requested(app: *mut AppData) {
    // SAFETY: NULL or the application's data, its request path NULL or a
    // string of g_malloc() taken over
    let path = unsafe {
        let Some(a) = app.as_mut() else { return };
        take(std::mem::replace(&mut a.edit_request_path, std::ptr::null_mut()))
    };
    let Some(path) = path else { return };
    if editor_goto(app, &path, 0, 0).is_null() {
        let msg = printf_strs(&tr("Cannot edit “%s”"), &[basename(&path)]);
        notice(app, Some(&msg), false);
    }
}
