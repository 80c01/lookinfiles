//! app_events: the event bus: subscriptions in order, emits, the handlers'
//! limit, notices, the layout hold, and APP_EVENT_COUNT the same in C and
//! Rust.

use crate::support::{borrowed, Suite};
use lookin::core::app_events::{
    app_emit, app_events_free, app_events_rust_count, app_events_subscribe, app_layout_begin, app_layout_held, app_layout_hold,
    app_layout_release, app_notice, app_notice_get, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED, APP_EVENT_LAYOUT_CHANGED,
    APP_EVENT_QUIT, APP_EVENT_STATUS_CHANGED,
};
use lookin::core::app_types::AppData;
use std::cell::RefCell;
use std::ffi::{c_char, c_int};

pub const SUITE: Suite = Suite {
    name: "app_events",
    display: false,
    cases: &[
        ("emit", emit),
        ("subscribe_in_emit", subscribe_in_emit),
        ("notice", notice),
        ("layout", layout),
        ("count", count),
    ],
    ..Suite::BASE
};

/// APP_EVENT_COUNT of src/core/app_events.h: the members of its enum
/// before APP_EVENT_COUNT (the C side the Rust must match)
fn c_event_count() -> c_int {
    let header = std::fs::read_to_string("src/core/app_events.h").expect("src/core/app_events.h");
    let body = &header[header.find("typedef enum {").expect("the AppEvent enum")..];
    let body = &body[..body.find("APP_EVENT_COUNT").expect("APP_EVENT_COUNT")];
    // Members: "APP_EVENT_X," or "APP_EVENT_X = 0," at the start of a line
    body.lines().map(str::trim_start).filter(|l| l.starts_with("APP_EVENT_")).count() as c_int
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn clear() {
    CALLS.with_borrow_mut(String::clear);
}

unsafe extern "C" fn first(_app: *mut AppData) {
    push("1");
}

unsafe extern "C" fn second(_app: *mut AppData) {
    push("2");
}

/// Subscribes first to the event being emitted: it runs in the same emit
unsafe extern "C" fn late(app: *mut AppData) {
    push("L");
    // SAFETY: the case's AppData
    unsafe { app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(first)) };
}

unsafe extern "C" fn on_status(_app: *mut AppData) {
    push("S");
}

unsafe extern "C" fn on_layout(app: *mut AppData) {
    // SAFETY: the case's AppData
    push(if unsafe { app_layout_held(app) } != 0 { "H" } else { "F" });
}

/// A zeroed AppData (g_new0), freed with g_free
fn new_app() -> *mut AppData {
    // SAFETY: zeroes are a valid AppData for the bus
    unsafe { glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData }
}

fn expect_critical(pattern: &std::ffi::CStr) {
    // SAFETY: inside a GLib test; a static pattern
    unsafe { glib::ffi::g_test_expect_message(std::ptr::null(), glib::ffi::G_LOG_LEVEL_CRITICAL, pattern.as_ptr()) };
}

fn assert_expected_messages() {
    // SAFETY: inside a GLib test; static strings
    unsafe {
        glib::ffi::g_test_assert_expected_messages_internal(c"lookin".as_ptr(), c"app_events.rs".as_ptr(), line!() as c_int, c"".as_ptr())
    };
}

