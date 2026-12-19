//! Audio preview (see media/audio.rs): a card with the file's icon or
//! cover art, its title and tags, a metadata line and GTK's media controls
//! over the session's media_player stream; in the raw view, the file's
//! details and a hex dump of its header.

use crate::preview::preview_state::preview_state_raw;
use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::gettext::tr_static;
use crate::media::image_utils::{pixbuf_from_bytes, texture_new_for_pixbuf};
use crate::media::media_player::media_player_new;
use crate::media::media_tags::{media_tags_free, media_tags_read_file, media_tags_technical_line, MediaTags};
use crate::search::search::search_forget_viewer_match;
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::theme::text_style::{apply_viewer_language, set_view_monospace, set_view_text_padding};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdkffi;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

const TRUE: gl::gboolean = 1;
const FALSE: gl::gboolean = 0;
const USEC_PER_SEC: i64 = gtk4::glib::ffi::G_USEC_PER_SEC as i64;

/// Audio player state (app->audio), created by audio_preview_init()
struct AudioPreview {
    controls: *mut gtk::GtkWidget,       // GtkMediaControls
    title: *mut gtk::GtkWidget,          // title label
    meta: *mut gtk::GtkWidget,           // format, size and duration label
    status: *mut gtk::GtkWidget,         // warning / error label
    icon: *mut gtk::GtkWidget,           // note icon, hidden when there is a cover
    cover: *mut gtk::GtkWidget,          // GtkImage: embedded cover art
    tag_line: *mut gtk::GtkWidget,       // album / year / track / genre
    details: *mut c_char,                // technical line from the tags (codec, rate...), or NULL
    stream: *mut gtk::GtkMediaStream,    // the session's stream: previews swap its file
    current_path: *mut c_char,           // file loaded in the player, or NULL
}

unsafe fn audio_of<'a>(app: *mut AppData) -> Option<&'a mut AudioPreview> {
    if app.is_null() || (*app).audio.is_null() {
        return None;
    }
    Some(&mut *((*app).audio as *mut AudioPreview))
}

unsafe fn bytes_of<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

unsafe fn set_label(label: *mut gtk::GtkWidget, text: &[u8]) {
    let c = crate::glib::cstring(text);
    gtk::gtk_label_set_text(label.cast(), c.as_ptr());
}

/// Size of path in bytes, 0 when it cannot be read; its stat (zeroed then)
unsafe fn stat_of(path: *const c_char) -> (i64, libc::stat) {
    let mut st: libc::stat = std::mem::zeroed();
    if libc::stat(path, &mut st) == 0 {
        (st.st_size, st)
    } else {
        (0, std::mem::zeroed())
    }
}

