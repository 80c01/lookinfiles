//! Unit tests of video (rust/lookin/src/media/video.rs): the page built in
//! the preview stack (title, metadata line, status, track menu, a GtkVideo
//! over the session's stream); a file rendered: its name, its metadata
//! line, the same file again; the raw view (details, the hex dump; a
//! missing file); stop, free, the API on NULL; the seek keys refused
//! without a file. With GStreamer, on files made by the test (silent): a
//! movie, a clip without sound, a tone (what the stream has), played,
//! paused, toggled; the tone's tags (title, technical line); the seek keys
//! (5 s, held to the start and the end; refused with a modifier, another
//! key, another kind, the raw view); the playback warning of a text named
//! .mkv (a seek key taken on it). Needs a display: skipped without one.

use crate::support::app::app_new;
use crate::support::display::{no_display, window};
use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
use crate::support::{borrowed, cstr, iterate, owned, setenv, skip, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init, video_preview_pause,
                           video_preview_seek_key, video_preview_stop, video_preview_toggle_play};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_detected, preview_state_set_raw};
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "video",
    display: true,
    cases: &[("page", page), ("raw", raw), ("play", play)],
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
    let dir = tmp_dir("test-video-XXXXXX").to_str().unwrap().to_string();
    let notes = format!("{dir}/notes.mkv");
    // (the C ignored failures here)
    let _ = std::fs::write(&notes, "These are notes,\x7f not a video.\n");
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
        video_preview_init(app);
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
        video_preview_free(f.app);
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
    // SAFETY: the page's GtkVideo
    unsafe { g::gtk_video_get_media_stream(find_named(f.stack, "video-player").cast()) }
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
        render_video_preview(app, n.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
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

fn media_file(f: &Fixture) -> *mut gtk4::gio::ffi::GFile {
    // SAFETY: the page's stream is a GtkMediaFile
    unsafe { g::gtk_media_file_get_file(stream_of(f).cast()) }
}

/// The base name of the stream's file
fn file_of(f: &Fixture) -> Option<String> {
    let file = media_file(f);
    // SAFETY: a GFile; the name handed over
    unsafe { if file.is_null() { None } else { owned(gtk4::gio::ffi::g_file_get_basename(file)) } }
}

fn playing(f: &Fixture) -> bool {
    // SAFETY: the card's stream
    unsafe { g::gtk_media_stream_get_playing(stream_of(f)) != 0 }
}

use lookin::core::file_types::{FILE_KIND_IMAGE, FILE_KIND_VIDEO};

use gtk4::gdk::ffi as gdk;

fn detected(f: &Fixture, kind: std::ffi::c_int) {
    // SAFETY: the app
    unsafe { preview_state_set_detected(f.app, kind, std::ptr::null(), std::ptr::null()) };
}

fn seek_key(app: *mut AppData, key: std::ffi::c_int, state: gdk::GdkModifierType) -> bool {
    // SAFETY: app is NULL or an AppData
    unsafe { video_preview_seek_key(app, key as u32, state) != 0 }
}

fn page() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    // SAFETY: the fixture's widgets
    unsafe {
        assert!(!(*f.app).video.is_null());
        assert_eq!(label_of(&f, "video-title"), "Video Preview");
        assert!(!visible(find_named(f.stack, "video-status")));
        let video = find_named(f.stack, "video-player");
        assert!(g::gtk_video_get_autoplay(video.cast()) == 0);
        assert!(g::gtk_video_get_loop(video.cast()) == 0);
        assert!(gobject::g_type_check_instance_is_a(stream_of(&f).cast(), g::gtk_media_file_get_type()) != 0);
    }
    // No file: nothing to seek
    detected(&f, FILE_KIND_VIDEO as std::ffi::c_int);
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, 0));

    let notes = path_of("notes.mkv");
    render(f.app, Some("notes.mkv"), Some(&notes));
    assert_eq!(stack_page(&f).as_deref(), Some("video"));
    // SAFETY: the app
    assert!(!unsafe { (*f.app).preview_cancellable }.is_null());
    assert_eq!(label_of(&f, "video-title"), "notes.mkv");
    assert!(label_of(&f, "video-meta").starts_with("MKV  •  "));
    assert!(label_of(&f, "video-meta").ends_with("  •  [press m for details]"));
    assert_eq!(file_of(&f).as_deref(), Some("notes.mkv"));
    // The same file again, by another name: kept as it is
    render(f.app, Some("Other"), Some(&notes));
    assert_eq!(label_of(&f, "video-title"), "notes.mkv");

    // Stopped: no file; freed: the API does nothing
    // SAFETY: the app
    unsafe { video_preview_stop(f.app) };
    assert!(media_file(&f).is_null());
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, 0));
    // SAFETY: the app; NULL and a bare app are allowed
    unsafe {
        video_preview_free(f.app);
        assert!((*f.app).video.is_null());
        video_preview_free(f.app);
        video_preview_stop(f.app);
        video_preview_pause(f.app);
        video_preview_toggle_play(f.app);
    }
    assert!(!seek_key(f.app, gdk::GDK_KEY_Left, 0));
    render(f.app, Some("notes.mkv"), Some(&notes));
    render(null_mut(), Some("notes.mkv"), Some(&notes));
    render(f.app, None, Some(&notes));
    render(f.app, Some("notes.mkv"), None);
    // SAFETY: NULL and a bare app are allowed
    unsafe {
        video_preview_init(null_mut());
        assert!(!seek_key(null_mut(), gdk::GDK_KEY_Left, 0));
        let bare = app_new();
        video_preview_init(bare);
        assert!((*bare).video.is_null());
        glib::g_free(bare.cast());
    }
    fixture_free(&f);
}

