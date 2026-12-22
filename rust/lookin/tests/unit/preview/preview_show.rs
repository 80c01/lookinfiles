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

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::media_test_files::media_test_init;
use crate::support::{borrowed, cstr, iterate, owned, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED,
                               APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::AppData;
use lookin::explorer::fs_watch::monitor_file;
use lookin::media::audio::{audio_preview_free, audio_preview_init, render_audio_preview};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init};
use lookin::preview::preview_show::{preview_show_path, preview_show_requested};
use lookin::preview::preview_state::*;
use lookin::preview::preview_sync::preview_sync_free;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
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

type W = *mut g::GtkWidget;

fn page(app: *mut AppData) -> String {
    // SAFETY: the app and its stack
    unsafe {
        if (*app).preview_stack.ptr().is_null() {
            "-".to_owned()
        } else {
            borrowed(g::gtk_stack_get_visible_child_name((*app).preview_stack.ptr().cast())).unwrap_or("(null)").to_owned()
        }
    }
}

/// The line the last load opened on, -1: its top (no line asked for)
fn goto_seen(app: *mut AppData) -> c_int {
    while iterate(false) {}
    // SAFETY: the app's buffer
    unsafe {
        let mark = g::gtk_text_buffer_get_mark((*app).buffer.ptr(), c"preview-sync".as_ptr());
        if mark.is_null() {
            return -1;
        }
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_mark((*app).buffer.ptr(), &mut it, mark);
        g::gtk_text_iter_get_line(&it)
    }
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

fn find_named(root: W, name: &str) -> W {
    if root.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget and its children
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

/// The file a player's stream holds ("-": none)
fn player_file(app: *mut AppData, video: bool) -> String {
    // SAFETY: the app's stack and its players
    unsafe {
        let w = find_named((*app).preview_stack.ptr(), if video { "video-player" } else { "audio-controls" });
        let st = if video {
            g::gtk_video_get_media_stream(w.cast())
        } else {
            g::gtk_media_controls_get_media_stream(w.cast())
        };
        let file = if st.is_null() { null_mut() } else { g::gtk_media_file_get_file(st.cast()) };
        if file.is_null() {
            "-".to_owned()
        } else {
            owned(gio::g_file_get_basename(file)).unwrap()
        }
    }
}

fn assert_players(app: *mut AppData, audio: &str, video: &str) {
    assert_eq!(player_file(app, false), audio);
    assert_eq!(player_file(app, true), video);
}

struct Fixture {
    app: *mut AppData,
    buffer: *mut g::GtkTextBuffer,
    stack: W,
}

fn setup() -> Fixture {
    media_test_init(); // a silent GStreamer, when there is one (after g_test_init(), as in C: once)
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let f = unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let stack = gobject::g_object_ref_sink(g::gtk_stack_new().cast()) as W;
        let view = g::gtk_text_view_new();
        g::gtk_stack_add_named(stack.cast(), view, c"text".as_ptr());
        (*app).text_view.set_ptr(view);
        let buffer = gobject::g_object_ref(g::gtk_text_view_get_buffer(view.cast()).cast()) as *mut g::GtkTextBuffer;
        (*app).buffer.set_ptr(buffer);
        (*app).preview_stack.set_ptr(stack);
        audio_preview_init(app_static(app));
        video_preview_init(app_static(app));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, Some(on_status));
        Fixture { app, buffer, stack }
    };
    clear();
    f
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's app and objects
    unsafe {
        let app = f.app;
        if !(*app).preview_cancellable.ptr().is_null() {
            // a folder preview's job: told to stop
            gio::g_cancellable_cancel((*app).preview_cancellable.ptr());
            (*app).preview_cancellable.clear();
            (*app).preview_cancellable.clear();
        }
        preview_sync_free(app_static(app));
        monitor_file(app_static(app), null());
        audio_preview_free(app_static(app));
        video_preview_free(app_static(app));
        preview_state_free(app_static(app));
        gobject::g_object_unref(f.stack.cast());
        gobject::g_object_unref(f.buffer.cast());
        app_events_free(app_static(app));
    }
    clear();
    // The AppData kept: a watch's source may still hold it
}

fn buffer_text(f: &Fixture) -> String {
    // SAFETY: the fixture's buffer
    unsafe {
        let mut a: g::GtkTextIter = std::mem::zeroed();
        let mut b: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_bounds(f.buffer, &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text(f.buffer, &a, &b, 1)).unwrap()
    }
}

/// The preview's job is running (its cancellable held by it)
fn job_running(f: &Fixture) -> bool {
    // SAFETY: the app; its cancellable, a GObject
    unsafe {
        let c = (*f.app).preview_cancellable.ptr();
        !c.is_null() && (*(c as *mut gobject::GObject)).ref_count > 1
    }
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
    // SAFETY: the app
    unsafe { (*f.app).file_dirty.get() }
}

