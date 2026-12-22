//! Preview of a file or a folder that is not the explorer's selection (a
//! Deep Search result), as a selected row is previewed
//! (preview/preview_show.rs): the explorer keeps its selection, which
//! comes back in the preview when the explorer gets the focus again. The
//! page in front of the preview notebook does not change.

use crate::preview::dir_preview::dir_preview_show;
use crate::preview::preview_state::{preview_state_name, preview_state_set_file, preview_state_set_from_editor,
                                 preview_state_set_raw, preview_state_set_zoom};
use crate::preview::preview_sync::preview_sync_goto_line;
use crate::preview::viewer::viewer_show_preview_page;
use crate::preview::viewer_text::load_file_content;
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, app_static};
use crate::core::vfs::vfs_file_test;
use crate::explorer::fs_watch::monitor_file;
use crate::preview::preview_media::preview_media_leave_players;
use crate::glib::FALSE;
use std::ffi::{c_char, c_int};
use std::ptr::null;

/// Preview path; a text file opens on its line line (0-based, -1: at the
/// top)
///
/// # Safety
/// `app` NULL or the application's data; path NULL or a string.
pub unsafe fn preview_show_path(app: *mut AppData, path: *const c_char, line: c_int) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if app.buffer.ptr().is_null() {
        return;
    }
    let Some(p) = crate::glib::cstr(path) else { return };
    let name = crate::glib::cstring(crate::glib::basename(p));
    if vfs_file_test(p, gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int) {
        preview_media_leave_players(app.as_raw());
        dir_preview_show(app.as_raw(), name.as_ptr(), path);
        preview_state_set_file(app.as_raw(), null(), null());
        monitor_file(app.as_raw(), null());
    } else {
        if crate::glib::cstr(preview_state_name(app)) != Some(name.to_bytes()) {
            preview_state_set_raw(app.as_raw(), FALSE);
            preview_state_set_zoom(app.as_raw(), 1.0);
        }
        app.file_dirty.set(false);
        preview_sync_goto_line(app.as_raw(), path, line);
        load_file_content(app.as_raw(), name.as_ptr(), path);
        preview_state_set_file(app.as_raw(), path, name.as_ptr());
        monitor_file(app.as_raw(), path);
    }
    // Not the explorer's selection: it comes back when the explorer has the
    // focus again (viewer_explorer_focused())
    preview_state_set_from_editor(app.as_raw());
    app_emit(app.as_raw(), APP_EVENT_LAYOUT_CHANGED);
    app_emit(app.as_raw(), APP_EVENT_STATUS_CHANGED);
}

/// APP_EVENT_PREVIEW_PATH: preview app->preview_request_path (taken) at
/// app->preview_request_line, the Preview tab in front of its notebook
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_show_requested(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(path) = app.preview_request_path.take() else { return };
    let path = crate::glib::cstring(&path);
    preview_show_path(app.as_raw(), path.as_ptr(), app.preview_request_line.get());
    viewer_show_preview_page(app.as_raw());
}
