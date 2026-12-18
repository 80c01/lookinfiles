//! Unit tests of preview_location (rust/lookin/src/preview/preview_location.rs):
//! the path at the cursor of a data preview followed as the cursor moves
//! (APP_EVENT_PREVIEW_LOCATION once per change), only for the file shown,
//! copied by y (not with a modifier) with a notice, the view's buffer
//! switched, freed. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::preview::preview_doc::{preview_doc_add_path, preview_doc_free, preview_doc_new, PreviewDoc};
use lookin::preview::preview_location::*;
use lookin::preview::preview_state::{preview_state_free, preview_state_set_file};
use std::cell::Cell;
use std::ffi::c_uint;
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preview_location",
    display: true,
    cases: &[("follow", follow)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// APP_EVENT_PREVIEW_LOCATION (src/core/app_events.h)
const APP_EVENT_PREVIEW_LOCATION: std::ffi::c_int = 17;

thread_local! {
    static EVENTS: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_location(_app: *mut AppData) {
    EVENTS.set(EVENTS.get() + 1);
}

fn events() -> i32 {
    EVENTS.get()
}

fn cursor_at(buffer: *mut g::GtkTextBuffer, offset: i32) {
    // SAFETY: a live buffer; the iterator is filled by GTK
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buffer, it.as_mut_ptr(), offset);
        g::gtk_text_buffer_place_cursor(buffer, it.as_ptr());
    }
}

fn clipboard_text(w: *mut g::GtkWidget) -> Option<String> {
    // SAFETY: a live widget; the GValue is initialized and unset here
    unsafe {
        let p = gdk::gdk_clipboard_get_content(g::gtk_widget_get_clipboard(w));
        if p.is_null() {
            return None;
        }
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
        let out = if gdk::gdk_content_provider_get_value(p, &mut v, null_mut()) != 0 {
            borrowed(gobject::g_value_get_string(&v)).map(str::to_string)
        } else {
            None
        };
        gobject::g_value_unset(&mut v);
        out
    }
}

fn current(app: *mut AppData) -> Option<&'static str> {
    // SAFETY: NULL or the case's app; the string lives until the next change
    unsafe { borrowed(preview_location_current(app)) }
}

fn key(app: *mut AppData, keyval: c_uint, state: c_uint) -> bool {
    // SAFETY: the case's app
    unsafe { preview_location_key(app, keyval, state) != 0 }
}

fn set_file(app: *mut AppData, path: &str, name: &str) {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: the case's app, C strings
    unsafe { preview_state_set_file(app, p.as_ptr(), n.as_ptr()) };
}

fn add_path(doc: *mut PreviewDoc, start: i32, path: &str) {
    let p = cstr(path);
    // SAFETY: a live doc, a C string
    unsafe { preview_doc_add_path(doc, start, p.as_ptr()) };
}

fn shown(app: *mut AppData, doc: *mut PreviewDoc, path: Option<&str>) {
    let p = path.map(cstr);
    // SAFETY: the case's app, NULL or a live doc, NULL or a C string
    unsafe { preview_location_shown(app, doc, p.as_ref().map_or(null(), |p| p.as_ptr())) };
}

fn set_text(buffer: *mut g::GtkTextBuffer, text: &str) {
    let t = cstr(text);
    // SAFETY: a live buffer, a C string
    unsafe { g::gtk_text_buffer_set_text(buffer, t.as_ptr(), -1) };
}

