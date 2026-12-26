//! Unit tests of audio (rust/lookin/src/media/audio.rs): the card built in
//! the preview stack; an MP3 made by hand (ID3 tags, a cover, no audio):
//! its title, tag line, cover, metadata line; the raw view (details, the
//! header detected, the hex dump; a missing file); stop, free, the API on
//! NULL. With GStreamer, on an Ogg tone made by the test (silent): played,
//! paused, toggled, the playback error of the MP3 without audio. Needs a
//! display: skipped without one.

use crate::support::app::{app_new, keep, spin};
use crate::support::display::no_display;
use crate::support::gui::{buffer_text as text_of, named, next, to, visible, window};
use crate::support::media_test_files::{media_test_init, media_test_make, media_test_mp3, MediaTestKind};
use crate::support::{poll, setenv, skip, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{gio, glib, Widget};
use lookin::core::app_types::App;
use lookin::media::audio::{
    audio_preview_free, audio_preview_init, audio_preview_pause, audio_preview_ready, audio_preview_stop,
    audio_preview_toggle_play, render_audio_preview,
};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_raw};
use std::cell::RefCell;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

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
    app.preview.stack.set(Some(&stack));
    app.preview.text_view.set(Some(&view));
    app.preview.buffer.set(Some(&keep(view.buffer())));
    audio_preview_init(app);
    let win = window(&stack);
    app.frame.window.set(Some(&win));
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
    audio_preview_free(f.app);
    if let Some(reading) = f.app.preview.cancellable.get() {
        reading.cancel();
    }
    spin(50);
    f.app.preview.cancellable.clear();
    preview_state_free(f.app);
    f.win.destroy();
    spin(20);
}

fn label_of(f: &Fixture, name: &str) -> String {
    to::<gtk4::Label>(part(f, name)).label().into()
}

fn stream_of(f: &Fixture) -> gtk4::MediaFile {
    let controls: gtk4::MediaControls = to(part(f, "audio-controls"));
    controls.media_stream().and_downcast().expect("a media file")
}

/// Spin until the label name is text (at most 10 s)
fn poll_label(f: &Fixture, name: &str, text: &str) {
    poll(|| label_of(f, name) == text);
    assert_eq!(label_of(f, name), text);
}

fn path_of(name: &str) -> String {
    DIR.with_borrow(|d| format!("{d}/{name}"))
}

fn buffer_text(f: &Fixture) -> String {
    text_of(&f.app.preview.buffer.get().unwrap(), false)
}

fn render(app: App, name: &str, full: &str) {
    render_audio_preview(app, name.as_bytes(), full.as_bytes());
}

fn stack_page(f: &Fixture) -> Option<String> {
    f.stack.visible_child_name().map(Into::into)
}

fn playing(f: &Fixture) -> bool {
    stream_of(f).is_playing()
}

fn card() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    assert!(audio_preview_ready(f.app));
    part(&f, "audio-card");
    assert_eq!(label_of(&f, "audio-title"), "Audio Preview");
    assert!(!visible(part(&f, "audio-status")));
    assert!(!visible(part(&f, "audio-tags")));
    assert_eq!(to::<gtk4::Image>(part(&f, "audio-icon")).pixel_size(), 64);

    // Tags and cover read in a thread
    let song = path_of("song.mp3");
    render(f.app, "song.mp3", &song);
    assert_eq!(stack_page(&f).as_deref(), Some("audio"));
    assert!(f.app.preview.cancellable.is_set());
    assert_eq!(label_of(&f, "audio-title"), "song.mp3");
    poll_label(&f, "audio-title", "Band — Song");
    let tags = part(&f, "audio-tags");
    assert!(visible(&tags));
    assert_eq!(label_of(&f, "audio-tags"), "Record · 2024 · Track 3/12 · Jazz");
    let icon = part(&f, "audio-icon");
    let cover = next(&icon);
    assert!(!visible(&icon));
    assert!(visible(&cover));
    let p = to::<gtk4::Image>(&cover).paintable().unwrap();
    assert_eq!((p.intrinsic_width(), p.intrinsic_height()), (30, 20));
    let meta = label_of(&f, "audio-meta");
    assert!(meta.ends_with("  •  [press m for details]"));
    let got = media_file(&f).unwrap().path();
    assert_eq!(got.as_deref(), Some(std::path::Path::new(&song)));
    // Rendered again: nothing changes
    render(f.app, "other name", &song);
    assert_eq!(label_of(&f, "audio-title"), "Band — Song");

    // No album, no cover: the icon back
    let plain = path_of("plain.mp3");
    render(f.app, "plain.mp3", &plain);
    assert!(visible(&icon));
    assert!(!visible(&cover));
    assert!(!visible(&tags));
    poll_label(&f, "audio-tags", "2024 · Track 3/12 · Jazz");
    assert!(visible(&icon));

    // Stopped: no file
    audio_preview_stop(f.app);
    assert!(media_file(&f).is_none());
    audio_preview_toggle_play(f.app);
    assert!(!playing(&f));

    // Freed: the API does nothing
    // (the app; NULL and a bare app are allowed)
    audio_preview_free(f.app);
    assert!(!audio_preview_ready(f.app));
    audio_preview_free(f.app);
    audio_preview_stop(f.app);
    audio_preview_pause(f.app);
    audio_preview_toggle_play(f.app);
    render(f.app, "song.mp3", &song);
    // (NULL and a bare app are allowed)
    let bare = app_new();
    audio_preview_init(bare);
    assert!(!audio_preview_ready(bare));
    fixture_free(&f);
}

