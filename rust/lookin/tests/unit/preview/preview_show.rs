//! Unit tests of preview_show (rust/lookin/src/preview/preview_show.rs): a
//! file previewed on its line (raw and zoom reset for another name, kept
//! for the same one, file_dirty cleared, the state set from the editor, the
//! file watched), a folder previewed with the players stopped after the
//! text page is shown and no file watched, the layout and status events, a
//! request taken and shown with the Preview page in front, nothing without
//! a buffer, a path or a request. The viewer and the folder preview are
//! real: their text is polled in the buffer (the job done), the line opened
//! on is where the sync's mark is, the Preview page in front is the
//! notebook's first; the players are seen on their streams (the file they
//! hold). Waits poll. Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, new_notebook, text_view};
use crate::support::display::no_display;
use crate::support::gui::{named, to};
use crate::support::media_test_files::media_test_init;
use crate::support::{iterate, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{MediaControls, MediaFile, Stack, TextBuffer, Video};
use lookin::core::app_events::{
    app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED,
};
use lookin::core::app_types::App;
use lookin::explorer::fs_watch::watch_file;
use lookin::media::audio::{audio_preview_free, audio_preview_init, render_audio_preview};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init};
use lookin::preview::preview_show::{preview_show_path, preview_show_requested};
use lookin::preview::preview_state::{self, *};
use lookin::preview::preview_sync::preview_sync_free;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_show",
    display: true,
    cases: &[("file", file), ("folder", folder), ("requested", requested)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static DIR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    DIR.set(tmp_dir("preview_show-XXXXXX").to_str().unwrap().to_owned());
}

fn fini() {
    let _ = std::fs::remove_dir(dir());
}

fn dir() -> String {
    DIR.with_borrow(String::clone)
}

fn events() -> String {
    EVENTS.with_borrow(String::clone)
}

fn clear() {
    EVENTS.with_borrow_mut(String::clear);
}

fn page(app: App) -> String {
    app.preview_stack
        .get()
        .map_or("-".into(), |s| to::<Stack>(s).visible_child_name().map_or("(null)".into(), String::from))
}

/// The line the last load opened on, -1: its top (no line asked for)
fn goto_seen(app: App) -> c_int {
    while iterate(false) {}
    let buffer = app.buffer.get().unwrap();
    buffer.mark("preview-sync").map_or(-1, |m| buffer.iter_at_mark(&m).line())
}

/// A text of n lines "<word> <i>" in path
fn write_lines(path: &str, word: &str, n: i32) {
    let text: String = (0..n).map(|i| format!("{word} {i}\n")).collect();
    std::fs::write(path, text).unwrap();
}

fn on_layout(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("layout;"));
}

fn on_status(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("status;"));
}

/// The file a player's stream holds ("-": none)
fn player_file(app: App, video: bool) -> String {
    let stack = app.preview_stack.get().unwrap();
    let w = named(stack, if video { "video-player" } else { "audio-controls" }).expect("the player");
    let stream = if video { to::<Video>(w).media_stream() } else { to::<MediaControls>(w).media_stream() };
    let file = stream.and_downcast::<MediaFile>().and_then(|m| m.file());
    file.map_or("-".into(), |f| f.basename().unwrap().to_str().unwrap().to_owned())
}

fn assert_players(app: App, audio: &str, video: &str) {
    assert_eq!(player_file(app, false), audio);
    assert_eq!(player_file(app, true), video);
}

struct Fixture {
    app: App,
    buffer: TextBuffer,
    stack: Stack,
}

fn setup() -> Fixture {
    media_test_init(); // a silent GStreamer, when there is one
    let app = app_new();
    let stack = Stack::new();
    let view = text_view(app);
    stack.add_named(&view, Some("text"));
    app.preview_stack.set(Some(stack.upcast_ref()));
    audio_preview_init(app);
    video_preview_init(app);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
    clear();
    Fixture { app, buffer: view.buffer(), stack }
}

