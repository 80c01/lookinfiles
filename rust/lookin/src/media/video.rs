//! Video preview (see media/video.rs): a GtkVideo over the session's
//! media_player stream, its title, a metadata line and the track menus; in
//! the raw view, the file's details and a hex dump of its header.

use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::core::file_types::FILE_KIND_VIDEO;
use crate::gettext::tr;
use crate::glib::{cstr, printf, Arg};
use crate::media::audio::{cancel_preview, header_dump, new_preview_cancellable, raw_header, raw_show};
use crate::media::media_player::media_player_new;
use crate::media::media_tags::{media_tags_read_file, media_tags_technical_line, MediaTags};
use crate::media::track_menu::track_menu_new;
use crate::preview::preview_state::{preview_state_kind, preview_state_raw};
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::from_glib_borrow;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_uint, CStr};
use std::ptr::null_mut;

const TRUE: glib::ffi::gboolean = 1;
const FALSE: glib::ffi::gboolean = 0;
const USEC_PER_SEC: i64 = glib::ffi::G_USEC_PER_SEC as i64;
const SEEK_STEP_US: i64 = 5 * USEC_PER_SEC;

/// Video player state (app->video), created by video_preview_init()
struct VideoPreview {
    widget: gtk4::Video,  // holding the session's media stream
    title: gtk4::Label,   // title label
    meta: gtk4::Label,    // format, size, duration and tracks label
    status: gtk4::Label,  // warning / error label
    details: RefCell<Option<Vec<u8>>>,      // technical line (size, codecs, duration)
    current_path: RefCell<Option<Vec<u8>>>, // file loaded in the player
}

unsafe fn video_of<'a>(app: *mut AppData) -> Option<&'a VideoPreview> {
    if app.is_null() || (*app).video.is_null() {
        return None;
    }
    Some(&*((*app).video as *const VideoPreview))
}

impl VideoPreview {
    /// The session's media stream (never None once initialized)
    fn stream(&self) -> Option<gtk4::MediaStream> {
        self.widget.media_stream()
    }

    fn current_path(&self) -> Option<Vec<u8>> {
        self.current_path.borrow().clone()
    }

    fn update_metadata_label(&self, stream: Option<&gtk4::MediaStream>) {
        let Some(path) = self.current_path() else { return };
        let fsize = std::fs::metadata(crate::glib::path_from_bytes(&path)).map_or(0, |m| m.len());
        let size_str = glib::format_size(fsize);
        let details = self.details.borrow().clone();
        let mut info: Vec<u8> = details.clone().unwrap_or_else(|| file_extension(&path).to_ascii_uppercase());
        info.extend_from_slice("  •  ".as_bytes());
        info.extend_from_slice(size_str.as_bytes());

        if let Some(stream) = stream {
            let dur_us = stream.duration();
            if dur_us > 0 && !details.as_ref().is_some_and(|d| d.contains(&b':')) {
                let total_secs = dur_us / USEC_PER_SEC;
                let hours = total_secs / 3600;
                let mins = (total_secs % 3600) / 60;
                let secs = total_secs % 60;
                if hours > 0 {
                    info.extend_from_slice(format!("  •  {}:{:02}:{:02}", hours, mins, secs).as_bytes());
                } else {
                    info.extend_from_slice(format!("  •  {:02}:{:02}", mins, secs).as_bytes());
                }
            }

            let (has_v, has_a) = (stream.has_video(), stream.has_audio());
            if has_v && has_a {
                info.extend_from_slice(tr("  •  Video / Audio").as_bytes());
            } else if has_v {
                info.extend_from_slice(tr("  •  Video only").as_bytes());
            } else if has_a {
                info.extend_from_slice(tr("  •  Audio only").as_bytes());
            }
        }

        info.extend_from_slice(tr("  •  [press m for details]").as_bytes());
        self.meta.set_text(&String::from_utf8_lossy(&info));
    }

    fn on_error(&self, stream: &gtk4::MediaStream) {
        if let Some(err) = stream.error() {
            let default = tr("Video playback error");
            let m = err.message();
            let err_msg = if m.is_empty() { default.as_bytes() } else { m.as_bytes() };
            let msg = printf(&tr("Media playback warning: %s (press 'm' to inspect raw file details)"),
                             &[Arg::S(err_msg)]);
            self.status.set_text(&String::from_utf8_lossy(&msg));
            self.status.set_visible(true);
        }
    }
}

unsafe fn update_video_metadata_label(app: *mut AppData, stream: Option<&gtk4::MediaStream>) {
    if let Some(v) = video_of(app) {
        v.update_metadata_label(stream);
    }
}