fn follow() {
    if no_display() {
        return;
    }
    // SAFETY: a zeroed AppData is what g_new0() gave
    let app: *mut AppData = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    // SAFETY: the case's app; GTK is started
    unsafe {
        app_events_subscribe(app, APP_EVENT_PREVIEW_LOCATION, Some(on_location));
        EVENTS.set(0);
        (*app).text_view = g::gtk_text_view_new();
        gobject::g_object_ref_sink((*app).text_view.cast());
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
    }
    // SAFETY: the case's app
    let buffer = move || unsafe { (*app).buffer };
    set_text(buffer(), "{\n  \"a\": 1,\n  \"b\": [2]\n}\n");
    set_file(app, "/x/data.json", "data.json");

    // Nothing shown yet
    assert!(current(app).is_none());
    // SAFETY: the case's app
    assert_eq!(unsafe { preview_location_copy(app) }, 0);
    assert!(!key(app, gdk::GDK_KEY_y as c_uint, 0));

    let doc = preview_doc_new();
    add_path(doc, 0, "$");
    add_path(doc, 4, "$.a");
    add_path(doc, 14, "$.b[0]");
    cursor_at(buffer(), 5);
    shown(app, doc, Some("/x/data.json"));
    assert_eq!(current(app), Some("$.a"));
    assert_eq!(events(), 1);
    // The cursor followed; the same path: no event
    cursor_at(buffer(), 6);
    assert_eq!(events(), 1);
    cursor_at(buffer(), 15);
    assert_eq!(current(app), Some("$.b[0]"));
    assert_eq!(events(), 2);
    cursor_at(buffer(), 1);
    assert_eq!(current(app), Some("$"));
    assert_eq!(events(), 3);

    // The doc was copied: freeing it changes nothing
    // SAFETY: the doc of preview_doc_new()
    unsafe { preview_doc_free(doc) };
    cursor_at(buffer(), 5);
    assert_eq!(current(app), Some("$.a"));

    // Copied by y only, without modifiers
    assert!(!key(app, gdk::GDK_KEY_y as c_uint, gdk::GDK_CONTROL_MASK));
    assert!(!key(app, gdk::GDK_KEY_y as c_uint, gdk::GDK_SHIFT_MASK));
    assert!(!key(app, gdk::GDK_KEY_y as c_uint, gdk::GDK_ALT_MASK));
    assert!(!key(app, gdk::GDK_KEY_x as c_uint, 0));
    assert!(key(app, gdk::GDK_KEY_y as c_uint, 0));
    // SAFETY: the case's app
    assert_eq!(clipboard_text(unsafe { (*app).text_view }).as_deref(), Some("$.a"));
    // SAFETY: the case's app; the notice lives in it
    assert_eq!(unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())) }, Some("Copied $.a"));

    // Another file previewed: none
    set_file(app, "/x/other.json", "other.json");
    assert!(current(app).is_none());
    // SAFETY: the case's app
    assert_eq!(unsafe { preview_location_copy(app) }, 0);
    set_file(app, "/x/data.json", "data.json");
    assert_eq!(current(app), Some("$.a"));

    // A preview without paths: none, one event
    let empty = preview_doc_new();
    shown(app, empty, Some("/x/data.json"));
    assert!(current(app).is_none());
    assert_eq!(events(), 5);
    shown(app, null_mut(), Some("/x/data.json"));
    assert_eq!(events(), 5);
    // SAFETY: the doc of preview_doc_new()
    unsafe { preview_doc_free(empty) };
    // Not followed any more: the cursor moves, nothing
    cursor_at(buffer(), 15);
    assert_eq!(events(), 5);

    // Another buffer in the view: that one is followed, the old one not
    let old = buffer();
    // SAFETY: the case's view and buffers
    unsafe {
        gobject::g_object_ref(old.cast());
        let next = g::gtk_text_buffer_new(null_mut());
        set_text(next, "[1, 2, 3]\n");
        cursor_at(next, 0);
        g::gtk_text_view_set_buffer((*app).text_view.cast(), next);
        gobject::g_object_unref(next.cast());
        (*app).buffer = next;
    }
    let doc = preview_doc_new();
    add_path(doc, 0, "$");
    add_path(doc, 4, "$[1]");
    shown(app, doc, Some("/x/data.json"));
    // SAFETY: the doc of preview_doc_new()
    unsafe { preview_doc_free(doc) };
    assert_eq!(current(app), Some("$"));
    let before = events();
    cursor_at(old, 2);
    assert_eq!(events(), before);
    cursor_at(buffer(), 5);
    assert_eq!(current(app), Some("$[1]"));
    assert_eq!(events(), before + 1);
    // SAFETY: the reference taken above
    unsafe { gobject::g_object_unref(old.cast()) };

    // A NULL path: none
    let doc = preview_doc_new();
    add_path(doc, 0, "$");
    shown(app, doc, None);
    assert!(current(app).is_none());
    // SAFETY: the doc of preview_doc_new()
    unsafe { preview_doc_free(doc) };

    // SAFETY: the case's app, then NULL
    unsafe {
        preview_location_free(app);
        assert!((*app).preview_location.is_null());
        preview_location_free(app);
        assert!(preview_location_current(null_mut()).is_null());
        preview_location_free(null_mut());
    }
    cursor_at(buffer(), 0); // disconnected: no call into freed state
    // SAFETY: the case's view, state and app
    unsafe {
        gobject::g_object_unref((*app).text_view.cast());
        preview_state_free(app);
        app_events_free(app);
        drop(Box::from_raw(app));
    }
}