fn emit() {
    clear();
    let app = new_app();
    let n = c_event_count();
    // SAFETY: the case's AppData, freed at the end; static handlers
    unsafe {
        app_emit(app, APP_EVENT_CHROME_CHANGED); // nothing subscribed
        app_emit(std::ptr::null_mut(), APP_EVENT_CHROME_CHANGED);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(second));
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(first));
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        app_emit(app, -1);
        app_emit(app, n);
        assert_eq!(calls(), "21");
        // Four handlers an event at most
        for _ in 0..3 {
            app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(second));
        }
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_status));
        expect_critical(c"*APP_EVENT_MAX_HANDLERS*");
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(first));
        assert_expected_messages();
        clear();
        app_emit(app, APP_EVENT_FILES_CHANGED);
        assert_eq!(calls(), "222S");
        expect_critical(c"*event >= 0*");
        app_events_subscribe(app, n, Some(first));
        assert_expected_messages();
        expect_critical(c"*handler != NULL*");
        app_events_subscribe(app, APP_EVENT_QUIT, None);
        assert_expected_messages();
        // The last event of the enum is known to the Rust
        app_events_subscribe(app, n - 1, Some(first));
        clear();
        app_emit(app, n - 1);
        assert_eq!(calls(), "1");
        app_events_free(app);
        assert!((*app).events.is_null());
        app_events_free(app);
        glib::ffi::g_free(app.cast());
    }
}

/// A handler subscribing to the event emitted runs in the same emit
fn subscribe_in_emit() {
    clear();
    let app = new_app();
    // SAFETY: the case's AppData, freed at the end
    unsafe {
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(late));
        app_emit(app, APP_EVENT_FILES_CHANGED);
        assert_eq!(calls(), "L1");
        app_events_free(app);
        glib::ffi::g_free(app.cast());
    }
}

fn notice_get(app: *mut AppData, undo: Option<&mut i32>, serial: Option<&mut u32>) -> Option<String> {
    // SAFETY: the case's AppData; outputs NULL or valid; the notice read at once
    unsafe {
        borrowed(app_notice_get(
            app,
            undo.map_or(std::ptr::null_mut(), |u| u as *mut i32),
            serial.map_or(std::ptr::null_mut(), |s| s as *mut u32),
        ))
        .map(str::to_string)
    }
}

fn notice_set(app: *mut AppData, text: Option<&std::ffi::CStr>, undo: bool) {
    // SAFETY: NULL or the case's AppData; NULL or a C string
    unsafe { app_notice(app, text.map_or(std::ptr::null::<c_char>(), |t| t.as_ptr()), undo.into()) };
}

fn notice() {
    clear();
    let app = new_app();
    let mut undo = 1;
    let mut serial = 9u32;
    assert!(notice_get(app, Some(&mut undo), Some(&mut serial)).is_none());
    assert!(undo == 0);
    assert_eq!(serial, 0);
    // SAFETY: the case's AppData
    unsafe { app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status)) };
    notice_set(app, Some(c"Moved 2 files"), true);
    assert_eq!(notice_get(app, Some(&mut undo), Some(&mut serial)).as_deref(), Some("Moved 2 files"));
    assert!(undo != 0);
    assert_eq!(serial, 1);
    notice_set(app, None, true); // cleared: no Undo
    assert!(notice_get(app, Some(&mut undo), None).is_none());
    assert!(undo == 0);
    notice_set(app, Some(c"Saved"), false);
    assert_eq!(notice_get(app, None, Some(&mut serial)).as_deref(), Some("Saved"));
    assert_eq!(serial, 3);
    assert_eq!(calls(), "SSS");
    notice_set(std::ptr::null_mut(), Some(c"x"), false);
    // SAFETY: the case's AppData, freed once
    unsafe {
        app_events_free(app);
        glib::ffi::g_free(app.cast());
    }
}

fn layout() {
    clear();
    let app = new_app();
    // SAFETY: NULL or the case's AppData, freed at the end
    unsafe {
        assert!(app_layout_held(app) == 0);
        assert!(app_layout_held(std::ptr::null_mut()) == 0);
        app_layout_release(app); // nothing held
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_layout_begin(app); // the snapshot comes before the hold
        assert!(app_layout_held(app) != 0);
        app_layout_release(app);
        assert!(app_layout_held(app) == 0);
        app_layout_hold(app);
        assert!(app_layout_held(app) != 0);
        assert_eq!(calls(), "F");
        app_events_free(app);
        glib::ffi::g_free(app.cast());
    }
}

fn count() {
    assert_eq!(app_events_rust_count(), c_event_count());
}