fn set_dirty(f: &Fixture, on: bool) {
    // SAFETY: the app
    unsafe { (*f.app).file_dirty.set(on) };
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

fn show_path(app: *mut AppData, path: Option<&str>, line: c_int) {
    let p = path.map(cstr);
    // SAFETY: NULL or the app; NULL or a C string
    unsafe { preview_show_path(app_static(app), p.as_ref().map_or(null(), |p| p.as_ptr()), line) };
}

fn set_file(app: *mut AppData, path: &str, name: &str) {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: the app; C strings
    unsafe { preview_state_set_file(app_static(app), p.as_ptr(), n.as_ptr()) };
}

fn render(app: *mut AppData, video: bool, name: &str, full: &str) {
    if video {
        render_video_preview(app_static(app), name.as_bytes(), full.as_bytes());
    } else {
        render_audio_preview(app_static(app), name.as_bytes(), full.as_bytes());
    }
}

fn state_path(app: *mut AppData) -> Option<String> {
    // SAFETY: the app
    unsafe { borrowed(preview_state_path(app_static(app))).map(str::to_owned) }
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
    preview_state_set_page(app_static(app), 3, 9);
    preview_state_set_raw(app_static(app), 1);
    preview_state_set_zoom(app_static(app), 2.0);
    set_dirty(&f, true);
    clear();
    show_path(app, Some(&path), 7);
    // Loaded before the state names the new file: the other file's page dropped
    // SAFETY: the app
    assert_eq!(preview_state_page(app_static(app)), 0);
    // The page left as it was, the players untouched, until the text is in
    assert_eq!(page(app), "audio");
    assert_players(app, "song.ogg", "-");
    assert_eq!(events(), "layout;status;");
    assert_eq!(state_path(app).as_deref(), Some(path.as_str()));
    // SAFETY: the app
    unsafe {
        assert_eq!(borrowed(preview_state_name(app_static(app))), Some("a.txt"));
        assert_eq!(preview_state_raw(app_static(app)), 0);
        assert_eq!(preview_state_zoom(app_static(app)), 1.0);
        assert!(preview_state_from_editor(app_static(app)) != 0);
    }
    assert!(!dirty(&f));
    assert!(loaded(&f, "line 0\nline 1\n"));
    assert_eq!(goto_seen(app), 7);
    assert!(watched(&f, &path));
    // The same name again: raw and zoom kept
    preview_state_set_raw(app_static(app), 1);
    preview_state_set_zoom(app_static(app), 2.0);
    write_lines(&path, "again", 20);
    clear();
    show_path(app, Some(&path), -1);
    assert!(loaded(&f, "again 0\n"));
    assert!(goto_seen(app) <= 0); // at the top
    assert!(preview_state_raw(app_static(app)) != 0);
    assert_eq!(preview_state_zoom(app_static(app)), 2.0);
    // Nothing: no buffer, no path, no app (no new job)
    clear();
    // SAFETY: the app throughout
    unsafe {
        let job = (*app).preview_cancellable.ptr();
        (*app).buffer.clear();
        show_path(app, Some(&path), 1);
        (*app).buffer.set_ptr(f.buffer);
        show_path(app, None, 1);
        preview_show_requested(app_static(app));
        assert!((*app).preview_cancellable.ptr() == job);
    }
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
    // SAFETY: the app
    assert!({ preview_state_from_editor(app_static(app)) } != 0);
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
    // SAFETY: the app and its buffer
    unsafe {
        (*app).preview_stack.clear();
        g::gtk_text_buffer_set_text(f.buffer, c"".as_ptr(), 0);
    }
    show_path(app, Some(&dir), 3);
    assert!(overview_of(&f, &base));
    // SAFETY: the app
    unsafe { (*app).preview_stack.set_ptr(f.stack) };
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
    let p = cstr(&path);
    // Another page of the notebook in front
    // SAFETY: a new notebook, released below; the app
    let nb = unsafe {
        let nb = gobject::g_object_ref_sink(g::gtk_notebook_new().cast()) as W;
        g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"other".as_ptr()), null_mut());
        g::gtk_notebook_set_current_page(nb.cast(), 1);
        (*app).notebook.set_ptr(nb);
        (*app).preview_request_path.set(lookin::glib::take(glib::g_strdup(p.as_ptr())).as_deref());
        (*app).preview_request_line.set(4);
        preview_show_requested(app_static(app));
        assert!(!(*app).preview_request_path.is_set());
        assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 0);
        nb
    };
    assert!(loaded(&f, "r 0\nr 1\n"));
    assert_eq!(goto_seen(app), 4);
    assert_eq!(state_path(app).as_deref(), Some(path.as_str()));
    // A file shown otherwise: the page in front stays
    // SAFETY: the notebook
    unsafe { g::gtk_notebook_set_current_page(nb.cast(), 1) };
    show_path(app, Some(&path), 2);
    // SAFETY: the notebook, released here; the app
    unsafe {
        assert_eq!(g::gtk_notebook_get_current_page(nb.cast()), 1);
        (*app).notebook.clear();
        gobject::g_object_unref(nb.cast());
    }
    teardown(f);
    let _ = std::fs::remove_file(&path);
}
