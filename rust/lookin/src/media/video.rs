//! Video preview (see media/video.rs): a GtkVideo over the session's
//! media_player stream, its title, a metadata line and the track menus; in
//! the raw view, the file's details and a hex dump of its header.

use crate::preview::preview_state::{preview_state_kind, preview_state_raw};
use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::gettext::tr_static;
use crate::media::audio::{cancel_preview, header_dump, raw_header, raw_show};
use crate::media::media_player::media_player_new;
use crate::media::media_tags::{media_tags_free, media_tags_read_file, media_tags_technical_line, MediaTags};
use crate::media::track_menu::track_menu_new;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const TRUE: gl::gboolean = 1;
const FALSE: gl::gboolean = 0;
const USEC_PER_SEC: i64 = gtk4::glib::ffi::G_USEC_PER_SEC as i64;
const SEEK_STEP_US: i64 = 5 * USEC_PER_SEC;
use crate::core::file_types::FILE_KIND_VIDEO;
const GDK_KEY_LEFT: c_uint = 0xff51;
const GDK_KEY_RIGHT: c_uint = 0xff53;

/// Video player state (app->video), created by video_preview_init()
struct VideoPreview {
    widget: *mut gtk::GtkWidget, // GtkVideo, holding the session's media stream
    title: *mut gtk::GtkWidget,  // title label
    meta: *mut gtk::GtkWidget,   // format, size, duration and tracks label
    status: *mut gtk::GtkWidget, // warning / error label
    details: *mut c_char,        // technical line (size, codecs, duration), or NULL
    current_path: *mut c_char,   // file loaded in the player, or NULL
}

unsafe fn video_of<'a>(app: *mut AppData) -> Option<&'a mut VideoPreview> {
    if app.is_null() || (*app).video.is_null() {
        return None;
    }
    Some(&mut *((*app).video as *mut VideoPreview))
}

/// The session's media stream (never NULL once initialized)
unsafe fn video_stream(v: &VideoPreview) -> *mut gtk::GtkMediaStream {
    gtk::gtk_video_get_media_stream(v.widget.cast())
}

unsafe fn bytes_of<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

unsafe fn update_video_metadata_label(app: *mut AppData, stream: *mut gtk::GtkMediaStream) {
    let Some(v) = video_of(app) else { return };
    if v.current_path.is_null() {
        return;
    }
    let mut st: libc::stat = std::mem::zeroed();
    let fsize: i64 = if libc::stat(v.current_path, &mut st) == 0 { st.st_size } else { 0 };
    let size_str = gl::g_format_size(fsize as u64);
    let ext_upper = crate::glib::strdup(&file_extension(crate::glib::cstr(v.current_path).unwrap_or_default()).to_ascii_uppercase());

    let mut info: Vec<u8> = bytes_of(if v.details.is_null() { ext_upper } else { v.details }).to_vec();
    info.extend_from_slice("  •  ".as_bytes());
    info.extend_from_slice(bytes_of(size_str));

    if !stream.is_null() {
        let dur_us = gtk::gtk_media_stream_get_duration(stream);
        if dur_us > 0 && (v.details.is_null() || !bytes_of(v.details).contains(&b':')) {
            let total_secs = dur_us / USEC_PER_SEC;
            let hours = (total_secs / 3600) as c_int;
            let mins = ((total_secs % 3600) / 60) as c_int;
            let secs = (total_secs % 60) as c_int;
            if hours > 0 {
                info.extend_from_slice(format!("  •  {}:{:02}:{:02}", hours, mins, secs).as_bytes());
            } else {
                info.extend_from_slice(format!("  •  {:02}:{:02}", mins, secs).as_bytes());
            }
        }

        let has_v = gtk::gtk_media_stream_has_video(stream) != FALSE;
        let has_a = gtk::gtk_media_stream_has_audio(stream) != FALSE;
        if has_v && has_a {
            info.extend_from_slice(bytes_of(tr_static("  •  Video / Audio")));
        } else if has_v {
            info.extend_from_slice(bytes_of(tr_static("  •  Video only")));
        } else if has_a {
            info.extend_from_slice(bytes_of(tr_static("  •  Audio only")));
        }
    }

    info.extend_from_slice(bytes_of(tr_static("  •  [press m for details]")));
    let text = crate::glib::cstring(&info);
    gtk::gtk_label_set_text(v.meta.cast(), text.as_ptr());
    gl::g_free(ext_upper.cast());
    gl::g_free(size_str.cast());
}

