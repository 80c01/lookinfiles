//! Media previews (preview/preview_media.rs): images, PDF, video and
//! audio in the preview pane, and leaving the players for a text preview.

use crate::preview::pdf::render_pdf_preview;
use crate::media::audio::{audio_preview_stop, render_audio_preview};
use crate::media::video::{render_video_preview, video_preview_stop};
use crate::core::app_types::{AppData, app_static};
use crate::media::image_preview::render_image_preview;
use crate::preview::image_prefetch::image_prefetch_neighbours;
use gtk4::glib::translate::from_glib_none;
use std::ffi::{c_char, c_int};

use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_PDF, FILE_KIND_VIDEO};

/// Leave the player page and stop the players (before a text preview)
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_media_leave_players(app: *mut AppData) {
    let app = app_static(app);
    // Leave the player page before stopping it (its controls must not be
    // redrawn unallocated)
    if !app.preview_stack.ptr().is_null() {
        let stack: gtk4::Stack = from_glib_none(app.preview_stack.ptr().cast::<gtk4::ffi::GtkStack>());
        stack.set_visible_child_name("text");
    }
    audio_preview_stop(app.as_raw());
    video_preview_stop(app.as_raw());
}

/// Preview the media file at full (kind: file_kind_is_media()); full may be
/// a remote file's local copy
///
/// # Safety
/// `app` the application's data; name and full C strings.
pub unsafe fn preview_media_show(app: *mut AppData, kind: c_int, name: *const c_char, full: *const c_char) {
    if kind == FILE_KIND_AUDIO {
        video_preview_stop(app);
        render_audio_preview(app, crate::glib::cstr(name).unwrap_or_default(), crate::glib::cstr(full).unwrap_or_default());
        return;
    }
    if kind == FILE_KIND_VIDEO {
        audio_preview_stop(app);
        render_video_preview(app, crate::glib::cstr(name).unwrap_or_default(), crate::glib::cstr(full).unwrap_or_default());
        return;
    }
    preview_media_leave_players(app);
    if kind == FILE_KIND_PDF {
        render_pdf_preview(app, name, full);
    } else {
        render_image_preview(app, crate::glib::cstr(name).unwrap_or_default(), crate::glib::cstr(full).unwrap_or_default());
        image_prefetch_neighbours(app);
    }
}