/// Initialize video preview widgets inside app->preview_stack
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_preview_init(app: *mut AppData) {
    if app.is_null() || (*app).preview_stack.is_null() {
        return;
    }
    crate::gtk_glue::adopt();

    let video_scroll = gtk4::ScrolledWindow::new();
    video_scroll.set_widget_name("video-scroll");
    video_scroll.set_vexpand(true);
    video_scroll.set_hexpand(true);
    video_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);

    let video_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    video_box.set_widget_name("video-box");
    video_box.set_hexpand(true);
    video_box.set_vexpand(true);
    video_box.set_margin_start(16);
    video_box.set_margin_end(16);
    video_box.set_margin_top(16);
    video_box.set_margin_bottom(16);

    // Header banner
    let header_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    header_box.set_hexpand(true);

    let video_title = gtk4::Label::new(Some(&tr("Video Preview").to_string_lossy()));
    video_title.set_widget_name("video-title");
    video_title.set_selectable(true);
    video_title.set_xalign(0.5);
    header_box.append(&video_title);

    let video_meta = gtk4::Label::new(Some(""));
    video_meta.set_widget_name("video-meta");
    video_meta.set_selectable(true);
    video_meta.set_xalign(0.5);
    header_box.append(&video_meta);

    let video_status = gtk4::Label::new(Some(""));
    video_status.set_widget_name("video-status");
    video_status.set_xalign(0.5);
    video_status.set_visible(false);
    header_box.append(&video_status);

    video_box.append(&header_box);

    // Video player widget
    let video_widget = gtk4::Video::new();
    video_widget.set_widget_name("video-player");
    video_widget.set_hexpand(true);
    video_widget.set_vexpand(true);
    video_widget.set_size_request(200, 160);
    video_widget.set_autoplay(false);
    video_widget.set_loop(false);
    video_box.append(&video_widget);

    // One media stream for the whole session: previews swap its file. A new
    // stream per file (gtk_video_set_file()) is never freed by the GStreamer
    // backend, so each previewed video leaked its pipeline's threads and file
    // descriptors until the process ran out of them. Swapping the file shuts
    // the previous pipeline down.
    let stream = media_player_new();
    // The handlers reach the state through app->video (NULL once freed)
    stream.connect_duration_notify(move |stream| update_video_metadata_label(app, Some(stream)));
    stream.connect_prepared_notify(move |stream| update_video_metadata_label(app, Some(stream)));
    stream.connect_error_notify(move |stream| {
        if let Some(v) = video_of(app) {
            v.on_error(stream);
        }
    });
    video_widget.set_media_stream(Some(&stream));

    // Audio and subtitle tracks, under the title
    let tracks = track_menu_new(&stream, false);
    tracks.set_halign(gtk4::Align::Center);
    header_box.append(&tracks);

    video_scroll.set_child(Some(&video_box));
    // Borrowed: the stack may still be floating (a test's)
    let stack: glib::translate::Borrowed<gtk4::Stack> = from_glib_borrow((*app).preview_stack.cast::<gtk4::ffi::GtkStack>());
    stack.add_named(&video_scroll, Some("video"));

    let v = Box::new(VideoPreview { widget: video_widget, title: video_title, meta: video_meta,
                                    status: video_status, details: RefCell::new(None),
                                    current_path: RefCell::new(None) });
    (*app).video = Box::into_raw(v).cast();
}

/// Stop playback and clear the active video stream
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_preview_stop(app: *mut AppData) {
    let Some(v) = video_of(app) else { return };
    if v.current_path.borrow().is_none() {
        return;
    }
    // Cleared first: the notifications emitted while closing see no file
    v.current_path.replace(None);
    v.details.replace(None);

    if let Some(stream) = v.stream() {
        if stream.is_playing() {
            stream.pause();
        }
        if let Some(file) = stream.downcast_ref::<gtk4::MediaFile>() {
            file.clear();
        }
    }
}

/// Stop playback and free the player state (at exit)
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_preview_free(app: *mut AppData) {
    if video_of(app).is_none() {
        return;
    }
    video_preview_stop(app);
    // The stream outlives this state (the widget holds it): its handlers
    // see app->video NULL from now on
    drop(Box::from_raw((*app).video as *mut VideoPreview));
    (*app).video = null_mut();
}

/// Pause video playback if currently playing
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_preview_pause(app: *mut AppData) {
    let Some(v) = video_of(app) else { return };
    if let Some(stream) = v.stream().filter(|s| s.is_playing()) {
        stream.pause();
    }
}

/// Toggle play/pause state of the active video stream
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_preview_toggle_play(app: *mut AppData) {
    let Some(v) = video_of(app) else { return };
    if let Some(stream) = v.stream() {
        if stream.is_playing() {
            stream.pause();
        } else {
            stream.play();
        }
    }
}