unsafe extern "C" fn on_video_duration_notify(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                              user_data: *mut c_void) {
    update_video_metadata_label(user_data.cast(), stream);
}

unsafe extern "C" fn on_video_prepared_notify(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                              user_data: *mut c_void) {
    update_video_metadata_label(user_data.cast(), stream);
}

unsafe extern "C" fn on_video_error_notify(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                           user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    let Some(v) = video_of(app) else { return };
    if stream.is_null() {
        return;
    }
    let err = gtk::gtk_media_stream_get_error(stream);
    if !err.is_null() {
        let m = (*err).message;
        let err_msg = if !m.is_null() && *m != 0 { m as *const c_char } else { tr_static("Video playback error") };
        let msg = gl::g_strdup_printf(tr_static("Media playback warning: %s (press 'm' to inspect raw file details)"),
                                      err_msg);
        gtk::gtk_label_set_text(v.status.cast(), msg);
        gtk::gtk_widget_set_visible(v.status, TRUE);
        gl::g_free(msg.cast());
    }
}

type NotifyHandler = unsafe extern "C" fn(*mut gtk::GtkMediaStream, *mut gobject::GParamSpec, *mut c_void);

unsafe fn connect_notify(stream: *mut gtk::GtkMediaStream, signal: &CStr, handler: NotifyHandler, data: *mut c_void) {
    gobject::g_signal_connect_data(stream.cast(), signal.as_ptr(),
                                   Some(std::mem::transmute::<NotifyHandler, unsafe extern "C" fn()>(handler)), data,
                                   None, 0);
}

/// Initialize video preview widgets inside app->preview_stack
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn video_preview_init(app: *mut AppData) {
    if app.is_null() || (*app).preview_stack.is_null() {
        return;
    }
    crate::gtk_glue::adopt();

    let video_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_name(video_scroll, c"video-scroll".as_ptr());
    gtk::gtk_widget_set_vexpand(video_scroll, TRUE);
    gtk::gtk_widget_set_hexpand(video_scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(video_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);

    let video_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 12);
    gtk::gtk_widget_set_name(video_box, c"video-box".as_ptr());
    gtk::gtk_widget_set_hexpand(video_box, TRUE);
    gtk::gtk_widget_set_vexpand(video_box, TRUE);
    gtk::gtk_widget_set_margin_start(video_box, 16);
    gtk::gtk_widget_set_margin_end(video_box, 16);
    gtk::gtk_widget_set_margin_top(video_box, 16);
    gtk::gtk_widget_set_margin_bottom(video_box, 16);

    // Header banner
    let header_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    gtk::gtk_widget_set_hexpand(header_box, TRUE);

    let video_title = gtk::gtk_label_new(tr_static("Video Preview"));
    gtk::gtk_widget_set_name(video_title, c"video-title".as_ptr());
    gtk::gtk_label_set_selectable(video_title.cast(), TRUE);
    gtk::gtk_label_set_xalign(video_title.cast(), 0.5);
    gtk::gtk_box_append(header_box.cast(), video_title);

    let video_meta = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_set_name(video_meta, c"video-meta".as_ptr());
    gtk::gtk_label_set_selectable(video_meta.cast(), TRUE);
    gtk::gtk_label_set_xalign(video_meta.cast(), 0.5);
    gtk::gtk_box_append(header_box.cast(), video_meta);

    let video_status = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_set_name(video_status, c"video-status".as_ptr());
    gtk::gtk_label_set_xalign(video_status.cast(), 0.5);
    gtk::gtk_widget_set_visible(video_status, FALSE);
    gtk::gtk_box_append(header_box.cast(), video_status);

    gtk::gtk_box_append(video_box.cast(), header_box);

    // Video player widget
    let video_widget = gtk::gtk_video_new();
    gtk::gtk_widget_set_name(video_widget, c"video-player".as_ptr());
    gtk::gtk_widget_set_hexpand(video_widget, TRUE);
    gtk::gtk_widget_set_vexpand(video_widget, TRUE);
    gtk::gtk_widget_set_size_request(video_widget, 200, 160);
    gtk::gtk_video_set_autoplay(video_widget.cast(), FALSE);
    gtk::gtk_video_set_loop(video_widget.cast(), FALSE);
    gtk::gtk_box_append(video_box.cast(), video_widget);

    // One media stream for the whole session: previews swap its file. A new
    // stream per file (gtk_video_set_file()) is never freed by the GStreamer
    // backend, so each previewed video leaked its pipeline's threads and file
    // descriptors until the process ran out of them. Swapping the file shuts
    // the previous pipeline down.
    // (a new reference, for the raw code below)
    let stream: *mut gtk::GtkMediaStream = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(media_player_new());
    connect_notify(stream, c"notify::duration", on_video_duration_notify, app.cast());
    connect_notify(stream, c"notify::prepared", on_video_prepared_notify, app.cast());
    connect_notify(stream, c"notify::error", on_video_error_notify, app.cast());
    gtk::gtk_video_set_media_stream(video_widget.cast(), stream);

    // Audio and subtitle tracks, under the title
    // SAFETY: stream is a live media stream
    let tracks = track_menu_new(&gtk4::glib::translate::from_glib_none(stream), false);
    gtk::gtk_widget_set_halign(gtk4::glib::object::ObjectType::as_ptr(&tracks), gtk::GTK_ALIGN_CENTER);
    gtk::gtk_box_append(header_box.cast(), gtk4::glib::object::ObjectType::as_ptr(&tracks));
    gobject::g_object_unref(stream.cast());

    gtk::gtk_scrolled_window_set_child(video_scroll.cast(), video_box);
    gtk::gtk_stack_add_named((*app).preview_stack.cast(), video_scroll, c"video".as_ptr());

    let v = Box::new(VideoPreview { widget: video_widget, title: video_title, meta: video_meta,
                                    status: video_status, details: null_mut(), current_path: null_mut() });
    (*app).video = Box::into_raw(v).cast();
}

