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
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_test;
use crate::explorer::fs_watch::monitor_file;
use crate::media::audio::audio_preview_stop;
use crate::media::video::video_preview_stop;
use crate::glib::FALSE;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

/// Preview path; a text file opens on its line line (0-based, -1: at the
/// top)
///
/// # Safety
/// `app` NULL or the application's data; path NULL or a string.
pub unsafe extern "C" fn preview_show_path(app: *mut AppData, path: *const c_char, line: c_int) {
    if app.is_null() || path.is_null() || (*app).buffer.is_null() {
        return;
    }
    let name = glib::g_path_get_basename(path);
    if vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), glib::G_FILE_TEST_IS_DIR as c_int) {
        // Leave the player page before stopping it (its controls must not be
        // redrawn unallocated)
        if !(*app).preview_stack.is_null() {
            gtk::gtk_stack_set_visible_child_name((*app).preview_stack.cast(), c"text".as_ptr());
        }
        audio_preview_stop(app);
        video_preview_stop(app);
        dir_preview_show(app, name, path);
        preview_state_set_file(app, null(), null());
        monitor_file(app, null());
    } else {
        if glib::g_strcmp0(name, preview_state_name(app)) != 0 {
            preview_state_set_raw(app, FALSE);
            preview_state_set_zoom(app, 1.0);
        }
        (*app).file_dirty = FALSE;
        preview_sync_goto_line(app, path, line);
        load_file_content(app, name, path);
        preview_state_set_file(app, path, name);
        monitor_file(app, path);
    }
    // Not the explorer's selection: it comes back when the explorer has the
    // focus again (viewer_explorer_focused())
    preview_state_set_from_editor(app);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    glib::g_free(name.cast());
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
    let path = std::mem::replace(&mut (*app).preview_request_path, null_mut());
    if path.is_null() {
        return;
    }
    preview_show_path(app, path, (*app).preview_request_line);
    viewer_show_preview_page(app);
    glib::g_free(path.cast());
}
