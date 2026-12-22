//! Files opened in an editor tab at the request of modules that do not
//! depend on the editor, through the event bus (editor/editor_request.rs,
//! APP_EVENT_EDIT_PATH).

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::app_events::notice;
use crate::editor::editor::editor_goto;
use crate::gettext::tr;
use crate::glib::{basename, printf_strs};

/// APP_EVENT_EDIT_PATH: open app->edit_request_path (taken) in an editor
/// tab, or switch to its tab; a notice when it cannot be edited
pub fn editor_edit_requested(app: App) {
    let path = app.edit_request_path.take();
    let Some(path) = path else { return };
    if editor_goto(app, &path, 0, 0).is_null() {
        let msg = printf_strs(&tr("Cannot edit “%s”"), &[basename(&path)]);
        notice(app, Some(&msg), false);
    }
}