/// Stop playback and clear the active video stream
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn video_preview_stop(app: *mut AppData) {
    let Some(v) = video_of(app) else { return };
    if v.current_path.is_null() {
        return;
    }
    // Cleared first: the notifications emitted while closing see no file
    gl::g_free(std::mem::replace(&mut v.current_path, null_mut()).cast());
    gl::g_free(std::mem::replace(&mut v.details, null_mut()).cast());

    let stream = video_stream(v);
    if !stream.is_null() {
        if gtk::gtk_media_stream_get_playing(stream) != FALSE {
            gtk::gtk_media_stream_pause(stream);
        }
        gtk::gtk_media_file_clear(stream.cast());
    }
}

/// Stop playback and free the player state (at exit)
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn video_preview_free(app: *mut AppData) {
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
pub unsafe extern "C" fn video_preview_pause(app: *mut AppData) {
    let Some(v) = video_of(app) else { return };
    let stream = video_stream(v);
    if !stream.is_null() && gtk::gtk_media_stream_get_playing(stream) != FALSE {
        gtk::gtk_media_stream_pause(stream);
    }
}

/// Toggle play/pause state of the active video stream
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn video_preview_toggle_play(app: *mut AppData) {
    let Some(v) = video_of(app) else { return };
    let stream = video_stream(v);
    if !stream.is_null() {
        if gtk::gtk_media_stream_get_playing(stream) != FALSE {
            gtk::gtk_media_stream_pause(stream);
        } else {
            gtk::gtk_media_stream_play(stream);
        }
    }
}

/// Video preview shown (not raw) and keyval Left / Right without
/// modifiers: seek 5 s back / forward. TRUE when the key was used.
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn video_preview_seek_key(app: *mut AppData, keyval: c_uint, state: gdk4_mods::Type)
                                                -> gl::gboolean {
    let Some(v) = video_of(app) else { return FALSE };
    if v.current_path.is_null() || preview_state_raw(app) != FALSE || preview_state_kind(app) != FILE_KIND_VIDEO ||
       (keyval != GDK_KEY_LEFT && keyval != GDK_KEY_RIGHT) || (state & gdk4_mods::PLAIN_MASK) != 0
    {
        return FALSE;
    }
    let stream = video_stream(v);
    if stream.is_null() || gtk::gtk_media_stream_is_seekable(stream) == FALSE {
        return TRUE;
    }
    let mut to = gtk::gtk_media_stream_get_timestamp(stream) +
                 if keyval == GDK_KEY_RIGHT { SEEK_STEP_US } else { -SEEK_STEP_US };
    let duration = gtk::gtk_media_stream_get_duration(stream);
    if duration > 0 && to > duration {
        to = duration;
    }
    gtk::gtk_media_stream_seek(stream, to.max(0));
    TRUE
}

/// GdkModifierType bits the seek keys refuse
mod gdk4_mods {
    use gtk4::gdk::ffi as gdkffi;
    pub type Type = gdkffi::GdkModifierType;
    pub const PLAIN_MASK: Type =
        gdkffi::GDK_CONTROL_MASK | gdkffi::GDK_ALT_MASK | gdkffi::GDK_SHIFT_MASK | gdkffi::GDK_SUPER_MASK;
}

unsafe fn render_video_raw(app: *mut AppData, name: *const c_char, full: *const c_char) {
    video_preview_stop(app);
    let mut out = Vec::new();
    raw_header(app, name, full, &mut out, tr_static("Container:    %s\n"), tr_static("Modified:     %s\n"),
               tr_static("              Press 'm' to switch to interactive video player\n"));
    // Read first 512 bytes for hex dump
    header_dump(&mut out, full, None);
    raw_show(app, &out);
}

// --- Container details (size, codecs, duration), read in a worker thread ---

struct VideoTagsTask {
    app: *mut AppData,
    path: *mut c_char,
    tags: *mut MediaTags,
}

unsafe extern "C" fn video_tags_task_free(data: *mut c_void) {
    let t = Box::from_raw(data as *mut VideoTagsTask);
    gl::g_free(t.path.cast());
    media_tags_free(t.tags);
}

unsafe extern "C" fn video_tags_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                       _cancellable: *mut gio::GCancellable) {
    let t = &mut *(data as *mut VideoTagsTask);
    t.tags = media_tags_read_file(t.path);
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_video_tags_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult,
                                         _user_data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let t = &*(gio::g_task_get_task_data(task) as *const VideoTagsTask);
    let Some(v) = video_of(t.app) else { return };
    if gio::g_cancellable_is_cancelled(gio::g_task_get_cancellable(task)) != FALSE || t.tags.is_null() ||
       gl::g_strcmp0(v.current_path, t.path) != 0
    {
        return;
    }
    if !(*t.tags).title.is_null() {
        gtk::gtk_label_set_text(v.title.cast(), (*t.tags).title);
    }
    gl::g_free(v.details.cast());
    v.details = media_tags_technical_line(t.tags);
    update_video_metadata_label(t.app, video_stream(v));
}