/// "  •  1:02:03" or "  •  02:03"
fn duration_text(dur_us: i64) -> String {
    let total_secs = dur_us / USEC_PER_SEC;
    let hours = (total_secs / 3600) as c_int;
    let mins = ((total_secs % 3600) / 60) as c_int;
    let secs = (total_secs % 60) as c_int;
    if hours > 0 {
        format!("  •  {}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("  •  {:02}:{:02}", mins, secs)
    }
}

unsafe fn update_audio_metadata_label(app: *mut AppData, stream: *mut gtk::GtkMediaStream) {
    let Some(a) = audio_of(app) else { return };
    if a.current_path.is_null() {
        return;
    }
    let (fsize, _) = stat_of(a.current_path);
    let size_str = gl::g_format_size(fsize as u64);
    let ext_upper = crate::glib::strdup(&file_extension(crate::glib::cstr(a.current_path).unwrap_or_default()).to_ascii_uppercase());

    let mut info: Vec<u8> = bytes_of(if a.details.is_null() { ext_upper } else { a.details }).to_vec();
    info.extend_from_slice("  •  ".as_bytes());
    info.extend_from_slice(bytes_of(size_str));

    if !stream.is_null() && (a.details.is_null() || !bytes_of(a.details).contains(&b':')) {
        let dur_us = gtk::gtk_media_stream_get_duration(stream);
        if dur_us > 0 {
            info.extend_from_slice(duration_text(dur_us).as_bytes());
        }
    }

    info.extend_from_slice(bytes_of(tr_static("  •  [press m for details]")));
    set_label(a.meta, &info);
    gl::g_free(ext_upper.cast());
    gl::g_free(size_str.cast());
}

unsafe extern "C" fn on_audio_duration_notify(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                              user_data: *mut c_void) {
    update_audio_metadata_label(user_data.cast(), stream);
}

unsafe extern "C" fn on_audio_prepared_notify(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                              user_data: *mut c_void) {
    update_audio_metadata_label(user_data.cast(), stream);
}

unsafe extern "C" fn on_audio_error_notify(stream: *mut gtk::GtkMediaStream, _pspec: *mut gobject::GParamSpec,
                                           user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    let Some(a) = audio_of(app) else { return };
    if stream.is_null() {
        return;
    }
    if a.current_path.is_null() {
        return; // about a file closed since
    }
    let err = gtk::gtk_media_stream_get_error(stream);
    if !err.is_null() {
        let m = (*err).message;
        let err_msg = if !m.is_null() && *m != 0 { m as *const c_char } else { tr_static("Audio playback error") };
        let msg = gl::g_strdup_printf(tr_static("Media playback warning: %s (press 'm' to inspect raw file details)"),
                                      err_msg);
        gtk::gtk_label_set_text(a.status.cast(), msg);
        gtk::gtk_widget_set_visible(a.status, TRUE);
        gl::g_free(msg.cast());
    }
}

type NotifyHandler = unsafe extern "C" fn(*mut gtk::GtkMediaStream, *mut gobject::GParamSpec, *mut c_void);

unsafe fn connect_notify(stream: *mut gtk::GtkMediaStream, signal: &CStr, handler: NotifyHandler, data: *mut c_void) {
    gobject::g_signal_connect_data(stream.cast(), signal.as_ptr(),
                                   Some(std::mem::transmute::<NotifyHandler, unsafe extern "C" fn()>(handler)), data,
                                   None, 0);
}

unsafe fn label_new(text: *const c_char, name: &CStr) -> *mut gtk::GtkWidget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_widget_set_name(label, name.as_ptr());
    label
}

