//! Unit tests of audio (rust/lookin/src/media/audio.rs): the card built in
//! the preview stack; an MP3 made by hand (ID3 tags, a cover, no audio):
//! its title, tag line, cover, metadata line; the raw view (details, the
//! header detected, the hex dump; a missing file); stop, free, the API on
//! NULL. With GStreamer, on an Ogg tone made by the test (silent): played,
//! paused, toggled, the playback error of the MP3 without audio. Needs a
//! display: skipped without one.

use crate::support::app::app_new;
use crate::support::display::{no_display, window};
use crate::support::media_test_files::{media_test_init, media_test_make, media_test_mp3, MediaTestKind};
use crate::support::{borrowed, cstr, iterate, owned, setenv, skip, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::media::audio::{audio_preview_free, audio_preview_init, audio_preview_pause, audio_preview_stop,
                           audio_preview_toggle_play, render_audio_preview};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_raw};
use std::cell::RefCell;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "audio",
    display: true,
    cases: &[("card", card), ("raw", raw), ("play", play)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    media_test_init(); // a silent GStreamer, when there is one
    let dir = tmp_dir("test-audio-XXXXXX").to_str().unwrap().to_string();
    media_test_mp3(&format!("{dir}/song.mp3"), true);
    media_test_mp3(&format!("{dir}/plain.mp3"), false);
    let notes = format!("{dir}/notes.mp3");
    // (the C ignored failures here)
    let _ = std::fs::write(&notes, "These are notes,\x7f not a song.\n");
    let _ = std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(0o1644));
    DIR.set(dir);
}

fn fini() {
    let dir = DIR.with_borrow(|d| d.clone());
    let ok = std::process::Command::new("rm").args(["-rf", &dir]).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        eprintln!("{dir} not removed");
    }
}

type W = *mut g::GtkWidget;

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn idle() {
    if !iterate(false) {
        // SAFETY: a plain GLib call
        unsafe { glib::g_usleep(1000) };
    }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        idle();
    }
}

