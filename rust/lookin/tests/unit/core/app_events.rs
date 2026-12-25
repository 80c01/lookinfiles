//! app_events: the event bus: subscriptions in order, emits, the handlers'
//! limit, notices, the layout hold, and the events numbered without a gap.

use crate::support::{assert_expected_messages, expect_message, Suite};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{
    self, app_emit, app_events_exist, app_events_free, app_events_subscribe, app_layout_begin, app_layout_held,
    app_layout_hold, app_layout_release, notice_get, EVENT_COUNT,
};
use lookin::core::app_types::App;
use std::cell::RefCell;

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

fn first(_app: App) {
    push("1");
}

fn second(_app: App) {
    push("2");
}

/// Subscribes first to the event being emitted: it runs in the same emit
fn late(app: App) {
    push("L");
    app_events_subscribe(app, AppEvent::FilesChanged, Some(first));
}

fn on_status(_app: App) {
    push("S");
}

fn on_layout(app: App) {
    push(if app_layout_held(app) { "H" } else { "F" });
}

/// A zeroed AppData (g_new0), freed with g_free
fn new_app() -> App {
    crate::support::app::app_new()
}

fn expect_critical(pattern: &str) {
    expect_message(None, glib::ffi::G_LOG_LEVEL_CRITICAL, pattern);
}

fn emit() {
    clear();
    let app = new_app();
    app_emit(app, AppEvent::ChromeChanged); // nothing subscribed
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(second));
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(first));
    app_emit(app, AppEvent::ChromeChanged);
    app_emit(app, AppEvent::StatusChanged);
    assert_eq!(calls(), "21");
    // Four handlers an event at most
    for _ in 0..3 {
        app_events_subscribe(app, AppEvent::FilesChanged, Some(second));
    }
    app_events_subscribe(app, AppEvent::FilesChanged, Some(on_status));
    expect_critical("*MAX_HANDLERS*");
    app_events_subscribe(app, AppEvent::FilesChanged, Some(first));
    assert_expected_messages();
    clear();
    app_emit(app, AppEvent::FilesChanged);
    assert_eq!(calls(), "222S");
    expect_critical("*handler != NULL*");
    app_events_subscribe(app, AppEvent::Quit, None);
    assert_expected_messages();
    // The last event
    app_events_subscribe(app, AppEvent::ShowWelcome, Some(first));
    clear();
    app_emit(app, AppEvent::ShowWelcome);
    assert_eq!(calls(), "1");
    app_events_free(app);
    assert!(!app_events_exist(app));
    app_events_free(app);
}

/// A handler subscribing to the event emitted runs in the same emit
fn subscribe_in_emit() {
    clear();
    let app = new_app();
    app_events_subscribe(app, AppEvent::FilesChanged, Some(late));
    app_emit(app, AppEvent::FilesChanged);
    assert_eq!(calls(), "L1");
    app_events_free(app);
}

fn notice() {
    clear();
    let app = new_app();
    assert_eq!(notice_get(app), (None, false, 0));
    app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
    app_events::notice(app, Some(b"Moved 2 files"), true);
    assert_eq!(notice_get(app), (Some(b"Moved 2 files".to_vec()), true, 1));
    app_events::notice(app, None, true); // cleared: no Undo
    assert_eq!(notice_get(app), (None, false, 2));
    app_events::notice(app, Some(b"Saved"), false);
    assert_eq!(notice_get(app), (Some(b"Saved".to_vec()), false, 3));
    assert_eq!(calls(), "SSS");
    app_events_free(app);
}

fn layout() {
    clear();
    let app = new_app();
    assert!(!app_layout_held(app));
    app_layout_release(app); // nothing held
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app_layout_begin(app); // the snapshot comes before the hold
    assert!(app_layout_held(app));
    app_layout_release(app);
    assert!(!app_layout_held(app));
    app_layout_hold(app);
    assert!(app_layout_held(app));
    assert_eq!(calls(), "F");
    app_events_free(app);
}

fn count() {
    // ALL is in the order of the enum, which indexes the handlers
    assert_eq!(AppEvent::ALL.len(), EVENT_COUNT);
    assert!(AppEvent::ALL.iter().enumerate().all(|(i, &e)| e as usize == i));
}