/// Video preview shown (not raw) and keyval Left / Right without
/// modifiers: seek 5 s back / forward. TRUE when the key was used.
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe fn video_preview_seek_key(app: *mut AppData, keyval: c_uint, state: gdk::ffi::GdkModifierType)
                                     -> glib::ffi::gboolean {
    let Some(v) = video_of(app) else { return FALSE };
    let plain = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK |
                gdk::ModifierType::SUPER_MASK;
    let key = gtk4::glib::translate::from_glib::<c_uint, gdk::Key>(keyval);
    if v.current_path.borrow().is_none() || preview_state_raw(app) != FALSE ||
       preview_state_kind(app) != FILE_KIND_VIDEO || (key != gdk::Key::Left && key != gdk::Key::Right) ||
       (state & plain.bits()) != 0
    {
        return FALSE;
    }
    let Some(stream) = v.stream().filter(|s| s.is_seekable()) else { return TRUE };
    let mut to = stream.timestamp() + if key == gdk::Key::Right { SEEK_STEP_US } else { -SEEK_STEP_US };
    let duration = stream.duration();
    if duration > 0 && to > duration {
        to = duration;
    }
    stream.seek(to.max(0));
    TRUE
}

unsafe fn render_video_raw(app: *mut AppData, name: *const c_char, full: *const c_char) {
    video_preview_stop(app);
    let mut out = Vec::new();
    raw_header(app, cstr(name).unwrap_or_default(), cstr(full).unwrap_or_default(), &mut out,
               &tr("Container:    %s\n"), &tr("Modified:     %s\n"),
               &tr("              Press 'm' to switch to interactive video player\n"));
    // Read first 512 bytes for hex dump
    header_dump(&mut out, cstr(full).unwrap_or_default(), None);
    raw_show(app, &out);
}

// --- Container details (size, codecs, duration), read in a worker thread ---

unsafe fn on_video_tags_ready(app: *mut AppData, path: &[u8], cancellable: &gtk4::gio::Cancellable,
                              tags: Option<MediaTags>) {
    let Some(v) = video_of(app) else { return };
    let Some(tags) = tags else { return };
    if cancellable.is_cancelled() || v.current_path().as_deref() != Some(path) {
        return;
    }
    if let Some(title) = &tags.title {
        v.title.set_text(&String::from_utf8_lossy(title));
    }
    v.details.replace(Some(media_tags_technical_line(&tags)));
    v.update_metadata_label(v.stream().as_ref());
}

unsafe fn read_video_tags(app: *mut AppData, full: *const c_char) {
    let cancellable = new_preview_cancellable(app);
    let path = CStr::from_ptr(full).to_bytes().to_vec();
    let worker_path = path.clone();
    let work = gtk4::gio::spawn_blocking(move || media_tags_read_file(&worker_path));
    gtk4::glib::MainContext::default().spawn_local(async move {
        if let Ok(tags) = work.await {
            on_video_tags_ready(app, &path, &cancellable, tags);
        }
    });
}

/// Render video preview (or raw info / hex dump in the raw view)
///
/// # Safety
/// app: NULL or an AppData; name, full: NULL or strings.
pub unsafe fn render_video_preview(app: *mut AppData, name: *const c_char, full: *const c_char) {
    if app.is_null() || name.is_null() || full.is_null() {
        return;
    }
    crate::gtk_glue::adopt();

    cancel_preview(app);

    if preview_state_raw(app) != FALSE {
        render_video_raw(app, name, full);
        return;
    }

    let Some(v) = video_of(app) else { return };
    // Borrowed: the stack may still be floating (a test's)
    let stack: glib::translate::Borrowed<gtk4::Stack> = from_glib_borrow((*app).preview_stack.cast::<gtk4::ffi::GtkStack>());
    stack.set_visible_child_name("video");

    let path = cstr(full).unwrap_or_default();
    if v.current_path.borrow().as_deref() == Some(path) {
        return;
    }

    video_preview_stop(app);
    v.current_path.replace(Some(path.to_vec()));

    v.title.set_text(&CStr::from_ptr(name).to_string_lossy());
    v.status.set_text("");
    v.status.set_visible(false);

    v.update_metadata_label(None);
    read_video_tags(app, full);

    if let Some(stream) = v.stream() {
        if let Some(file) = stream.downcast_ref::<gtk4::MediaFile>() {
            file.set_file(Some(&gtk4::gio::File::for_path(crate::glib::path_from_bytes(path))));
        }
        if stream.is_prepared() {
            v.update_metadata_label(Some(&stream));
        }
    }
}