fn raw() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    let notes = path_of("notes.mkv");
    render(f.app, Some("notes.mkv"), Some(&notes));
    // SAFETY: the app
    unsafe { preview_state_set_raw(f.app, 1) };
    render(f.app, Some("Notes.MKV"), Some(&notes));
    assert!(media_file(&f).is_null());
    assert_eq!(stack_page(&f).as_deref(), Some("text"));
    // SAFETY: the text view
    assert!(unsafe { g::gtk_text_view_get_monospace((*f.app).text_view.cast()) } != 0);
    let text = buffer_text(&f);
    assert!(text.starts_with("Notes.MKV\n═══"));
    assert!(text.contains(&format!("\nPath:         {notes}\n")));
    assert!(text.contains("\nContainer:    MKV\n"));
    assert!(text.contains("\nPermissions:  0644\n")); // not its sticky bit
    assert!(text.contains("\nModified:     "));
    assert!(text.contains("\n              Press 'm' to switch to interactive video player\n"));
    assert!(!text.contains("Detected Header"));
    assert!(text.contains(
        "=== File Header Dump (first 31 bytes) ===\n\
         00000000  54 68 65 73 65 20 61 72  65 20 6e 6f 74 65 73 2c  |These are notes,|\n\
         00000010  7f 20 6e 6f 74 20 61 20  76 69 64 65 6f 2e 0a     |. not a video..|\n"
    ));
    let missing = path_of("missing.mkv");
    render(f.app, Some("missing.mkv"), Some(&missing));
    let text = buffer_text(&f);
    assert!(text.ends_with("[ Cannot open file for reading ]\n"));
    // No seek in the raw view
    detected(&f, FILE_KIND_VIDEO as std::ffi::c_int);
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, 0));
    // SAFETY: the app
    unsafe { preview_state_set_raw(f.app, 0) };
    render(f.app, Some("notes.mkv"), Some(&notes));
    assert_eq!(stack_page(&f).as_deref(), Some("video"));
    assert!(!media_file(&f).is_null());
    fixture_free(&f);
}

fn poll_until(f: &Fixture, cond: impl Fn(&Fixture) -> bool) -> bool {
    let end = now() + 10_000_000;
    while !cond(f) && now() < end {
        idle();
    }
    cond(f)
}

fn prepared(f: &Fixture) -> bool {
    // SAFETY: the page's stream
    unsafe { g::gtk_media_stream_is_prepared(stream_of(f)) != 0 }
}