/// Initialize audio preview widgets inside app->preview_stack
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn audio_preview_init(app: *mut AppData) {
    if app.is_null() || (*app).preview_stack.is_null() {
        return;
    }
    crate::gtk_glue::adopt();

    let audio_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_name(audio_scroll, c"audio-scroll".as_ptr());
    gtk::gtk_widget_set_vexpand(audio_scroll, TRUE);
    gtk::gtk_widget_set_hexpand(audio_scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(audio_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);

    let audio_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_name(audio_box, c"audio-box".as_ptr());
    gtk::gtk_widget_set_hexpand(audio_box, TRUE);
    gtk::gtk_widget_set_vexpand(audio_box, TRUE);
    gtk::gtk_widget_set_halign(audio_box, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(audio_box, gtk::GTK_ALIGN_CENTER);

    // Card container
    let audio_card = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 14);
    gtk::gtk_widget_set_name(audio_card, c"audio-card".as_ptr());
    gtk::gtk_widget_set_halign(audio_card, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_valign(audio_card, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_size_request(audio_card, 400, -1);

    // Big audio file icon, or the cover art when the file has one
    let icon_label = file_type_image_new();
    file_type_image_set(icon_label, c"audio.mp3".as_ptr(), FALSE);
    gtk::gtk_image_set_pixel_size(icon_label.cast(), 64);
    gtk::gtk_widget_set_name(icon_label, c"audio-icon".as_ptr());
    gtk::gtk_widget_set_halign(icon_label, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_box_append(audio_card.cast(), icon_label);
    let cover = gtk::gtk_image_new();
    gtk::gtk_image_set_pixel_size(cover.cast(), 240);
    gtk::gtk_widget_set_halign(cover, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_visible(cover, FALSE);
    gtk::gtk_box_append(audio_card.cast(), cover);

    // Title label
    let audio_title = label_new(tr_static("Audio Preview"), c"audio-title");
    gtk::gtk_label_set_selectable(audio_title.cast(), TRUE);
    gtk::gtk_label_set_ellipsize(audio_title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_label_set_xalign(audio_title.cast(), 0.5);
    gtk::gtk_box_append(audio_card.cast(), audio_title);

    // Album, year, track, genre (from the tags)
    let audio_tags = label_new(c"".as_ptr(), c"audio-tags");
    gtk::gtk_label_set_selectable(audio_tags.cast(), TRUE);
    gtk::gtk_label_set_ellipsize(audio_tags.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_xalign(audio_tags.cast(), 0.5);
    gtk::gtk_widget_set_visible(audio_tags, FALSE);
    gtk::gtk_box_append(audio_card.cast(), audio_tags);

    // Metadata label
    let audio_meta = label_new(c"".as_ptr(), c"audio-meta");
    gtk::gtk_label_set_selectable(audio_meta.cast(), TRUE);
    gtk::gtk_label_set_xalign(audio_meta.cast(), 0.5);
    gtk::gtk_box_append(audio_card.cast(), audio_meta);

    // Status / error label
    let audio_status = label_new(c"".as_ptr(), c"audio-status");
    gtk::gtk_label_set_xalign(audio_status.cast(), 0.5);
    gtk::gtk_widget_set_visible(audio_status, FALSE);
    gtk::gtk_box_append(audio_card.cast(), audio_status);

    // Standard playback controls: Play/Pause, Seek bar, Time, Volume
    let audio_controls = gtk::gtk_media_controls_new(null_mut());
    gtk::gtk_widget_set_name(audio_controls, c"audio-controls".as_ptr());
    gtk::gtk_widget_set_hexpand(audio_controls, TRUE);
    gtk::gtk_box_append(audio_card.cast(), audio_controls);

    gtk::gtk_box_append(audio_box.cast(), audio_card);
    gtk::gtk_scrolled_window_set_child(audio_scroll.cast(), audio_box);
    gtk::gtk_stack_add_named((*app).preview_stack.cast(), audio_scroll, c"audio".as_ptr());

    // One media stream for the whole session, as for videos (video.c): a
    // GTK stream per file is never freed by its GStreamer backend, and the
    // pipelines left behind kept running until one aborted the process.
    // (a new reference, kept in AudioPreview)
    let stream: *mut gtk::GtkMediaStream = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(media_player_new());
    let a = Box::new(AudioPreview { controls: audio_controls, title: audio_title, meta: audio_meta,
                                    status: audio_status, icon: icon_label, cover, tag_line: audio_tags,
                                    details: null_mut(), stream, current_path: null_mut() });
    (*app).audio = Box::into_raw(a).cast();
    connect_notify(stream, c"notify::duration", on_audio_duration_notify, app.cast());
    connect_notify(stream, c"notify::prepared", on_audio_prepared_notify, app.cast());
    connect_notify(stream, c"notify::error", on_audio_error_notify, app.cast());
    gtk::gtk_media_controls_set_media_stream(audio_controls.cast(), stream);
}

/// Stop playback and clear the active audio stream
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn audio_preview_stop(app: *mut AppData) {
    let Some(a) = audio_of(app) else { return };
    if a.current_path.is_null() {
        return;
    }
    // Cleared first: the notifications emitted while closing see no file
    gl::g_free(std::mem::replace(&mut a.current_path, null_mut()).cast());
    gl::g_free(std::mem::replace(&mut a.details, null_mut()).cast());

    if gtk::gtk_media_stream_get_playing(a.stream) != FALSE {
        gtk::gtk_media_stream_pause(a.stream);
    }
    gtk::gtk_media_file_clear(a.stream.cast());
}

/// Stop playback and free the player state (at exit)
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn audio_preview_free(app: *mut AppData) {
    if audio_of(app).is_none() {
        return;
    }
    audio_preview_stop(app);
    let a = Box::from_raw((*app).audio as *mut AudioPreview);
    (*app).audio = null_mut();
    gtk::gtk_media_controls_set_media_stream(a.controls.cast(), null_mut());
    if !a.stream.is_null() {
        gobject::g_object_unref(a.stream.cast());
    }
}

/// Pause audio playback if currently playing
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn audio_preview_pause(app: *mut AppData) {
    let Some(a) = audio_of(app) else { return };
    if a.current_path.is_null() {
        return;
    }
    if gtk::gtk_media_stream_get_playing(a.stream) != FALSE {
        gtk::gtk_media_stream_pause(a.stream);
    }
}

/// Toggle play/pause state of the active audio stream
///
/// # Safety
/// app: NULL or an AppData.
pub unsafe extern "C" fn audio_preview_toggle_play(app: *mut AppData) {
    let Some(a) = audio_of(app) else { return };
    if a.current_path.is_null() {
        return;
    }
    if gtk::gtk_media_stream_get_playing(a.stream) != FALSE {
        gtk::gtk_media_stream_pause(a.stream);
    } else {
        gtk::gtk_media_stream_play(a.stream);
    }
}

/// out += printf(format, s) (format: one %s)
unsafe fn append_s(out: &mut Vec<u8>, format: *const c_char, s: *const c_char) {
    let p = gl::g_strdup_printf(format, s);
    out.extend_from_slice(bytes_of(p));
    gl::g_free(p.cast());
}

const RULE: &str = "═══════════════════════════════════════════════════════════════\n";

/// The header dump of a raw view: the first 512 bytes of full in hex and
/// ASCII, after detect(bytes) when it names a format
pub(crate) unsafe fn header_dump(out: &mut Vec<u8>, full: *const c_char, detect: Option<fn(&[u8]) -> Option<&'static str>>) {
    let mut buf = [0u8; 512];
    let fp = libc::fopen(full, c"rb".as_ptr());
    if fp.is_null() {
        out.extend_from_slice(bytes_of(tr_static("[ Cannot open file for reading ]\n")));
        return;
    }
    let n = libc::fread(buf.as_mut_ptr().cast(), 1, buf.len(), fp);
    libc::fclose(fp);
    let buf = &buf[..n];
    if let Some(tag_detected) = detect.and_then(|d| d(buf)) {
        let t = crate::glib::cstring(tag_detected.as_bytes());
        append_s(out, tr_static("Detected Header: %s\n\n"), t.as_ptr());
    }
    let head = gl::g_strdup_printf(tr_static("=== File Header Dump (first %zu bytes) ===\n"), n);
    out.extend_from_slice(bytes_of(head));
    gl::g_free(head.cast());
    let mut i = 0;
    while i < n {
        out.extend_from_slice(format!("{:08x}  ", i).as_bytes());
        for j in 0..16 {
            if i + j < n {
                out.extend_from_slice(format!("{:02x} ", buf[i + j]).as_bytes());
            } else {
                out.extend_from_slice(b"   ");
            }
            if j == 7 {
                out.push(b' ');
            }
        }
        out.extend_from_slice(b" |");
        let mut j = 0;
        while j < 16 && i + j < n {
            let c = buf[i + j];
            out.push(if (32..=126).contains(&c) { c } else { b'.' });
            j += 1;
        }
        out.extend_from_slice(b"|\n");
        i += 16;
    }
}

fn detect_audio(buf: &[u8]) -> Option<&'static str> {
    let n = buf.len();
    if n >= 3 && &buf[..3] == b"ID3" {
        Some("ID3v2 header (MP3 audio)")
    } else if n >= 12 && &buf[..4] == b"RIFF" && &buf[8..12] == b"WAVE" {
        Some("RIFF WAVE container")
    } else if n >= 4 && &buf[..4] == b"OggS" {
        Some("Ogg bitstream container (Vorbis / Opus / FLAC)")
    } else if n >= 4 && &buf[..4] == b"fLaC" {
        Some("Free Lossless Audio Codec (FLAC)")
    } else if n >= 4 && &buf[..4] == b"MThd" {
        Some("Standard MIDI File")
    } else {
        None
    }
}

/// The start of a raw view: the text view set up, the details of the file
/// (format_label: the translated "Format:" or "Container:" line, modified:
/// the "Modified:" line's format, player_hint: the line naming the player)
pub(crate) unsafe fn raw_header(app: *mut AppData, name: *const c_char, full: *const c_char, out: &mut Vec<u8>,
                                format_line: *const c_char, modified_line: *const c_char,
                                player_hint: *const c_char) {
    if !(*app).preview_stack.is_null() {
        gtk::gtk_stack_set_visible_child_name((*app).preview_stack.cast(), c"text".as_ptr());
    }

    apply_viewer_language(app, null(), null());
    set_view_monospace((*app).text_view, TRUE);
    gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_NONE);
    set_view_text_padding((*app).text_view);

    let (fsize, st) = stat_of(full);
    let size_str = gl::g_format_size(fsize as u64);

    let dt = gl::g_date_time_new_from_unix_local(st.st_mtime);
    let time_str = if dt.is_null() {
        gl::g_strdup(c"-".as_ptr())
    } else {
        gl::g_date_time_format(dt, c"%Y-%m-%d %H:%M:%S".as_ptr())
    };
    if !dt.is_null() {
        gl::g_date_time_unref(dt);
    }

    let ext_upper = crate::glib::strdup(&file_extension(crate::glib::cstr(name).unwrap_or_default()).to_ascii_uppercase());

    out.extend_from_slice(bytes_of(name));
    out.push(b'\n');
    out.extend_from_slice(RULE.as_bytes());
    let bytes = crate::glib::cstring(fsize.to_string().as_bytes());
    // TRANSLATORS: the labels of these lines are padded to the same width
    append_s(out, tr_static("File:         %s\n"), name);
    append_s(out, tr_static("Path:         %s\n"), full);
    append_s(out, format_line, ext_upper);
    let size_line = gl::g_strdup_printf(tr_static("Size:         %1$s (%2$s bytes)\n"), size_str, bytes.as_ptr());
    out.extend_from_slice(bytes_of(size_line));
    gl::g_free(size_line.cast());
    let perm = gl::g_strdup_printf(tr_static("Permissions:  0%o\n"), (st.st_mode & 0o777) as std::ffi::c_uint);
    out.extend_from_slice(bytes_of(perm));
    gl::g_free(perm.cast());
    append_s(out, modified_line, if time_str.is_null() { c"-".as_ptr() } else { time_str });
    out.extend_from_slice(bytes_of(tr_static("Mode:         Text / Raw mode active\n")));
    out.extend_from_slice(bytes_of(player_hint));
    out.extend_from_slice(RULE.as_bytes());
    out.push(b'\n');

    gl::g_free(ext_upper.cast());
    gl::g_free(size_str.cast());
    gl::g_free(time_str.cast());
}

/// The text of out into the viewer, the search's match forgotten
pub(crate) unsafe fn raw_show(app: *mut AppData, out: &[u8]) {
    gtk::gtk_text_buffer_set_text((*app).buffer, out.as_ptr().cast(), out.len() as c_int);
    search_forget_viewer_match(app);
}

unsafe fn render_audio_raw(app: *mut AppData, name: *const c_char, full: *const c_char) {
    audio_preview_stop(app);
    let mut out = Vec::new();
    raw_header(app, name, full, &mut out, tr_static("Format:       %s\n"), c"Modified:     %s\n".as_ptr(),
               tr_static("              Press 'm' to switch to interactive audio player\n"));
    // Read first 512 bytes for hex dump and inspection
    header_dump(&mut out, full, Some(detect_audio));
    raw_show(app, &out);
}

// --- Tags, read in a worker thread ---

struct AudioTagsTask {
    app: *mut AppData,
    path: *mut c_char,
    tags: *mut MediaTags,
    cover: *mut gdkffi::GdkTexture,
}

unsafe extern "C" fn audio_tags_task_free(data: *mut c_void) {
    let t = Box::from_raw(data as *mut AudioTagsTask);
    gl::g_free(t.path.cast());
    media_tags_free(t.tags);
    if !t.cover.is_null() {
        gobject::g_object_unref(t.cover.cast());
    }
}

unsafe extern "C" fn audio_tags_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                       _cancellable: *mut gio::GCancellable) {
    let t = &mut *(data as *mut AudioTagsTask);
    t.tags = media_tags_read_file(t.path);
    if !t.tags.is_null() && !(*t.tags).cover.is_null() {
        let mut len: usize = 0;
        let bytes = gl::g_bytes_get_data((*t.tags).cover.cast(), &mut len);
        let data = if bytes.is_null() { &[][..] } else { std::slice::from_raw_parts(bytes as *const u8, len) };
        if let Some(pix) = pixbuf_from_bytes(data, 480) {
            t.cover = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(texture_new_for_pixbuf(&pix));
        }
    }
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_audio_tags_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult,
                                         _user_data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let t = &*(gio::g_task_get_task_data(task) as *const AudioTagsTask);
    let Some(a) = audio_of(t.app) else { return };
    if gio::g_cancellable_is_cancelled(gio::g_task_get_cancellable(task)) != FALSE ||
       gl::g_strcmp0(a.current_path, t.path) != 0
    {
        return;
    }
    let tags = t.tags;
    if tags.is_null() {
        return;
    }
    let tg = &*tags;
    if !tg.title.is_null() {
        let mut title: Vec<u8> = Vec::new();
        if !tg.artist.is_null() {
            title.extend_from_slice(bytes_of(tg.artist));
            title.extend_from_slice(" — ".as_bytes());
        }
        title.extend_from_slice(bytes_of(tg.title));
        set_label(a.title, &title);
    }
    let mut line: Vec<u8> = bytes_of(tg.album).to_vec();
    if !tg.year.is_null() {
        if !line.is_empty() {
            line.extend_from_slice(" · ".as_bytes());
        }
        let year = bytes_of(tg.year);
        line.extend_from_slice(&year[..year.len().min(4)]);
    }
    if !tg.track.is_null() {
        if !line.is_empty() {
            line.extend_from_slice(" · ".as_bytes());
        }
        append_s(&mut line, tr_static("Track %s"), tg.track);
    }
    if !tg.genre.is_null() {
        if !line.is_empty() {
            line.extend_from_slice(" · ".as_bytes());
        }
        line.extend_from_slice(bytes_of(tg.genre));
    }
    set_label(a.tag_line, &line);
    gtk::gtk_widget_set_visible(a.tag_line, (!line.is_empty()) as gl::gboolean);
    if !t.cover.is_null() {
        gtk::gtk_image_set_from_paintable(a.cover.cast(), t.cover.cast());
        gtk::gtk_widget_set_visible(a.cover, TRUE);
        gtk::gtk_widget_set_visible(a.icon, FALSE);
    }
    gl::g_free(a.details.cast());
    a.details = media_tags_technical_line(tags);
    update_audio_metadata_label(t.app, a.stream);
}

/// app->preview_cancellable cancelled and dropped
pub(crate) unsafe fn cancel_preview(app: *mut AppData) {
    if !(*app).preview_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).preview_cancellable);
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }
}

unsafe fn read_audio_tags(app: *mut AppData, full: *const c_char) {
    cancel_preview(app);
    (*app).preview_cancellable = gio::g_cancellable_new();
    let t = Box::new(AudioTagsTask { app, path: gl::g_strdup(full), tags: null_mut(), cover: null_mut() });
    let task = gio::g_task_new(null_mut(), (*app).preview_cancellable, Some(on_audio_tags_ready), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(t).cast(), Some(audio_tags_task_free));
    gio::g_task_run_in_thread(task, Some(audio_tags_thread));
    gobject::g_object_unref(task.cast());
}

/// Render audio preview (or raw info / hex dump in the raw view)
///
/// # Safety
/// app: NULL or an AppData; name, full: NULL or strings.
pub unsafe extern "C" fn render_audio_preview(app: *mut AppData, name: *const c_char, full: *const c_char) {
    if app.is_null() || name.is_null() || full.is_null() {
        return;
    }
    crate::gtk_glue::adopt();

    cancel_preview(app);

    if preview_state_raw(app) != FALSE {
        render_audio_raw(app, name, full);
        return;
    }

    let Some(a) = audio_of(app) else { return };
    gtk::gtk_stack_set_visible_child_name((*app).preview_stack.cast(), c"audio".as_ptr());

    if !a.current_path.is_null() && gl::g_strcmp0(a.current_path, full) == 0 {
        return;
    }

    audio_preview_stop(app);
    a.current_path = gl::g_strdup(full);

    gtk::gtk_label_set_text(a.title.cast(), name);
    gtk::gtk_label_set_text(a.status.cast(), c"".as_ptr());
    gtk::gtk_widget_set_visible(a.status, FALSE);
    gtk::gtk_image_clear(a.cover.cast());
    gtk::gtk_widget_set_visible(a.cover, FALSE);
    gtk::gtk_widget_set_visible(a.icon, TRUE);
    gtk::gtk_widget_set_visible(a.tag_line, FALSE);

    update_audio_metadata_label(app, null_mut());
    read_audio_tags(app, full);

    let file = gio::g_file_new_for_path(full);
    gtk::gtk_media_file_set_file(a.stream.cast(), file);
    gobject::g_object_unref(file.cast());
}
