//! Audio preview (see media/audio.rs): a card with the file's icon or
//! cover art, its title and tags, a metadata line and GTK's media controls
//! over the session's media_player stream; in the raw view, the file's
//! details and a hex dump of its header.

use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::gettext::tr;
use crate::glib::{path_from_bytes, printf, Arg};
use crate::media::image_utils::{pixbuf_from_bytes, texture_new_for_pixbuf};
use crate::media::media_player::media_player_new;
use crate::media::media_tags::{media_tags_read_file, media_tags_technical_line, MediaTags};
use crate::preview::preview_state::preview_state_raw;
use crate::search::search::search_forget_viewer_match;
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::theme::text_style::{apply_viewer_language, view_monospace, view_text_padding};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, from_glib_full, from_glib_none, Borrowed, IntoGlibPtr};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::CStr;
use std::io::Read;
use std::ptr::{null, null_mut};
use std::rc::Rc;
const USEC_PER_SEC: i64 = glib::ffi::G_USEC_PER_SEC as i64;

/// Audio player state, created by audio_preview_init()
struct AudioPreview {
    app: *mut AppData, // the application it belongs to
    controls: gtk4::MediaControls,
    title: gtk4::Label,    // title label
    meta: gtk4::Label,     // format, size and duration label
    status: gtk4::Label,   // warning / error label
    icon: gtk4::Widget,    // note icon, hidden when there is a cover
    cover: gtk4::Image,    // embedded cover art
    tag_line: gtk4::Label, // album / year / track / genre
    details: RefCell<Option<Vec<u8>>>,      // technical line from the tags (codec, rate...)
    stream: gtk4::MediaStream,              // the session's stream: previews swap its file
    current_path: RefCell<Option<Vec<u8>>>, // file loaded in the player
}

thread_local! {
    /// The audio player of the application (audio_preview_init() to
    /// audio_preview_free())
    static AUDIO: RefCell<Option<Rc<AudioPreview>>> = const { RefCell::new(None) };
}

fn audio_of(app: *mut AppData) -> Option<Rc<AudioPreview>> {
    if app.is_null() {
        return None;
    }
    AUDIO.with(|a| a.borrow().as_ref().filter(|a| a.app == app).cloned())
}

/// The preview pane's stack (borrowed: it may still be floating, a test's)
pub(crate) fn preview_stack(app: *mut AppData) -> Option<Borrowed<gtk4::Stack>> {
    if app.is_null() {
        return None;
    }
    // SAFETY: app is the application's data (every caller's contract); its
    // stack NULL or a live GtkStack
    unsafe {
        let stack = (*app).preview_stack;
        (!stack.is_null()).then(|| from_glib_borrow(stack.cast::<gtk4::ffi::GtkStack>()))
    }
}

/// The viewer's text view and buffer
fn viewer_text(app: *mut AppData) -> (gtk4::TextView, gtk4::TextBuffer) {
    // SAFETY: app is an AppData with its preview widgets (callers' contract)
    unsafe { (from_glib_none((*app).text_view.cast::<gtk4::ffi::GtkTextView>()), from_glib_none((*app).buffer)) }
}

fn set_label(label: &gtk4::Label, text: &[u8]) {
    label.set_text(&String::from_utf8_lossy(crate::glib::until_nul(text)));
}

/// What stat() tells of a file (zero when it cannot be read)
#[derive(Default)]
struct FileStat {
    size: u64,
    mode: u32,
    mtime: i64,
}

fn stat_of(path: &[u8]) -> FileStat {
    let Ok(m) = std::fs::metadata(path_from_bytes(path)) else { return FileStat::default() };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        FileStat { size: m.len(), mode: m.mode(), mtime: m.mtime() }
    }
    #[cfg(not(unix))]
    {
        let mtime = m.modified()
                     .ok()
                     .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                     .map_or(0, |d| d.as_secs() as i64);
        // The bits the C runtime's stat() gives
        FileStat { size: m.len(), mode: if m.permissions().readonly() { 0o444 } else { 0o666 }, mtime }
    }
}

/// "  •  1:02:03" or "  •  02:03"
fn duration_text(dur_us: i64) -> String {
    let total_secs = dur_us / USEC_PER_SEC;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("  •  {}:{:02}:{:02}", hours, mins, secs)
    } else {
        format!("  •  {:02}:{:02}", mins, secs)
    }
}