fn teardown(f: Fixture) {
    let app = f.app;
    if let Some(job) = app.preview_cancellable.take() {
        job.cancel(); // a folder preview's job: told to stop
    }
    preview_sync_free(app);
    watch_file(app, None);
    audio_preview_free(app);
    video_preview_free(app);
    preview_state_free(app);
    drop(f);
    app_events_free(app);
    clear();
    // The AppData kept: a watch's source may still hold it
}

fn buffer_text(f: &Fixture) -> String {
    crate::support::gui::buffer_text(&f.buffer, true)
}

/// The preview's job is running (its cancellable held by it, besides the
/// application and this function)
fn job_running(f: &Fixture) -> bool {
    f.app.preview_cancellable.get().is_some_and(|c| c.ref_count() > 2)
}

/// The folder preview's overview of name in the buffer, its job done (5 s
/// at most)
fn overview_of(f: &Fixture, name: &str) -> bool {
    let title = format!("{name}\n");
    let cap = Instant::now() + Duration::from_secs(5);
    let mut found = false;
    while !found && Instant::now() < cap {
        iterate(false);
        if job_running(f) {
            continue; // its job running
        }
        found = buffer_text(f).contains(&title);
    }
    found
}

/// The preview's job done and the buffer starting with text (5 s at most)
fn loaded(f: &Fixture, text: &str) -> bool {
    let cap = Instant::now() + Duration::from_secs(5);
    while Instant::now() < cap {
        if !job_running(f) && buffer_text(f).starts_with(text) {
            return true;
        }
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    false
}

fn dirty(f: &Fixture) -> bool {
    f.app.file_dirty.get()
}

fn set_dirty(f: &Fixture, on: bool) {
    f.app.file_dirty.set(on);
}

/// True once the watched file's change set file_dirty (5 s at most)
fn watched(f: &Fixture, path: &str) -> bool {
    set_dirty(f, false);
    let _ = std::fs::write(path, "changed\n");
    let cap = Instant::now() + Duration::from_secs(5);
    while !dirty(f) && Instant::now() < cap {
        iterate(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    dirty(f)
}

fn show_path(app: App, path: Option<&str>, line: c_int) {
    if let Some(path) = path {
        preview_show_path(app, path.as_bytes(), line);
    }
}

fn set_file(app: App, path: &str, name: &str) {
    preview_state::set_file(app, Some(path.as_bytes()), Some(name.as_bytes()));
}

fn render(app: App, video: bool, name: &str, full: &str) {
    if video {
        render_video_preview(app, name.as_bytes(), full.as_bytes());
    } else {
        render_audio_preview(app, name.as_bytes(), full.as_bytes());
    }
}

fn state_path(app: App) -> Option<String> {
    preview_state::path(app).map(|p| String::from_utf8(p).unwrap())
}

fn file() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    let path = format!("{}/a.txt", dir());
    write_lines(&path, "line", 200);
    let song = format!("{}/song.ogg", dir());
    std::fs::write(&song, "not audio").unwrap();
    render(app, false, "song.ogg", &song);
    set_file(app, "/x/b.txt", "b.txt");
    preview_state_set_page(app, 3, 9);
    preview_state_set_raw(app, 1);
    preview_state_set_zoom(app, 2.0);
    set_dirty(&f, true);
    clear();
    show_path(app, Some(&path), 7);
    // Loaded before the state names the new file: the other file's page dropped
    assert_eq!(preview_state_page(app), 0);
    // The page left as it was, the players untouched, until the text is in
    assert_eq!(page(app), "audio");
    assert_players(app, "song.ogg", "-");
    assert_eq!(events(), "layout;status;");
    assert_eq!(state_path(app).as_deref(), Some(path.as_str()));
    assert_eq!(name(app).as_deref(), Some(&b"a.txt"[..]));
    assert_eq!(preview_state_raw(app), 0);
    assert_eq!(preview_state_zoom(app), 1.0);
    assert!(preview_state_from_editor(app) != 0);
    assert!(!dirty(&f));
    assert!(loaded(&f, "line 0\nline 1\n"));
    assert_eq!(goto_seen(app), 7);
    assert!(watched(&f, &path));
    // The same name again: raw and zoom kept
    preview_state_set_raw(app, 1);
    preview_state_set_zoom(app, 2.0);
    write_lines(&path, "again", 20);
    clear();
    show_path(app, Some(&path), -1);
    assert!(loaded(&f, "again 0\n"));
    assert!(goto_seen(app) <= 0); // at the top
    assert!(preview_state_raw(app) != 0);
    assert_eq!(preview_state_zoom(app), 2.0);
    // Nothing: no buffer, no path, no app (no new job)
    clear();
    let job = app.preview_cancellable.get();
    app.buffer.clear();
    show_path(app, Some(&path), 1);
    app.buffer.set(Some(&f.buffer));
    show_path(app, None, 1);
    preview_show_requested(app);
    assert!(app.preview_cancellable.get() == job);
    assert_eq!(events(), "");
    teardown(f);
    let _ = std::fs::remove_file(&song);
    let _ = std::fs::remove_file(&path);
}

fn folder() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    let dir = dir();
    let path = format!("{dir}/a.txt");
    std::fs::write(&path, "a\n").unwrap();
    show_path(app, Some(&path), 0);
    let movie = format!("{dir}/movie.mkv");
    std::fs::write(&movie, "not video").unwrap();
    render(app, true, "movie.mkv", &movie);
    assert_players(app, "-", "movie.mkv");
    clear();
    show_path(app, Some(&dir), 3);
    // The text page shown, the players stopped, the folder's overview
    let base = PathBuf::from(&dir).file_name().unwrap().to_str().unwrap().to_owned();
    assert_players(app, "-", "-");
    assert_eq!(page(app), "text");
    assert!(overview_of(&f, &base));
    assert_eq!(events(), "layout;status;");
    assert_eq!(state_path(app), None);
    assert!(preview_state_from_editor(app) != 0);
    // The file is no longer watched (even shown again by another way)
    set_file(app, &path, "a.txt");
    set_dirty(&f, false);
    std::fs::write(&path, "again\n").unwrap();
    // An absence: a bounded wait, file_dirty looked at each turn (the
    // refresh that follows a change clears it)
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        iterate(false);
        assert!(!dirty(&f));
        std::thread::sleep(Duration::from_millis(2));
    }
    // Without a stack: the players stop all the same
    render(app, false, "movie.mkv", &movie);
    assert_players(app, "movie.mkv", "-");
    app.preview_stack.clear();
    f.buffer.set_text("");
    show_path(app, Some(&dir), 3);
    assert!(overview_of(&f, &base));
    app.preview_stack.set(Some(f.stack.upcast_ref()));
    assert_players(app, "-", "-");
    let _ = std::fs::remove_file(&movie);
    teardown(f);
    let _ = std::fs::remove_file(&path);
}

fn requested() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    let path = format!("{}/r.txt", dir());
    write_lines(&path, "r", 10);
    // Another page of the notebook in front
    let nb = new_notebook(app);
    label_page(&nb, "preview", "preview");
    label_page(&nb, "other", "other");
    nb.set_current_page(Some(1));
    app.preview_request_path.set(Some(path.as_bytes()));
    app.preview_request_line.set(4);
    preview_show_requested(app);
    assert!(!app.preview_request_path.is_set());
    assert_eq!(nb.current_page(), Some(0));
    assert!(loaded(&f, "r 0\nr 1\n"));
    assert_eq!(goto_seen(app), 4);
    assert_eq!(state_path(app).as_deref(), Some(path.as_str()));
    // A file shown otherwise: the page in front stays
    nb.set_current_page(Some(1));
    show_path(app, Some(&path), 2);
    assert_eq!(nb.current_page(), Some(1));
    app.notebook.clear();
    teardown(f);
    let _ = std::fs::remove_file(&path);
}