fn find_named(root: W, name: &str) -> W {
    if root.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget tree
    unsafe {
        if borrowed(g::gtk_widget_get_name(root)) == Some(name) {
            return root;
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_named(c, name);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

struct Fixture {
    app: *mut AppData,
    win: W,
    stack: W,
}

fn fixture_init() -> Fixture {
    let app = app_new();
    // SAFETY: a zeroed AppData given its preview widgets, GTK started
    unsafe {
        let stack = g::gtk_stack_new();
        let view = g::gtk_text_view_new();
        g::gtk_stack_add_named(stack.cast(), view, c"text".as_ptr());
        (*app).preview_stack = stack.cast();
        (*app).text_view = view.cast();
        (*app).buffer = g::gtk_text_view_get_buffer(view.cast()).cast();
        audio_preview_init(app);
        let win = window(stack);
        (*app).window = win.cast();
        let f = Fixture { app, win, stack };
        g::gtk_media_stream_set_muted(stream_of(&f), 1);
        f
    }
}

fn fixture_free(f: &Fixture) {
    // SAFETY: the fixture's app and window
    unsafe {
        audio_preview_free(f.app);
        if !(*f.app).preview_cancellable.is_null() {
            gtk4::gio::ffi::g_cancellable_cancel((*f.app).preview_cancellable.cast());
        }
        spin(50);
        if !(*f.app).preview_cancellable.is_null() {
            gobject::g_object_unref((*f.app).preview_cancellable.cast());
            (*f.app).preview_cancellable = null_mut();
        }
        preview_state_free(f.app);
        g::gtk_window_destroy(f.win.cast());
        spin(20);
        glib::g_free(f.app.cast());
    }
}

fn label_of(f: &Fixture, name: &str) -> String {
    // SAFETY: a label of the card
    unsafe { borrowed(g::gtk_label_get_label(find_named(f.stack, name).cast())).unwrap_or("(null)").to_string() }
}

fn stream_of(f: &Fixture) -> *mut g::GtkMediaStream {
    let controls = find_named(f.stack, "audio-controls");
    // SAFETY: the card's media controls
    unsafe { g::gtk_media_controls_get_media_stream(controls.cast()) }
}

/// Spin until the label name is text (at most 10 s)
fn poll_label(f: &Fixture, name: &str, text: &str) {
    let end = now() + 10_000_000;
    while label_of(f, name) != text && now() < end {
        idle();
    }
    assert_eq!(label_of(f, name), text);
}

fn path_of(name: &str) -> String {
    DIR.with_borrow(|d| format!("{d}/{name}"))
}

fn buffer_text(f: &Fixture) -> String {
    // SAFETY: the app's buffer; the text handed over
    unsafe {
        let mut a = std::mem::zeroed::<g::GtkTextIter>();
        let mut b = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_bounds((*f.app).buffer.cast(), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text((*f.app).buffer.cast(), &a, &b, 0)).unwrap()
    }
}

fn render(app: *mut AppData, name: Option<&str>, full: Option<&str>) {
    let (n, p) = (name.map(cstr), full.map(cstr));
    // SAFETY: app is NULL or an AppData; the strings NULL or live
    unsafe {
        render_audio_preview(app, n.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                             p.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))
    };
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn stack_page(f: &Fixture) -> Option<String> {
    // SAFETY: the stack
    unsafe { borrowed(g::gtk_stack_get_visible_child_name(f.stack.cast())).map(str::to_string) }
}

fn file_of(f: &Fixture) -> *mut gtk4::gio::ffi::GFile {
    // SAFETY: the card's stream is a GtkMediaFile
    unsafe { g::gtk_media_file_get_file(stream_of(f).cast()) }
}

fn playing(f: &Fixture) -> bool {
    // SAFETY: the card's stream
    unsafe { g::gtk_media_stream_get_playing(stream_of(f)) != 0 }
}

fn card() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    // SAFETY: the fixture's widgets
    unsafe {
        assert!(!(*f.app).audio.is_null());
        let card = find_named(f.stack, "audio-card");
        assert!(!card.is_null());
        assert_eq!(label_of(&f, "audio-title"), "Audio Preview");
        assert!(!visible(find_named(f.stack, "audio-status")));
        assert!(!visible(find_named(f.stack, "audio-tags")));
        assert_eq!(g::gtk_image_get_pixel_size(find_named(f.stack, "audio-icon").cast()), 64);
        assert!(gobject::g_type_check_instance_is_a(stream_of(&f).cast(), g::gtk_media_file_get_type()) != 0);
    }

    // Tags and cover read in a thread
    let song = path_of("song.mp3");
    render(f.app, Some("song.mp3"), Some(&song));
    assert_eq!(stack_page(&f).as_deref(), Some("audio"));
    // SAFETY: the app
    assert!(!unsafe { (*f.app).preview_cancellable }.is_null());
    assert_eq!(label_of(&f, "audio-title"), "song.mp3");
    poll_label(&f, "audio-title", "Band — Song");
    let tags = find_named(f.stack, "audio-tags");
    assert!(visible(tags));
    assert_eq!(label_of(&f, "audio-tags"), "Record · 2024 · Track 3/12 · Jazz");
    let icon = find_named(f.stack, "audio-icon");
    // SAFETY: the card's widgets
    let cover = unsafe { g::gtk_widget_get_next_sibling(icon) };
    assert!(!visible(icon));
    assert!(visible(cover));
    // SAFETY: the cover image and its paintable
    unsafe {
        let p = g::gtk_image_get_paintable(cover.cast());
        assert_eq!(gtk4::gdk::ffi::gdk_paintable_get_intrinsic_width(p), 30);
        assert_eq!(gtk4::gdk::ffi::gdk_paintable_get_intrinsic_height(p), 20);
    }
    let meta = label_of(&f, "audio-meta");
    assert!(meta.ends_with("  •  [press m for details]"));
    // SAFETY: the stream's file; the path handed over
    let got = unsafe { owned(gtk4::gio::ffi::g_file_get_path(file_of(&f))) };
    assert_eq!(got.as_deref(), Some(song.as_str()));
    // Rendered again: nothing changes
    render(f.app, Some("other name"), Some(&song));
    assert_eq!(label_of(&f, "audio-title"), "Band — Song");

    // No album, no cover: the icon back
    let plain = path_of("plain.mp3");
    render(f.app, Some("plain.mp3"), Some(&plain));
    assert!(visible(icon));
    assert!(!visible(cover));
    assert!(!visible(tags));
    poll_label(&f, "audio-tags", "2024 · Track 3/12 · Jazz");
    assert!(visible(icon));

    // Stopped: no file
    // SAFETY: the app
    unsafe { audio_preview_stop(f.app) };
    assert!(file_of(&f).is_null());
    // SAFETY: the app
    unsafe { audio_preview_toggle_play(f.app) };
    assert!(!playing(&f));

    // Freed: the API does nothing
    // SAFETY: the app; NULL and a bare app are allowed
    unsafe {
        audio_preview_free(f.app);
        assert!((*f.app).audio.is_null());
        audio_preview_free(f.app);
        audio_preview_stop(f.app);
        audio_preview_pause(f.app);
        audio_preview_toggle_play(f.app);
    }
    render(f.app, Some("song.mp3"), Some(&song));
    render(null_mut(), Some("song.mp3"), Some(&song));
    render(f.app, None, Some(&song));
    render(f.app, Some("song.mp3"), None);
    // SAFETY: NULL and a bare app are allowed
    unsafe {
        audio_preview_init(null_mut());
        let bare = app_new();
        audio_preview_init(bare);
        assert!((*bare).audio.is_null());
        glib::g_free(bare.cast());
    }
    fixture_free(&f);
}

fn raw() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    let song = path_of("song.mp3");
    render(f.app, Some("song.mp3"), Some(&song));
    // SAFETY: the app
    unsafe { preview_state_set_raw(f.app, 1) };
    render(f.app, Some("Song.MP3"), Some(&song));
    // The player stopped, the text page shown
    assert!(file_of(&f).is_null());
    assert_eq!(stack_page(&f).as_deref(), Some("text"));
    // SAFETY: the text view
    unsafe {
        assert!(g::gtk_text_view_get_wrap_mode((*f.app).text_view.cast()) == 0);
        assert!(g::gtk_text_view_get_monospace((*f.app).text_view.cast()) != 0);
    }
    let text = buffer_text(&f);
    assert!(text.starts_with("Song.MP3\n═══"));
    assert!(text.contains(&format!("Path:         {song}\n")));
    assert!(text.contains("\nFile:         Song.MP3\n"));
    assert!(text.contains("\nFormat:       MP3\n"));
    let st = std::fs::metadata(&song).unwrap();
    // SAFETY: a plain GLib call; the text handed over
    let size = unsafe { owned(glib::g_format_size(st.size())) }.unwrap();
    assert!(text.contains(&format!("\nSize:         {size} ({} bytes)\n", st.size() as i64)));
    assert!(text.contains(&format!("\nPermissions:  0{:o}\n", st.mode() & 0o777)));
    assert!(text.contains("\nModified:     "));
    assert!(text.contains("\nMode:         Text / Raw mode active\n              Press 'm' to switch to interactive audio player\n"));
    assert!(text.contains("Detected Header: ID3v2 header (MP3 audio)\n\n"));
    assert!(text.contains("=== File Header Dump (first 512 bytes) ===\n00000000  49 44 33 03 00 00 00 00  "));
    // The last line: 512 = 32 lines of 16
    assert!(text.contains("\n000001f0  "));
    assert!(!text.contains("\n00000200  "));
    // A short file: the last line padded
    let notes = path_of("notes.mp3");
    render(f.app, Some("notes.mp3"), Some(&notes));
    let text = buffer_text(&f);
    assert!(!text.contains("Detected Header"));
    assert!(text.contains(
        "(first 30 bytes) ===\n\
         00000000  54 68 65 73 65 20 61 72  65 20 6e 6f 74 65 73 2c  |These are notes,|\n\
         00000010  7f 20 6e 6f 74 20 61 20  73 6f 6e 67 2e 0a        |. not a song..|\n"
    ));
    // Its sticky bit is not a permission
    assert!(text.contains("\nPermissions:  0644\n"));
    // A WAVE header
    let wave = path_of("head.wav");
    // (the C ignored a failure here)
    let _ = std::fs::write(&wave, b"RIFF\x24\0\0\0WAVEfmt ");
    render(f.app, Some("head.wav"), Some(&wave));
    let text = buffer_text(&f);
    assert!(text.contains("\nDetected Header: RIFF WAVE container\n\n"));
    // A missing file
    let missing = path_of("missing.mp3");
    render(f.app, Some("missing.mp3"), Some(&missing));
    let text = buffer_text(&f);
    assert!(text.ends_with("[ Cannot open file for reading ]\n"));
    assert!(text.contains("\nSize:         0 bytes (0 bytes)\n"));
    // Back to the player
    // SAFETY: the app
    unsafe { preview_state_set_raw(f.app, 0) };
    render(f.app, Some("song.mp3"), Some(&song));
    assert_eq!(stack_page(&f).as_deref(), Some("audio"));
    assert!(!file_of(&f).is_null());
    fixture_free(&f);
}

fn play() {
    if no_display() {
        return;
    }
    if !media_test_init() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    let Some(tone) = DIR.with_borrow(|d| media_test_make(d, MediaTestKind::Tone)) else {
        skip("the media files could not be made");
        return;
    };
    let f = fixture_init();
    render(f.app, Some("tone.ogg"), Some(&tone));
    let s = stream_of(&f);
    let end = now() + 10_000_000;
    // SAFETY: the card's stream
    let prepared = || unsafe { g::gtk_media_stream_is_prepared(s) != 0 };
    while !prepared() && now() < end {
        idle();
    }
    assert!(prepared());
    poll_label(&f, "audio-title", "Lookin — Tone");
    poll_label(&f, "audio-tags", "Tests");
    assert!(label_of(&f, "audio-meta").starts_with("Vorbis"));
    // SAFETY: the app
    unsafe {
        audio_preview_toggle_play(f.app);
        assert!(playing(&f));
        audio_preview_pause(f.app);
        assert!(!playing(&f));
        audio_preview_toggle_play(f.app);
        assert!(playing(&f));
        audio_preview_toggle_play(f.app);
        assert!(!playing(&f));
        audio_preview_pause(f.app);
        assert!(!playing(&f));
    }

    // No audio in it: the warning
    let song = path_of("song.mp3");
    render(f.app, Some("song.mp3"), Some(&song));
    let status = find_named(f.stack, "audio-status");
    assert!(!visible(status));
    let end = now() + 10_000_000;
    while !visible(status) && now() < end {
        idle();
    }
    assert!(visible(status));
    assert!(label_of(&f, "audio-status").starts_with("Media playback warning: "));
    assert!(label_of(&f, "audio-status").ends_with(" (press 'm' to inspect raw file details)"));
    // Another file: the warning hidden
    render(f.app, Some("tone.ogg"), Some(&tone));
    assert!(!visible(status));
    fixture_free(&f);
}
