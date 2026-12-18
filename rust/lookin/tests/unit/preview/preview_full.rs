//! Unit tests of preview_full (rust/lookin/src/preview/preview_full.rs): the
//! bar hidden until a preview stops short, its text for bytes, pages and
//! slides (singular and plural), update_shown choosing slides or bytes, the
//! button asking the whole file at once under the limits (the preview
//! stale, the bar "Loading…", the button off), the confirmation above them
//! (Cancel keeps it, Load asks, another file shown meanwhile drops it),
//! reset forgetting another file's request, no bar: nothing. Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::AppData;
use lookin::preview::preview_doc::{preview_doc_free, preview_doc_new};
use lookin::preview::preview_full::*;
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preview_full",
    display: true,
    cases: &[("bar", bar), ("confirm", confirm), ("none", none)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// APP_EVENT_PREVIEW_STALE (src/core/app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// APP_RESPONSE_OK, APP_RESPONSE_CANCEL (src/widgets/dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

thread_local! {
    static STALE: Cell<i32> = const { Cell::new(0) };
    static ANSWER: Cell<i32> = const { Cell::new(0) };
    static DIALOG_WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
    static DIALOG_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static DRIVE_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
}

unsafe extern "C" fn on_stale(_app: *mut AppData) {
    STALE.set(STALE.get() + 1);
}

struct Fixture {
    app: *mut AppData,
    win: *mut g::GtkWidget,
    bar: *mut g::GtkWidget,
    label: *mut g::GtkWidget,
    button: *mut g::GtkWidget,
}

fn is_a(w: *mut g::GtkWidget, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn setup() -> Fixture {
    STALE.set(0);
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        let win = g::gtk_window_new();
        let content = g::gtk_label_new(c"preview".as_ptr());
        let wrap = preview_full_wrap(app, content);
        assert!(is_a(wrap, g::gtk_box_get_type()));
        let bar = g::gtk_widget_get_first_child(wrap);
        assert!(g::gtk_widget_get_next_sibling(bar) == content);
        let label = g::gtk_widget_get_first_child(bar);
        let button = g::gtk_widget_get_last_child(bar);
        assert!(is_a(label, g::gtk_label_get_type()));
        assert!(is_a(button, g::gtk_button_get_type()));
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(wrap));
        (*app).window = win.cast();
        g::gtk_window_present(win.cast());
        Fixture { app, win, bar, label, button }
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's window and app
    unsafe {
        g::gtk_window_destroy(f.win.cast());
        // The bar gone with its box: no dangling pointer, the calls do nothing
        assert!((*f.app).preview_full.is_null());
    }
    assert!(!wanted(f.app, Some("/a")));
    update(f.app, Some("/a"), 1, 2);
    // SAFETY: the fixture's app
    unsafe {
        app_events_free(f.app);
        drop(Box::from_raw(f.app));
    }
}

fn text(f: &Fixture) -> &'static str {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(f.label.cast())).unwrap() }
}

