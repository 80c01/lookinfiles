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

use crate::support::app::{app_new, keep, spin};
use crate::support::display::no_display;
use crate::support::gui::{buffer_text as text_of, named, to, visible, window};
use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
use crate::support::{poll, setenv, skip, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{gdk, gio, Widget};
use lookin::core::app_types::App;
use lookin::core::file_types::{FILE_KIND_IMAGE, FILE_KIND_VIDEO};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init, video_preview_pause, video_preview_ready,
                           video_preview_seek_key, video_preview_stop, video_preview_toggle_play};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_raw, set_detected};
use std::cell::RefCell;
use std::ffi::c_int;
use std::os::unix::fs::PermissionsExt;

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

struct Fixture {
    app: App,
    win: gtk4::Window,
    stack: gtk4::Stack,
}

fn fixture_init() -> Fixture {
    let app = app_new();
    let stack = gtk4::Stack::new();
    let view = gtk4::TextView::new();
    stack.add_named(&view, Some("text"));
    app.preview_stack.set(Some(stack.upcast_ref()));
    app.text_view.set(Some(view.upcast_ref()));
    app.buffer.set(Some(&keep(view.buffer())));
    video_preview_init(app);
    let win = window(&stack);
    app.window.set(Some(&win));
    let f = Fixture { app, win, stack };
    stream_of(&f).set_muted(true);
    f
}

/// The widget of the page of that name
fn part(f: &Fixture, name: &str) -> Widget {
    named(&f.stack, name).unwrap_or_else(|| panic!("no {name}"))
}

/// The file of the player
fn media_file(f: &Fixture) -> Option<gio::File> {
    stream_of(f).file()
}

fn fixture_free(f: &Fixture) {
    video_preview_free(f.app);
    if let Some(reading) = f.app.preview_cancellable.get() {
        reading.cancel();
    }
    spin(50);
    f.app.preview_cancellable.clear();
    preview_state_free(f.app);
    f.win.destroy();
    spin(20);
}

fn label_of(f: &Fixture, name: &str) -> String {
    to::<gtk4::Label>(part(f, name)).label().into()
}

fn stream_of(f: &Fixture) -> gtk4::MediaFile {
    let video: gtk4::Video = to(part(f, "video-player"));
    video.media_stream().and_downcast().expect("a media file")
}

fn path_of(name: &str) -> String {
    DIR.with_borrow(|d| format!("{d}/{name}"))
}

fn buffer_text(f: &Fixture) -> String {
    text_of(&f.app.buffer.get().unwrap(), false)
}

fn render(app: App, name: &str, full: &str) {
    render_video_preview(app, name.as_bytes(), full.as_bytes());
}

fn stack_page(f: &Fixture) -> Option<String> {
    f.stack.visible_child_name().map(Into::into)
}

/// The base name of the stream's file
fn file_of(f: &Fixture) -> Option<String> {
    Some(media_file(f)?.basename()?.to_str()?.to_string())
}

fn playing(f: &Fixture) -> bool {
    stream_of(f).is_playing()
}

fn detected(f: &Fixture, kind: c_int) {
    set_detected(f.app, kind, None, None);
}

fn seek_key(app: App, key: c_int, state: gdk::ffi::GdkModifierType) -> bool {
    video_preview_seek_key(app, key as u32, state)
}

fn page() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    assert!(video_preview_ready(f.app));
    assert_eq!(label_of(&f, "video-title"), "Video Preview");
    assert!(!visible(part(&f, "video-status")));
    let video: gtk4::Video = to(part(&f, "video-player"));
    assert!(!video.is_autoplay());
    assert!(!video.is_loop());
    // No file: nothing to seek
    detected(&f, FILE_KIND_VIDEO as c_int);
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, 0));

    let notes = path_of("notes.mkv");
    render(f.app, "notes.mkv", &notes);
    assert_eq!(stack_page(&f).as_deref(), Some("video"));
    assert!(f.app.preview_cancellable.is_set());
    assert_eq!(label_of(&f, "video-title"), "notes.mkv");
    assert!(label_of(&f, "video-meta").starts_with("MKV  •  "));
    assert!(label_of(&f, "video-meta").ends_with("  •  [press m for details]"));
    assert_eq!(file_of(&f).as_deref(), Some("notes.mkv"));
    // The same file again, by another name: kept as it is
    render(f.app, "Other", &notes);
    assert_eq!(label_of(&f, "video-title"), "notes.mkv");

    // Stopped: no file; freed: the API does nothing
    video_preview_stop(f.app);
    assert!(media_file(&f).is_none());
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, 0));
    // (the app; NULL and a bare app are allowed)
    video_preview_free(f.app);
    assert!(!video_preview_ready(f.app));
    video_preview_free(f.app);
    video_preview_stop(f.app);
    video_preview_pause(f.app);
    video_preview_toggle_play(f.app);
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Left, 0));
    render(f.app, "notes.mkv", &notes);
    // (NULL and a bare app are allowed)
    let bare = app_new();
    video_preview_init(bare);
    assert!(!video_preview_ready(bare));
    fixture_free(&f);
}

