//! Media previews (src/preview/preview_media.h): images, PDF, video and
//! audio in the preview pane, and leaving the players for a text preview.

use crate::preview::pdf::render_pdf_preview;
use crate::media::audio::{audio_preview_stop, render_audio_preview};
use crate::media::video::{render_video_preview, video_preview_stop};
use crate::core::app_types::AppData;
use crate::media::image_preview::render_image_preview;
use crate::preview::image_prefetch::image_prefetch_neighbours;
use gtk4::ffi as gtk;
use std::ffi::{c_char, c_int};

/// FileKind (file_types.h)
const FILE_KIND_PDF: c_int = 5;
const FILE_KIND_VIDEO: c_int = 6;
const FILE_KIND_AUDIO: c_int = 7;

/// Leave the player page and stop the players (before a text preview)
///
/// # Safety
/// `app` the application's data.
#[no_mangle]
pub unsafe extern "C" fn preview_media_leave_players(app: *mut AppData) {
    // Leave the player page before stopping it (its controls must not be
    // redrawn unallocated)
    if !(*app).preview_stack.is_null() {
        gtk::gtk_stack_set_visible_child_name((*app).preview_stack.cast(), c"text".as_ptr());
    }
    audio_preview_stop(app);
    video_preview_stop(app);
}

/// Preview the media file at full (kind: file_kind_is_media()); full may be
/// a remote file's local copy
///
/// # Safety
/// `app` the application's data; name and full C strings.
#[no_mangle]
pub unsafe extern "C" fn preview_media_show(app: *mut AppData, kind: c_int, name: *const c_char, full: *const c_char) {
    if kind == FILE_KIND_AUDIO {
        video_preview_stop(app);
        render_audio_preview(app, name, full);
        return;
    }
    if kind == FILE_KIND_VIDEO {
        audio_preview_stop(app);
        render_video_preview(app, name, full);
        return;
    }
    preview_media_leave_players(app);
    if kind == FILE_KIND_PDF {
        render_pdf_preview(app, name, full);
    } else {
        render_image_preview(app, name, full);
        image_prefetch_neighbours(app);
    }
}