unsafe fn read_video_tags(app: *mut AppData, full: *const c_char) {
    cancel_preview(app);
    (*app).preview_cancellable = gio::g_cancellable_new();
    let t = Box::new(VideoTagsTask { app, path: gl::g_strdup(full), tags: null_mut() });
    let task = gio::g_task_new(null_mut(), (*app).preview_cancellable, Some(on_video_tags_ready), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(t).cast(), Some(video_tags_task_free));
    gio::g_task_run_in_thread(task, Some(video_tags_thread));
    gobject::g_object_unref(task.cast());
}

/// Render video preview (or raw info / hex dump in the raw view)
///
/// # Safety
/// app: NULL or an AppData; name, full: NULL or strings.
pub unsafe extern "C" fn render_video_preview(app: *mut AppData, name: *const c_char, full: *const c_char) {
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
    gtk::gtk_stack_set_visible_child_name((*app).preview_stack.cast(), c"video".as_ptr());

    if !v.current_path.is_null() && gl::g_strcmp0(v.current_path, full) == 0 {
        return;
    }

    video_preview_stop(app);
    v.current_path = gl::g_strdup(full);

    gtk::gtk_label_set_text(v.title.cast(), name);
    gtk::gtk_label_set_text(v.status.cast(), c"".as_ptr());
    gtk::gtk_widget_set_visible(v.status, FALSE);

    update_video_metadata_label(app, null_mut());
    read_video_tags(app, full);

    let stream = video_stream(v);
    if !stream.is_null() {
        let file = gio::g_file_new_for_path(full);
        gtk::gtk_media_file_set_file(stream.cast(), file);
        gobject::g_object_unref(file.cast());
        if gtk::gtk_media_stream_is_prepared(stream) != FALSE {
            update_video_metadata_label(app, stream);
        }
    }
}
