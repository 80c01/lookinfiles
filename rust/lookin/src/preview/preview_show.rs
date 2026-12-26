//! Preview of a file or a folder that is not the explorer's selection (a
//! Deep Search result), as a selected row is previewed
//! (preview/preview_show.rs): the explorer keeps its selection, which
//! comes back in the preview when the explorer gets the focus again. The
//! page in front of the preview notebook does not change.

#![forbid(unsafe_code)]

use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::App;
use crate::core::vfs::vfs_file_test;
use crate::explorer::fs_watch::watch_file;
use crate::glib::{basename, FALSE};
use crate::preview::dir_preview::dir_preview_show;
use crate::preview::preview_media::preview_media_leave_players;
use crate::preview::preview_state::{
    self, preview_state_set_from_editor, preview_state_set_raw, preview_state_set_zoom,
};
use crate::preview::preview_sync::preview_sync_goto_line;
use crate::preview::viewer::viewer_show_preview_page;
use crate::preview::viewer_text::load_file_content;
use std::ffi::c_int;

/// Preview path; a text file opens on its line line (0-based, -1: at the
/// top)
pub fn preview_show_path(app: App, path: &[u8], line: c_int) {
    if !app.buffer.is_set() {
        return;
    }
    let name = basename(path);
    if vfs_file_test(path, gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int) {
        preview_media_leave_players(app);
        dir_preview_show(app, name, path);
        preview_state::set_file(app, None, None);
        watch_file(app, None);
    } else {
        if preview_state::name(app).as_deref() != Some(name) {
            preview_state_set_raw(app, FALSE);
            preview_state_set_zoom(app, 1.0);
        }
        app.file_dirty.set(false);
        preview_sync_goto_line(app, Some(path), line);
        load_file_content(app, name, path);
        preview_state::set_file(app, Some(path), Some(name));
        watch_file(app, Some(path));
    }
    // Not the explorer's selection: it comes back when the explorer has the
    // focus again (viewer_explorer_focused())
    preview_state_set_from_editor(app);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// APP_EVENT_PREVIEW_PATH: preview app->preview_request_path (taken) at
/// app->preview_request_line, the Preview tab in front of its notebook
pub fn preview_show_requested(app: App) {
    let Some(path) = app.preview_request_path.take() else { return };
    preview_show_path(app, &path, app.preview_request_line.get());
    viewer_show_preview_page(app);
}