fn visible(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn sensitive(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn path_c(path: Option<&str>) -> Option<std::ffi::CString> {
    path.map(cstr)
}

fn update(app: *mut AppData, path: Option<&str>, shown: i64, total: i64) {
    let p = path_c(path);
    // SAFETY: the app; NULL or a C string
    unsafe { preview_full_update(app, p.as_ref().map_or(null(), |p| p.as_ptr()), shown, total) };
}

fn update_count(app: *mut AppData, path: &str, shown: i64, total: i64, kind: c_int) {
    let p = cstr(path);
    // SAFETY: the app; a C string
    unsafe { preview_full_update_count(app, p.as_ptr(), shown, total, kind) };
}

fn wanted(app: *mut AppData, path: Option<&str>) -> bool {
    let p = path_c(path);
    // SAFETY: the app; NULL or a C string
    unsafe { preview_full_wanted(app, p.as_ref().map_or(null(), |p| p.as_ptr())) != 0 }
}

fn reset(app: *mut AppData, path: &str) {
    let p = cstr(path);
    // SAFETY: the app; a C string
    unsafe { preview_full_reset(app, p.as_ptr()) };
}

fn find_type(root: *mut g::GtkWidget, t: glib::GType) -> *mut g::GtkWidget {
    if is_a(root, t) {
        return root;
    }
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let found = find_type(c, t);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The message of the dialog: its label that wraps
fn find_message(root: *mut g::GtkWidget) {
    // SAFETY: a live widget and its children
    unsafe {
        if is_a(root, g::gtk_label_get_type()) && g::gtk_label_get_wrap(root.cast()) != 0 {
            DIALOG_TEXT.set(borrowed(g::gtk_label_get_text(root.cast())).map(str::to_owned));
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            find_message(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

unsafe extern "C" fn drive(_data: *mut c_void) -> glib::gboolean {
    let win = DIALOG_WIN.get();
    // SAFETY: the test's window; the dialog in it
    unsafe {
        let dialog = find_type(g::gtk_window_get_child(win.cast()), app_dialog_get_type());
        if dialog.is_null() {
            return glib::GTRUE; // G_SOURCE_CONTINUE
        }
        find_message(dialog);
        let answer = ANSWER.get();
        if answer == 2 {
            update(DRIVE_APP.get(), Some("/other"), 1, 2);
        }
        if answer == 3 {
            app_dialog_dismiss_top(win.cast());
        } else {
            app_dialog_response(dialog.cast(), if answer == 1 { APP_RESPONSE_CANCEL } else { APP_RESPONSE_OK });
        }
    }
    glib::GFALSE
}

fn click(f: &Fixture) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(f.button.cast(), c"clicked".as_ptr()) };
}

fn click_answer(f: &Fixture, a: i32) {
    ANSWER.set(a);
    DIALOG_WIN.set(f.win);
    DRIVE_APP.set(f.app);
    DIALOG_TEXT.set(None);
    // SAFETY: a function of the right type
    unsafe { glib::g_timeout_add(5, Some(drive), null_mut()) };
    click(f);
    assert!(DIALOG_TEXT.with_borrow(Option::is_some));
}

/// A click that must not ask: a dialog that comes anyway is cancelled
fn click_direct(f: &Fixture) {
    ANSWER.set(1);
    DIALOG_WIN.set(f.win);
    DRIVE_APP.set(f.app);
    DIALOG_TEXT.set(None);
    // SAFETY: a function of the right type
    let id = unsafe { glib::g_timeout_add(5, Some(drive), null_mut()) };
    click(f);
    assert!(DIALOG_TEXT.with_borrow(Option::is_none));
    // SAFETY: the source just added
    unsafe { glib::g_source_remove(id) };
}

fn dialog_text() -> String {
    DIALOG_TEXT.with_borrow(|t| t.clone().unwrap())
}

fn bar() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    assert!(!visible(f.bar));
    // SAFETY: the fixture's button
    unsafe {
        assert_eq!(borrowed(g::gtk_button_get_label(f.button.cast())), Some("Load Whole File"));
        assert_eq!(g::gtk_widget_get_focusable(f.button), 0);
        let tip = g::gtk_widget_get_tooltip_text(f.button);
        assert_eq!(borrowed(tip), Some("Load Whole File into the Preview"));
    }
    assert!(!wanted(app, None));
    // Whole, or nothing shown: hidden
    update(app, Some("/a"), 10, 10);
    assert!(!visible(f.bar));
    update(app, Some("/a"), -1, 10);
    assert!(!visible(f.bar));
    update(app, None, 1, 10);
    assert!(!visible(f.bar));
    // Bytes
    update(app, Some("/a"), 1000, 2000000);
    assert!(visible(f.bar));
    assert_eq!(text(&f), "Partial preview: 1.0\u{a0}kB of 2.0\u{a0}MB shown");
    // Pages and slides, by the total
    update_count(app, "/a", 0, 1 + 1, PREVIEW_FULL_PAGES);
    assert_eq!(text(&f), "Partial preview: 0 of 2 pages shown");
    update_count(app, "/a", 1, 3, PREVIEW_FULL_PAGES);
    assert_eq!(text(&f), "Partial preview: 1 of 3 pages shown");
    update_count(app, "/a", 0, 1, PREVIEW_FULL_SLIDES);
    assert_eq!(text(&f), "Partial preview: 0 of 1 slide drawn");
    update_count(app, "/a", 3, 7, PREVIEW_FULL_SLIDES);
    assert_eq!(text(&f), "Partial preview: 3 of 7 slides drawn");
    // update_shown: slides while some are not drawn, else the bytes
    // SAFETY: a new doc, freed below; the app
    unsafe {
        let doc = preview_doc_new();
        (*doc).parts = 9;
        (*doc).parts_drawn = 4;
        preview_full_update_shown(app, c"/a".as_ptr(), doc, 5, 10);
        assert_eq!(text(&f), "Partial preview: 4 of 9 slides drawn");
        (*doc).parts_drawn = 9;
        preview_full_update_shown(app, c"/a".as_ptr(), doc, 5, 10);
        assert_eq!(text(&f), "Partial preview: 5 bytes of 10 bytes shown");
        preview_full_update_shown(app, c"/a".as_ptr(), null(), -1, 10);
        assert!(!visible(f.bar));
        preview_doc_free(doc);
    }

    // The button under the limit: asked at once
    update(app, Some("/a"), 10, 64 * 1024 * 1024);
    assert!(!wanted(app, Some("/a")));
    click_direct(&f);
    assert!(wanted(app, Some("/a")));
    assert!(!wanted(app, Some("/b")));
    assert!(!wanted(app, None));
    assert_eq!(STALE.get(), 1);
    assert_eq!(text(&f), "Loading the whole file…");
    assert!(!sensitive(f.button));
    // Shown again in part: the button back
    update(app, Some("/a"), 10, 20);
    assert!(sensitive(f.button));
    // reset: the same file keeps its request and bar
    reset(app, "/a");
    assert!(wanted(app, Some("/a")));
    assert!(visible(f.bar));
    // another forgets both
    reset(app, "/b");
    assert!(!wanted(app, Some("/a")));
    assert!(!visible(f.bar));
    // Hidden: the button does nothing
    click_direct(&f);
    assert_eq!(STALE.get(), 1);
    teardown(f);
}

fn confirm() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    // Above 64 MB: Cancel keeps the bar
    update(app, Some("/big"), 10, 64 * 1024 * 1024 + 1);
    click_answer(&f, 1);
    assert!(dialog_text().contains("This file is 67.1\u{a0}MB."));
    assert!(!wanted(app, Some("/big")));
    assert_eq!(STALE.get(), 0);
    assert!(sensitive(f.button));
    // Dismissed: kept too
    click_answer(&f, 3);
    assert!(!wanted(app, Some("/big")));
    assert_eq!(STALE.get(), 0);
    // Load
    click_answer(&f, 0);
    assert!(wanted(app, Some("/big")));
    assert_eq!(STALE.get(), 1);
    // Another file shown while it asks: dropped
    update_count(app, "/doc", 1, 101, PREVIEW_FULL_PAGES);
    click_answer(&f, 2);
    assert!(dialog_text().contains("This document has 101 pages."));
    assert!(!wanted(app, Some("/doc")));
    assert!(!wanted(app, Some("/other")));
    assert_eq!(STALE.get(), 1);
    // 100 pages: no question; 101 slides: one
    update_count(app, "/doc", 1, 100, PREVIEW_FULL_PAGES);
    click_direct(&f);
    assert!(wanted(app, Some("/doc")));
    update_count(app, "/s", 1, 101, PREVIEW_FULL_SLIDES);
    click_answer(&f, 0);
    assert!(dialog_text().contains("This presentation has 101 slides."));
    assert!(wanted(app, Some("/s")));
    assert_eq!(STALE.get(), 3);
    teardown(f);
    DIALOG_TEXT.set(None);
}

fn none() {
    if no_display() {
        return;
    }
    // SAFETY: a zeroed AppData is what g_new0() gave
    let app: *mut AppData = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    update(app, Some("/a"), 1, 2);
    update_count(app, "/a", 1, 2, PREVIEW_FULL_PAGES);
    // SAFETY: the app; a C string
    unsafe { preview_full_update_shown(app, c"/a".as_ptr(), null(), 1, 2) };
    reset(app, "/a");
    assert!(!wanted(app, Some("/a")));
    // SAFETY: the app
    unsafe { drop(Box::from_raw(app)) };
}
