//! Files opened in an editor tab at the request of modules that do not
//! depend on the editor, through the event bus (editor/editor_request.rs,
//! AppEvent::EditPath).

#![forbid(unsafe_code)]

use crate::core::app_events::notice;
use crate::core::app_types::App;
use crate::editor::editor::editor_goto;
use crate::gettext::tr;
use crate::glib::{basename, printf_strs};

/// AppEvent::EditPath: open app.requests.edit_path (taken) in an editor
/// tab, or switch to its tab; a notice when it cannot be edited
pub fn editor_edit_requested(app: App) {
    let path = app.requests.edit_path.take();
    let Some(path) = path else { return };
    if editor_goto(app, &path, 0, 0).is_none() {
        let msg = printf_strs(&tr("Cannot edit “%s”"), &[basename(&path)]);
        notice(app, Some(&msg), false);
    }
}