impl AudioPreview {
    fn update_metadata_label(&self, stream: Option<&gtk4::MediaStream>) {
        let Some(path) = self.current_path.borrow().clone() else { return };
        let size_str = glib::format_size(stat_of(&path).size);
        let details = self.details.borrow().clone();
        let mut info: Vec<u8> = details.clone().unwrap_or_else(|| file_extension(&path).to_ascii_uppercase());
        info.extend_from_slice("  •  ".as_bytes());
        info.extend_from_slice(size_str.as_bytes());

        if let Some(stream) = stream.filter(|_| !details.as_ref().is_some_and(|d| d.contains(&b':'))) {
            let dur_us = stream.duration();
            if dur_us > 0 {
                info.extend_from_slice(duration_text(dur_us).as_bytes());
            }
        }

        info.extend_from_slice(tr("  •  [press m for details]").as_bytes());
        set_label(&self.meta, &info);
    }

    fn on_error(&self, stream: &gtk4::MediaStream) {
        if self.current_path.borrow().is_none() {
            return; // about a file closed since
        }
        if let Some(err) = stream.error() {
            let default = tr("Audio playback error");
            let m = err.message();
            let err_msg = if m.is_empty() { default.as_bytes() } else { m.as_bytes() };
            let msg = printf(&tr("Media playback warning: %s (press 'm' to inspect raw file details)"),
                             &[Arg::S(err_msg)]);
            set_label(&self.status, &msg);
            self.status.set_visible(true);
        }
    }

    fn stop(&self) {
        if self.current_path.borrow().is_none() {
            return;
        }
        // Cleared first: the notifications emitted while closing see no file
        self.current_path.replace(None);
        self.details.replace(None);

        if self.stream.is_playing() {
            self.stream.pause();
        }
        if let Some(file) = self.stream.downcast_ref::<gtk4::MediaFile>() {
            file.clear();
        }
    }
}


fn label_new(text: &str, name: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_widget_name(name);
    label
}

/// Initialize audio preview widgets inside app->preview_stack (`app` NULL
/// or an AppData)
pub fn audio_preview_init(app: *mut AppData) {
    let Some(stack) = preview_stack(app) else { return };
    crate::gtk_glue::adopt();

    let audio_scroll = gtk4::ScrolledWindow::new();
    audio_scroll.set_widget_name("audio-scroll");
    audio_scroll.set_vexpand(true);
    audio_scroll.set_hexpand(true);
    audio_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);

    let audio_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    audio_box.set_widget_name("audio-box");
    audio_box.set_hexpand(true);
    audio_box.set_vexpand(true);
    audio_box.set_halign(gtk4::Align::Center);
    audio_box.set_valign(gtk4::Align::Center);

    // Card container
    let audio_card = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    audio_card.set_widget_name("audio-card");
    audio_card.set_halign(gtk4::Align::Center);
    audio_card.set_valign(gtk4::Align::Center);
    audio_card.set_size_request(400, -1);

    // Big audio file icon, or the cover art when the file has one
    let icon_label = file_type_image();
    file_type_image_update(&icon_label, c"audio.mp3", false);
    icon_label.set_pixel_size(64);
    icon_label.set_widget_name("audio-icon");
    icon_label.set_halign(gtk4::Align::Center);
    audio_card.append(&icon_label);
    let cover = gtk4::Image::new();
    cover.set_pixel_size(240);
    cover.set_halign(gtk4::Align::Center);
    cover.set_visible(false);
    audio_card.append(&cover);

    // Title label
    let audio_title = label_new(&tr("Audio Preview").to_string_lossy(), "audio-title");
    audio_title.set_selectable(true);
    audio_title.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    audio_title.set_xalign(0.5);
    audio_card.append(&audio_title);

    // Album, year, track, genre (from the tags)
    let audio_tags = label_new("", "audio-tags");
    audio_tags.set_selectable(true);
    audio_tags.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    audio_tags.set_xalign(0.5);
    audio_tags.set_visible(false);
    audio_card.append(&audio_tags);

    // Metadata label
    let audio_meta = label_new("", "audio-meta");
    audio_meta.set_selectable(true);
    audio_meta.set_xalign(0.5);
    audio_card.append(&audio_meta);

    // Status / error label
    let audio_status = label_new("", "audio-status");
    audio_status.set_xalign(0.5);
    audio_status.set_visible(false);
    audio_card.append(&audio_status);

    // Standard playback controls: Play/Pause, Seek bar, Time, Volume
    let audio_controls = gtk4::MediaControls::new(None::<&gtk4::MediaStream>);
    audio_controls.set_widget_name("audio-controls");
    audio_controls.set_hexpand(true);
    audio_card.append(&audio_controls);

    audio_box.append(&audio_card);
    audio_scroll.set_child(Some(&audio_box));
    stack.add_named(&audio_scroll, Some("audio"));

    // One media stream for the whole session, as for videos (video.c): a
    // GTK stream per file is never freed by its GStreamer backend, and the
    // pipelines left behind kept running until one aborted the process.
    let stream = media_player_new();
    let a = Rc::new(AudioPreview { app, controls: audio_controls.clone(), title: audio_title, meta: audio_meta,
                                    status: audio_status, icon: icon_label.upcast(), cover, tag_line: audio_tags,
                                    details: RefCell::new(None), stream: stream.clone(),
                                    current_path: RefCell::new(None) });
    // SAFETY: app is an AppData; the field marks the player
    unsafe { (*app).audio = Rc::as_ptr(&a) as *mut std::ffi::c_void };
    AUDIO.with(|c| c.replace(Some(a)));
    // The handlers reach the state through AUDIO (None once freed)
    stream.connect_duration_notify(move |stream| {
        if let Some(a) = audio_of(app) {
            a.update_metadata_label(Some(stream));
        }
    });
    stream.connect_prepared_notify(move |stream| {
        if let Some(a) = audio_of(app) {
            a.update_metadata_label(Some(stream));
        }
    });
    stream.connect_error_notify(move |stream| {
        if let Some(a) = audio_of(app) {
            a.on_error(stream);
        }
    });
    audio_controls.set_media_stream(Some(&stream));
}