fn raw() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    let notes = path_of("notes.mkv");
    render(f.app, "notes.mkv", &notes);
    preview_state_set_raw(f.app, 1);
    render(f.app, "Notes.MKV", &notes);
    assert!(media_file(&f).is_none());
    assert_eq!(stack_page(&f).as_deref(), Some("text"));
    assert!(f.app.text_view.get().and_downcast::<gtk4::TextView>().unwrap().is_monospace());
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
    render(f.app, "missing.mkv", &missing);
    let text = buffer_text(&f);
    assert!(text.ends_with("[ Cannot open file for reading ]\n"));
    // No seek in the raw view
    detected(&f, FILE_KIND_VIDEO as c_int);
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, 0));
    preview_state_set_raw(f.app, 0);
    render(f.app, "notes.mkv", &notes);
    assert_eq!(stack_page(&f).as_deref(), Some("video"));
    assert!(media_file(&f).is_some());
    fixture_free(&f);
}

fn poll_until(f: &Fixture, cond: impl Fn(&Fixture) -> bool) -> bool {
    poll(|| cond(f))
}

fn prepared(f: &Fixture) -> bool {
    stream_of(f).is_prepared()
}

fn not_seeking(f: &Fixture) -> bool {
    !stream_of(f).is_seeking()
}

fn status_shown(f: &Fixture) -> bool {
    visible(part(f, "video-status"))
}

fn render_wait(f: &Fixture, name: &str, what: &str) {
    render(f.app, name, &path_of(name));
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
    assert_eq!(s.duration(), 4000000);
    video_preview_toggle_play(f.app);
    assert!(playing(&f));
    video_preview_pause(f.app);
    assert!(!playing(&f));
    video_preview_toggle_play(f.app);
    video_preview_toggle_play(f.app);
    assert!(!playing(&f));
    assert!(poll_until(&f, not_seeking));

    // The seek keys: 5 s, held to the end and the start
    detected(&f, FILE_KIND_VIDEO as c_int);
    assert!(seek_key(f.app, gdk::ffi::GDK_KEY_Right, 0));
    assert!(poll_until(&f, not_seeking));
    assert_eq!(s.timestamp(), 4000000);
    assert!(seek_key(f.app, gdk::ffi::GDK_KEY_Left, gdk::ffi::GDK_BUTTON1_MASK));
    assert!(poll_until(&f, not_seeking));
    assert_eq!(s.timestamp(), 0);
    // Refused: modifiers, other keys, another kind
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, gdk::ffi::GDK_CONTROL_MASK));
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, gdk::ffi::GDK_ALT_MASK));
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, gdk::ffi::GDK_SHIFT_MASK));
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, gdk::ffi::GDK_SUPER_MASK));
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Up, 0));
    detected(&f, FILE_KIND_IMAGE as c_int);
    assert!(!seek_key(f.app, gdk::ffi::GDK_KEY_Right, 0));

    // Not a video: the warning, hidden with the next file
    render(f.app, "notes.mkv", &path_of("notes.mkv"));
    assert!(poll_until(&f, status_shown));
    assert!(label_of(&f, "video-status").starts_with("Media playback warning: "));
    assert!(label_of(&f, "video-status").ends_with(" (press 'm' to inspect raw file details)"));
    // A seek key on it (cannot seek): taken all the same
    detected(&f, FILE_KIND_VIDEO as c_int);
    assert!(seek_key(f.app, gdk::ffi::GDK_KEY_Right, 0));
    render(f.app, "clip.mkv", &path_of("clip.mkv"));
    assert!(!visible(part(&f, "video-status")));
    fixture_free(&f);
}