fn raw() {
    if no_display() {
        return;
    }
    let f = fixture_init();
    let song = path_of("song.mp3");
    render(f.app, "song.mp3", &song);
    preview_state_set_raw(f.app, true);
    render(f.app, "Song.MP3", &song);
    // The player stopped, the text page shown
    assert!(media_file(&f).is_none());
    assert_eq!(stack_page(&f).as_deref(), Some("text"));
    let view: gtk4::TextView = to(f.app.preview.text_view.get().unwrap());
    assert_eq!(view.wrap_mode(), gtk4::WrapMode::None);
    assert!(view.is_monospace());
    let text = buffer_text(&f);
    assert!(text.starts_with("Song.MP3\n═══"));
    assert!(text.contains(&format!("Path:         {song}\n")));
    assert!(text.contains("\nFile:         Song.MP3\n"));
    assert!(text.contains("\nFormat:       MP3\n"));
    let st = std::fs::metadata(&song).unwrap();
    let size = glib::format_size(st.size());
    assert!(text.contains(&format!("\nSize:         {size} ({} bytes)\n", st.size() as i64)));
    assert!(text.contains(&format!("\nPermissions:  0{:o}\n", st.mode() & 0o777)));
    assert!(text.contains("\nModified:     "));
    assert!(text.contains(
        "\nMode:         Text / Raw mode active\n              Press 'm' to switch to interactive audio player\n"
    ));
    assert!(text.contains("Detected Header: ID3v2 header (MP3 audio)\n\n"));
    assert!(text.contains("=== File Header Dump (first 512 bytes) ===\n00000000  49 44 33 03 00 00 00 00  "));
    // The last line: 512 = 32 lines of 16
    assert!(text.contains("\n000001f0  "));
    assert!(!text.contains("\n00000200  "));
    // A short file: the last line padded
    let notes = path_of("notes.mp3");
    render(f.app, "notes.mp3", &notes);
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
    render(f.app, "head.wav", &wave);
    let text = buffer_text(&f);
    assert!(text.contains("\nDetected Header: RIFF WAVE container\n\n"));
    // A missing file
    let missing = path_of("missing.mp3");
    render(f.app, "missing.mp3", &missing);
    let text = buffer_text(&f);
    assert!(text.ends_with("[ Cannot open file for reading ]\n"));
    assert!(text.contains("\nSize:         0 bytes (0 bytes)\n"));
    // Back to the player
    preview_state_set_raw(f.app, false);
    render(f.app, "song.mp3", &song);
    assert_eq!(stack_page(&f).as_deref(), Some("audio"));
    assert!(media_file(&f).is_some());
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
    render(f.app, "tone.ogg", &tone);
    let s = stream_of(&f);
    assert!(poll(|| s.is_prepared()));
    poll_label(&f, "audio-title", "Lookin — Tone");
    poll_label(&f, "audio-tags", "Tests");
    assert!(label_of(&f, "audio-meta").starts_with("Vorbis"));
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

    // No audio in it: the warning
    let song = path_of("song.mp3");
    render(f.app, "song.mp3", &song);
    let status = part(&f, "audio-status");
    assert!(!visible(&status));
    assert!(poll(|| visible(&status)));
    assert!(label_of(&f, "audio-status").starts_with("Media playback warning: "));
    assert!(label_of(&f, "audio-status").ends_with(" (press 'm' to inspect raw file details)"));
    // Another file: the warning hidden
    render(f.app, "tone.ogg", &tone);
    assert!(!visible(&status));
    fixture_free(&f);
}