/// Stop playback and clear the active audio stream (`app` NULL or an AppData)
pub fn audio_preview_stop(app: *mut AppData) {
    if let Some(a) = audio_of(app) {
        a.stop();
    }
}

/// Stop playback and free the player state (at exit)
pub fn audio_preview_free(app: *mut AppData) {
    let Some(a) = audio_of(app) else { return };
    a.stop();
    AUDIO.with(|c| c.replace(None));
    // SAFETY: app is an AppData
    unsafe { (*app).audio = null_mut() };
    a.controls.set_media_stream(None::<&gtk4::MediaStream>);
}

/// Pause audio playback if currently playing
pub fn audio_preview_pause(app: *mut AppData) {
    let Some(a) = audio_of(app) else { return };
    if a.current_path.borrow().is_none() {
        return;
    }
    if a.stream.is_playing() {
        a.stream.pause();
    }
}

/// Toggle play/pause state of the active audio stream
pub fn audio_preview_toggle_play(app: *mut AppData) {
    let Some(a) = audio_of(app) else { return };
    if a.current_path.borrow().is_none() {
        return;
    }
    if a.stream.is_playing() {
        a.stream.pause();
    } else {
        a.stream.play();
    }
}

const RULE: &str = "═══════════════════════════════════════════════════════════════\n";

