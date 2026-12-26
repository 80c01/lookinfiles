//! Unit tests of preview_location (rust/lookin/src/preview/preview_location.rs):
//! the path at the cursor of a data preview followed as the cursor moves
//! (AppEvent::PreviewLocation once per change), only for the file shown,
//! copied by y (not with a modifier) with a notice, the view's buffer
//! switched, freed. Needs a display: skipped without one.

use crate::support::app::{app_new, notice, text_view};
use crate::support::display::no_display;
use crate::support::gui::clipboard_text;
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::prelude::*;
use gtk4::TextBuffer;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::preview::preview_doc::PreviewDoc;
use lookin::preview::preview_location::*;
use lookin::preview::preview_state::{preview_state_free, set_file as state_set_file};
use std::cell::Cell;

pub const SUITE: Suite =
    Suite { name: "preview_location", display: true, cases: &[("follow", follow)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static EVENTS: Cell<i32> = const { Cell::new(0) };
}

fn on_location(_app: App) {
    EVENTS.set(EVENTS.get() + 1);
}

fn events() -> i32 {
    EVENTS.get()
}

fn cursor_at(buffer: &TextBuffer, offset: i32) {
    buffer.place_cursor(&buffer.iter_at_offset(offset));
}

fn current(app: App) -> Option<String> {
    preview_location_current(app).map(|p| String::from_utf8(p).unwrap())
}

fn key(app: App, keyval: u32, state: u32) -> bool {
    preview_location_key(app, gdk_key(keyval), gdk_mods(state))
}

fn set_file(app: App, path: &str, name: &str) {
    state_set_file(app, Some(path.as_bytes()), Some(name.as_bytes()));
}

fn add_path(doc: &mut PreviewDoc, start: i32, path: &str) {
    doc.add_path(start, path.as_bytes());
}

fn shown(app: App, doc: Option<&PreviewDoc>, path: Option<&str>) {
    preview_location_shown(app, doc, path.map(str::as_bytes));
}

fn follow() {
    if no_display() {
        return;
    }
    let app = app_new();
    app_events_subscribe(app, AppEvent::PreviewLocation, Some(on_location));
    EVENTS.set(0);
    let view = text_view(app);
    let first = view.buffer();
    first.set_text("{\n  \"a\": 1,\n  \"b\": [2]\n}\n");
    set_file(app, "/x/data.json", "data.json");

    // Nothing shown yet
    assert!(current(app).is_none());
    assert!(!preview_location_copy(app));
    assert!(!key(app, gd::GDK_KEY_y as u32, 0));

    let mut doc = PreviewDoc::new();
    add_path(&mut doc, 0, "$");
    add_path(&mut doc, 4, "$.a");
    add_path(&mut doc, 14, "$.b[0]");
    cursor_at(&first, 5);
    shown(app, Some(&doc), Some("/x/data.json"));
    assert_eq!(current(app).as_deref(), Some("$.a"));
    assert_eq!(events(), 1);
    // The cursor followed; the same path: no event
    cursor_at(&first, 6);
    assert_eq!(events(), 1);
    cursor_at(&first, 15);
    assert_eq!(current(app).as_deref(), Some("$.b[0]"));
    assert_eq!(events(), 2);
    cursor_at(&first, 1);
    assert_eq!(current(app).as_deref(), Some("$"));
    assert_eq!(events(), 3);

    // The doc was copied: freeing it changes nothing
    drop(doc);
    cursor_at(&first, 5);
    assert_eq!(current(app).as_deref(), Some("$.a"));

    // Copied by y only, without modifiers
    assert!(!key(app, gd::GDK_KEY_y as u32, gd::GDK_CONTROL_MASK));
    assert!(!key(app, gd::GDK_KEY_y as u32, gd::GDK_SHIFT_MASK));
    assert!(!key(app, gd::GDK_KEY_y as u32, gd::GDK_ALT_MASK));
    assert!(!key(app, gd::GDK_KEY_x as u32, 0));
    assert!(key(app, gd::GDK_KEY_y as u32, 0));
    assert_eq!(clipboard_text(&view).as_deref(), Some("$.a"));
    assert_eq!(notice(app).as_deref(), Some("Copied $.a"));

    // Another file previewed: none
    set_file(app, "/x/other.json", "other.json");
    assert!(current(app).is_none());
    assert!(!preview_location_copy(app));
    set_file(app, "/x/data.json", "data.json");
    assert_eq!(current(app).as_deref(), Some("$.a"));

    // A preview without paths: none, one event
    let empty = PreviewDoc::new();
    shown(app, Some(&empty), Some("/x/data.json"));
    assert!(current(app).is_none());
    assert_eq!(events(), 5);
    shown(app, None, Some("/x/data.json"));
    assert_eq!(events(), 5);
    drop(empty);
    // Not followed any more: the cursor moves, nothing
    cursor_at(&first, 15);
    assert_eq!(events(), 5);

    // Another buffer in the view: that one is followed, the old one not
    let next = TextBuffer::new(None);
    next.set_text("[1, 2, 3]\n");
    cursor_at(&next, 0);
    view.set_buffer(Some(&next));
    app.preview.buffer.set(Some(&next));
    let mut doc = PreviewDoc::new();
    add_path(&mut doc, 0, "$");
    add_path(&mut doc, 4, "$[1]");
    shown(app, Some(&doc), Some("/x/data.json"));
    drop(doc);
    assert_eq!(current(app).as_deref(), Some("$"));
    let before = events();
    cursor_at(&first, 2);
    assert_eq!(events(), before);
    cursor_at(&next, 5);
    assert_eq!(current(app).as_deref(), Some("$[1]"));
    assert_eq!(events(), before + 1);

    // A NULL path: none
    let mut doc = PreviewDoc::new();
    add_path(&mut doc, 0, "$");
    shown(app, Some(&doc), None);
    assert!(current(app).is_none());
    drop(doc);

    preview_location_free(app);
    assert!(!preview_location_made(app));
    preview_location_free(app);
    cursor_at(&next, 0); // disconnected: no call into freed state
    preview_state_free(app);
    app_events_free(app);
}
