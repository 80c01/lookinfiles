//! Media previews (preview/preview_media.rs): images, PDF, video and
//! audio in the preview pane, and leaving the players for a text preview.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::media::audio::{audio_preview_stop, render_audio_preview};
use crate::media::image_preview::render_image_preview;
use crate::media::video::{render_video_preview, video_preview_stop};
use crate::preview::image_prefetch::image_prefetch_neighbours;
use crate::preview::pdf::render_pdf_preview;
use gtk4::prelude::*;
use std::ffi::c_int;

use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_PDF, FILE_KIND_VIDEO};

/// Leave the player page and stop the players (before a text preview)
pub fn preview_media_leave_players(app: App) {
    // Leave the player page before stopping it (its controls must not be
    // redrawn unallocated)
    if let Some(stack) = app.preview_stack.get().and_downcast::<gtk4::Stack>() {
        stack.set_visible_child_name("text");
    }
    audio_preview_stop(app);
    video_preview_stop(app);
}

/// Preview the media file at full (kind: file_kind_is_media()); full may be
/// a remote file's local copy
pub fn preview_media_show(app: App, kind: c_int, name: &[u8], full: &[u8]) {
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