/// The header dump of a raw view: the first 512 bytes of full in hex and
/// ASCII, after detect(bytes) when it names a format
pub(crate) fn header_dump(out: &mut Vec<u8>, full: &[u8], detect: Option<fn(&[u8]) -> Option<&'static str>>) {
    let mut buf = [0u8; 512];
    let Ok(mut f) = std::fs::File::open(path_from_bytes(full)) else {
        out.extend_from_slice(tr("[ Cannot open file for reading ]\n").as_bytes());
        return;
    };
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    let buf = &buf[..n];
    if let Some(tag_detected) = detect.and_then(|d| d(buf)) {
        out.extend_from_slice(&printf(&tr("Detected Header: %s\n\n"), &[Arg::S(tag_detected.as_bytes())]));
    }
    // %zu read as %u: n is at most 512 (an unsigned int on every platform)
    let head = tr("=== File Header Dump (first %zu bytes) ===\n").to_bytes().to_vec();
    let mut format = Vec::with_capacity(head.len());
    let mut k = 0;
    while k < head.len() {
        if head[k..].starts_with(b"%zu") {
            format.extend_from_slice(b"%u");
            k += 3;
        } else {
            format.push(head[k]);
            k += 1;
        }
    }
    out.extend_from_slice(&printf(&crate::glib::cstring(&format), &[Arg::U(n as std::ffi::c_uint)]));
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
/// (format_line: the translated "Format:" or "Container:" line, modified:
/// the "Modified:" line's format, player_hint: the line naming the player;
/// `app` an AppData with its preview widgets)
pub(crate) fn raw_header(app: *mut AppData, name: &[u8], full: &[u8], out: &mut Vec<u8>, format_line: &CStr,
                                modified_line: &CStr, player_hint: &CStr) {
    if let Some(stack) = preview_stack(app) {
        stack.set_visible_child_name("text");
    }

    // SAFETY: app is an AppData with its preview widgets
    unsafe { apply_viewer_language(app, null(), null()) };
    let (view, _) = viewer_text(app);
    view_monospace(&view, true);
    view.set_wrap_mode(gtk4::WrapMode::None);
    view_text_padding(&view);

    let st = stat_of(full);
    let size_str = glib::format_size(st.size);
    let time_str = glib::DateTime::from_unix_local(st.mtime)
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%d %H:%M:%S").ok())
        .map_or_else(|| b"-".to_vec(), |t| t.as_bytes().to_vec());

    let ext_upper = file_extension(name).to_ascii_uppercase();

    out.extend_from_slice(name);
    out.push(b'\n');
    out.extend_from_slice(RULE.as_bytes());
    // TRANSLATORS: the labels of these lines are padded to the same width
    out.extend_from_slice(&printf(&tr("File:         %s\n"), &[Arg::S(name)]));
    out.extend_from_slice(&printf(&tr("Path:         %s\n"), &[Arg::S(full)]));
    out.extend_from_slice(&printf(format_line, &[Arg::S(&ext_upper)]));
    out.extend_from_slice(&printf(&tr("Size:         %1$s (%2$s bytes)\n"),
                                  &[Arg::S(size_str.as_bytes()), Arg::S(st.size.to_string().as_bytes())]));
    out.extend_from_slice(&printf(&tr("Permissions:  0%o\n"), &[Arg::U(st.mode & 0o777)]));
    out.extend_from_slice(&printf(modified_line, &[Arg::S(&time_str)]));
    out.extend_from_slice(tr("Mode:         Text / Raw mode active\n").as_bytes());
    out.extend_from_slice(player_hint.to_bytes());
    out.extend_from_slice(RULE.as_bytes());
    out.push(b'\n');
}

/// The text of out into the viewer, the search's match forgotten (`app` an
/// AppData with its buffer)
pub(crate) fn raw_show(app: *mut AppData, out: &[u8]) {
    let (_, buffer) = viewer_text(app);
    buffer.set_text(&String::from_utf8_lossy(out));
    // SAFETY: as above
    unsafe { search_forget_viewer_match(app) };
}

fn render_audio_raw(app: *mut AppData, name: &[u8], full: &[u8]) {
    audio_preview_stop(app);
    let mut out = Vec::new();
    raw_header(app, name, full, &mut out, &tr("Format:       %s\n"), c"Modified:     %s\n",
               &tr("              Press 'm' to switch to interactive audio player\n"));
    // Read first 512 bytes for hex dump and inspection
    header_dump(&mut out, full, Some(detect_audio));
    raw_show(app, &out);
}

// --- Tags, read in a worker thread ---

/// Worker: the tags of path and their cover art
fn audio_tags_read(path: &[u8]) -> (Option<MediaTags>, Option<gtk4::gdk::Texture>) {
    let tags = media_tags_read_file(path);
    let cover = tags.as_ref()
                    .and_then(|t| t.cover.as_deref())
                    .and_then(|c| pixbuf_from_bytes(c, 480))
                    .map(|pix| texture_new_for_pixbuf(&pix));
    (tags, cover)
}

fn on_audio_tags_ready(app: *mut AppData, path: &[u8], cancellable: &gtk4::gio::Cancellable,
                              tg: Option<MediaTags>, cover: Option<gtk4::gdk::Texture>) {
    let Some(a) = audio_of(app) else { return };
    if cancellable.is_cancelled() || a.current_path.borrow().as_deref() != Some(path) {
        return;
    }
    let Some(tg) = tg else { return };
    if let Some(t) = &tg.title {
        let mut title: Vec<u8> = Vec::new();
        if let Some(artist) = &tg.artist {
            title.extend_from_slice(artist);
            title.extend_from_slice(" — ".as_bytes());
        }
        title.extend_from_slice(t);
        set_label(&a.title, &title);
    }
    let mut line: Vec<u8> = tg.album.clone().unwrap_or_default();
    if let Some(year) = &tg.year {
        if !line.is_empty() {
            line.extend_from_slice(" · ".as_bytes());
        }
        line.extend_from_slice(&year[..year.len().min(4)]);
    }
    if let Some(track) = &tg.track {
        if !line.is_empty() {
            line.extend_from_slice(" · ".as_bytes());
        }
        line.extend_from_slice(&printf(&tr("Track %s"), &[Arg::S(track)]));
    }
    if let Some(genre) = &tg.genre {
        if !line.is_empty() {
            line.extend_from_slice(" · ".as_bytes());
        }
        line.extend_from_slice(genre);
    }
    set_label(&a.tag_line, &line);
    a.tag_line.set_visible(!line.is_empty());
    if let Some(cover) = &cover {
        a.cover.set_paintable(Some(cover));
        a.cover.set_visible(true);
        a.icon.set_visible(false);
    }
    a.details.replace(Some(media_tags_technical_line(&tg)));
    a.update_metadata_label(Some(&a.stream));
}

/// app->preview_cancellable cancelled and dropped (`app` an AppData)
pub(crate) fn cancel_preview(app: *mut AppData) {
    // SAFETY: app is an AppData; its cancellable NULL or an owned reference
    let c: Option<gtk4::gio::Cancellable> = unsafe {
        let c = std::mem::replace(&mut (*app).preview_cancellable, null_mut());
        (!c.is_null()).then(|| from_glib_full(c)) // the app's reference, taken back
    };
    if let Some(c) = c {
        c.cancel();
    }
}

/// A new app->preview_cancellable (the previous one cancelled)
pub(crate) fn new_preview_cancellable(app: *mut AppData) -> gtk4::gio::Cancellable {
    cancel_preview(app);
    let cancellable = gtk4::gio::Cancellable::new();
    // SAFETY: app is an AppData; it keeps the reference
    unsafe { (*app).preview_cancellable = cancellable.clone().into_glib_ptr() };
    cancellable
}

fn read_audio_tags(app: *mut AppData, path: &[u8]) {
    let cancellable = new_preview_cancellable(app);
    let path = path.to_vec();
    let worker_path = path.clone();
    let work = gtk4::gio::spawn_blocking(move || audio_tags_read(&worker_path));
    glib::MainContext::default().spawn_local(async move {
        if let Ok((tags, cover)) = work.await {
            on_audio_tags_ready(app, &path, &cancellable, tags, cover);
        }
    });
}

/// Render audio preview (or raw info / hex dump in the raw view; `app`
/// NULL or an AppData)
pub fn render_audio_preview(app: *mut AppData, name: &[u8], full: &[u8]) {
    if app.is_null() {
        return;
    }
    crate::gtk_glue::adopt();

    cancel_preview(app);

    // SAFETY: app is an AppData
    if unsafe { preview_state_raw(app) } != 0 {
        render_audio_raw(app, name, full);
        return;
    }

    let Some(a) = audio_of(app) else { return };
    if let Some(stack) = preview_stack(app) {
        stack.set_visible_child_name("audio");
    }

    if a.current_path.borrow().as_deref() == Some(full) {
        return;
    }

    a.stop();
    a.current_path.replace(Some(full.to_vec()));

    set_label(&a.title, name);
    a.status.set_text("");
    a.status.set_visible(false);
    a.cover.clear();
    a.cover.set_visible(false);
    a.icon.set_visible(true);
    a.tag_line.set_visible(false);

    a.update_metadata_label(None);
    read_audio_tags(app, full);

    if let Some(file) = a.stream.downcast_ref::<gtk4::MediaFile>() {
        file.set_file(Some(&gtk4::gio::File::for_path(path_from_bytes(full))));
    }
}