fn not_seeking(f: &Fixture) -> bool {
    // SAFETY: the page's stream
    unsafe { g::gtk_media_stream_is_seeking(stream_of(f)) == 0 }
}

fn status_shown(f: &Fixture) -> bool {
    visible(find_named(f.stack, "video-status"))
}

fn render_wait(f: &Fixture, name: &str, what: &str) {
    render(f.app, Some(name), Some(&path_of(name)));
    assert!(poll_until(f, prepared));
    assert!(poll_until(f, |f| label_of(f, "video-meta").contains(what)));
}

fn title_tagged(f: &Fixture) -> bool {
    label_of(f, "video-title") == "Tone" && label_of(f, "video-meta").starts_with("Vorbis")
}

fn play() {
    if no_display() {
        return;
    }
    if !media_test_init() {
        skip("no GStreamer or no plugins to make the media files");
        return;
    }
    for k in [MediaTestKind::Movie, MediaTestKind::Clip, MediaTestKind::Tone] {
        if DIR.with_borrow(|d| media_test_make(d, k)).is_none() {
            skip("the media files could not be made");
            return;
        }
    }
    let f = fixture_init();
    let s = stream_of(&f);
    render_wait(&f, "clip.mkv", "  •  Video only  •  ");
    render_wait(&f, "tone.ogg", "  •  Audio only  •  ");
    // Its tags: the title, the technical line holding the duration (not
    // added again)
    assert!(poll_until(&f, title_tagged));
    assert!(label_of(&f, "video-meta").starts_with("Vorbis"));
    assert!(!label_of(&f, "video-meta").contains("  •  00:03"));
    render_wait(&f, "movie.mkv", "  •  Video / Audio  •  ");
    // SAFETY: the page's stream and the app
    unsafe {
        assert_eq!(g::gtk_media_stream_get_duration(s), 4000000);
        video_preview_toggle_play(f.app);
        assert!(playing(&f));
        video_preview_pause(f.app);
        assert!(!playing(&f));
        video_preview_toggle_play(f.app);
        video_preview_toggle_play(f.app);
        assert!(!playing(&f));
    }
    assert!(poll_until(&f, not_seeking));

    // The seek keys: 5 s, held to the end and the start
    detected(&f, FILE_KIND_VIDEO as std::ffi::c_int);
    assert!(seek_key(f.app, gdk::GDK_KEY_Right, 0));
    assert!(poll_until(&f, not_seeking));
    // SAFETY: the page's stream
    assert_eq!(unsafe { g::gtk_media_stream_get_timestamp(s) }, 4000000);
    assert!(seek_key(f.app, gdk::GDK_KEY_Left, gdk::GDK_BUTTON1_MASK));
    assert!(poll_until(&f, not_seeking));
    // SAFETY: the page's stream
    assert_eq!(unsafe { g::gtk_media_stream_get_timestamp(s) }, 0);
    // Refused: modifiers, other keys, another kind
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, gdk::GDK_CONTROL_MASK));
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, gdk::GDK_ALT_MASK));
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, gdk::GDK_SHIFT_MASK));
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, gdk::GDK_SUPER_MASK));
    assert!(!seek_key(f.app, gdk::GDK_KEY_Up, 0));
    detected(&f, FILE_KIND_IMAGE as std::ffi::c_int);
    assert!(!seek_key(f.app, gdk::GDK_KEY_Right, 0));

    // Not a video: the warning, hidden with the next file
    render(f.app, Some("notes.mkv"), Some(&path_of("notes.mkv")));
    assert!(poll_until(&f, status_shown));
    assert!(label_of(&f, "video-status").starts_with("Media playback warning: "));
    assert!(label_of(&f, "video-status").ends_with(" (press 'm' to inspect raw file details)"));
    // A seek key on it (cannot seek): taken all the same
    detected(&f, FILE_KIND_VIDEO as std::ffi::c_int);
    assert!(seek_key(f.app, gdk::GDK_KEY_Right, 0));
    render(f.app, Some("clip.mkv"), Some(&path_of("clip.mkv")));
    assert!(!visible(find_named(f.stack, "video-status")));
    fixture_free(&f);
}
