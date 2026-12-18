//! Unit tests of preview_busy (rust/lookin/src/preview/preview_busy.rs): the
//! notice built hidden above the preview, shown after the delay (dimming the
//! preview, the name in its label), moved at once to the next rendering
//! while shown, hidden by stop and after a cancellation, show_then running
//! its function once the notice is drawn (or at once when the preview is
//! not on screen, never when cancelled) and destroying its data in every
//! case, expect_slow from the start costs. Waits poll, up to a few seconds.
//! Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::preview::preview_busy::*;
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_busy",
    display: true,
    cases: &[
        ("built", built),
        ("delay", delay),
        ("show_then", show_then),
        ("expect_slow", expect_slow),
        ("learn", learn),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// Run the main loop until cond() or 5 s; its result
fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while !cond() && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    cond()
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn now_us() -> i64 {
    // SAFETY: no arguments
    unsafe { glib::g_get_monotonic_time() }
}

struct Fixture {
    win: *mut g::GtkWidget,
    content: *mut g::GtkWidget,
    wrap: *mut g::GtkWidget,
    notice: *mut g::GtkWidget,
    label: *mut g::GtkWidget,
    spinner: *mut g::GtkWidget,
    app: *mut AppData,
}

fn is_a(w: *mut g::GtkWidget, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn setup(shown: bool) -> Fixture {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 300);
        let content = g::gtk_label_new(c"previous".as_ptr());
        let wrap = preview_busy_wrap(content);
        assert!(is_a(wrap, g::gtk_overlay_get_type()));
        assert!(g::gtk_overlay_get_child(wrap.cast()) == content);
        let notice = g::gtk_widget_get_next_sibling(content);
        assert!(!notice.is_null());
        let spinner = g::gtk_widget_get_first_child(notice);
        let label = g::gtk_widget_get_last_child(notice);
        assert!(is_a(spinner, g::gtk_spinner_get_type()));
        assert!(is_a(label, g::gtk_label_get_type()));
        g::gtk_window_set_child(win.cast(), wrap);
        preview_busy_attach(app, wrap);
        assert!(!(*app).preview_busy.is_null());
        if shown {
            g::gtk_window_present(win.cast());
            assert!(wait_for(|| g::gtk_widget_get_mapped(content) != 0));
        }
        Fixture { win, content, wrap, notice, label, spinner, app }
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's objects
    unsafe {
        preview_busy_stop(f.app);
        g::gtk_window_destroy(f.win.cast());
    }
    spin(20);
    // SAFETY: the fixture's app (its notice gone with the window)
    unsafe { drop(Box::from_raw(f.app)) };
}

fn visible(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn label(f: &Fixture) -> &'static str {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(f.label.cast())).unwrap() }
}

fn opacity(w: *mut g::GtkWidget) -> f64 {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_opacity(w) }
}

fn spinning(f: &Fixture) -> bool {
    // SAFETY: a live spinner
    unsafe { g::gtk_spinner_get_spinning(f.spinner.cast()) != 0 }
}

fn start(app: *mut AppData, name: Option<&str>, c: *mut gio::GCancellable) {
    let n = name.map(cstr);
    // SAFETY: the app; NULL or a C string; NULL or a cancellable
    unsafe { preview_busy_start(app, n.as_ref().map_or(null(), |n| n.as_ptr()), c) };
}

fn new_cancellable() -> *mut gio::GCancellable {
    // SAFETY: no arguments
    unsafe { gio::g_cancellable_new() }
}

fn cancel(c: *mut gio::GCancellable) {
    // SAFETY: a live cancellable
    unsafe { gio::g_cancellable_cancel(c) };
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference of the test's
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn built() {
    if no_display() {
        return;
    }
    let f = setup(false);
    // SAFETY: the fixture's widgets
    unsafe {
        assert!(!visible(f.notice));
        assert!(g::gtk_widget_has_css_class(f.notice, c"preview-busy".as_ptr()) != 0);
        assert_eq!(g::gtk_widget_get_can_target(f.notice), 0);
        assert_eq!(g::gtk_widget_get_halign(f.notice), g::GTK_ALIGN_CENTER);
        assert_eq!(g::gtk_widget_get_valign(f.notice), g::GTK_ALIGN_START);
        assert_eq!(g::gtk_widget_get_margin_top(f.notice), 24);
        assert_eq!(g::gtk_label_get_ellipsize(f.label.cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_MIDDLE);
        assert!(g::gtk_widget_get_hexpand(f.wrap) != 0 && g::gtk_widget_get_vexpand(f.wrap) != 0);
        // Without a notice: nothing happens
        let none: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        let c = new_cancellable();
        start(none, Some("x"), c);
        preview_busy_stop(none);
        preview_busy_learn(none, PREVIEW_DISPLAY_TEXT, 100000, 0);
        unref(c);
        drop(Box::from_raw(none));
    }
    teardown(f);
}

fn delay() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let c = new_cancellable();
    // NULL or cancelled: no notice
    start(f.app, Some("a.txt"), null_mut());
    let done = new_cancellable();
    cancel(done);
    start(f.app, Some("a.txt"), done);
    spin(250);
    assert!(!visible(f.notice));

    start(f.app, Some("a.txt"), c);
    spin(40); // before the delay
    assert!(!visible(f.notice));
    assert!(wait_for(|| visible(f.notice)));
    assert_eq!(label(&f), "Rendering a.txt…");
    assert!((opacity(f.content) - 0.45).abs() < 0.01);
    assert!(spinning(&f));

    // Shown: the next rendering takes it at once
    let c2 = new_cancellable();
    start(f.app, Some("b.md"), c2);
    assert!(visible(f.notice));
    assert_eq!(label(&f), "Rendering b.md…");
    // The previous cancellable is no longer followed
    cancel(c);
    spin(50);
    assert!(visible(f.notice));

    // SAFETY: the app
    unsafe { preview_busy_stop(f.app) };
    assert!(!visible(f.notice));
    assert!((opacity(f.content) - 1.0).abs() < 0.01);
    assert!(!spinning(&f));
    // Stopped before the delay: never shown
    let c3 = new_cancellable();
    start(f.app, Some("c"), c3);
    // SAFETY: the app
    unsafe { preview_busy_stop(f.app) };
    spin(250);
    assert!(!visible(f.notice));
    // A NULL name
    start(f.app, None, c3);
    assert!(wait_for(|| visible(f.notice)));
    assert_eq!(label(&f), "Rendering …");
    // Cancelled: hidden once idle
    cancel(c3);
    assert!(visible(f.notice));
    assert!(wait_for(|| !visible(f.notice)));
    assert!((opacity(f.content) - 1.0).abs() < 0.01);
    // Cancelled before the delay: never shown
    let c4 = new_cancellable();
    start(f.app, Some("d"), c4);
    cancel(c4);
    spin(250);
    assert!(!visible(f.notice));
    for x in [c, c2, c3, c4, done] {
        unref(x);
    }
    teardown(f);
}

thread_local! {
    static THEN_CALLS: Cell<i32> = const { Cell::new(0) };
    static DESTROY_CALLS: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_then(_data: *mut c_void) -> glib::gboolean {
    THEN_CALLS.set(THEN_CALLS.get() + 1);
    glib::GFALSE
}

unsafe extern "C" fn on_destroy(data: *mut c_void) {
    assert_eq!(data as usize, 7);
    DESTROY_CALLS.set(DESTROY_CALLS.get() + 1);
}

fn show(app: *mut AppData, name: &str, c: *mut gio::GCancellable, data: usize) {
    let n = cstr(name);
    // SAFETY: the app, a C string, NULL or a cancellable; functions of the right types
    unsafe { preview_busy_show_then(app, n.as_ptr(), c, Some(on_then), data as *mut c_void, Some(on_destroy)) };
}

fn calls() -> (i32, i32) {
    (THEN_CALLS.get(), DESTROY_CALLS.get())
}

fn reset_calls() {
    THEN_CALLS.set(0);
    DESTROY_CALLS.set(0);
}

fn show_then() {
    if no_display() {
        return;
    }
    let hidden = setup(false);
    // Not on screen: at once
    reset_calls();
    let c = new_cancellable();
    show(hidden.app, "a", c, 7);
    assert_eq!(calls(), (1, 1));
    assert!(!visible(hidden.notice));
    show(hidden.app, "a", null_mut(), 7);
    assert_eq!(THEN_CALLS.get(), 2);
    // Cancelled: never run, destroyed
    let gone = new_cancellable();
    cancel(gone);
    show(hidden.app, "a", gone, 7);
    assert_eq!(calls(), (2, 3));
    teardown(hidden);

    let f = setup(true);
    reset_calls();
    show(f.app, "slow.md", gone, 7);
    assert_eq!(calls(), (0, 1));
    // On screen: the notice at once, the function after its frame
    show(f.app, "slow.md", c, 7);
    assert!(visible(f.notice));
    assert_eq!(label(&f), "Rendering slow.md…");
    assert_eq!(THEN_CALLS.get(), 0);
    assert!(wait_for(|| THEN_CALLS.get() >= 1));
    assert_eq!(calls(), (1, 2));
    // A second one for the same rendering replaces the first; stop drops it
    show(f.app, "slow.md", c, 7);
    show(f.app, "slow.md", c, 7);
    assert_eq!(DESTROY_CALLS.get(), 3);
    // SAFETY: the app
    unsafe { preview_busy_stop(f.app) };
    assert_eq!(DESTROY_CALLS.get(), 4);
    spin(200);
    assert_eq!(THEN_CALLS.get(), 1);
    // A cancellation drops it too
    let c2 = new_cancellable();
    show(f.app, "x", c2, 7);
    cancel(c2);
    assert_eq!(DESTROY_CALLS.get(), 5);
    spin(200);
    assert_eq!(THEN_CALLS.get(), 1);
    // NULL data: not destroyed
    let c3 = new_cancellable();
    show(f.app, "y", c3, 0);
    assert!(wait_for(|| THEN_CALLS.get() >= 2));
    assert_eq!(calls(), (2, 5));
    for x in [c, c2, c3, gone] {
        unref(x);
    }
    teardown(f);
}

fn slow(kind: c_int, bytes: usize) -> bool {
    preview_busy_expect_slow(kind, bytes) != 0
}

fn expect_slow() {
    // The start costs: 100, 500, 2000 µs per KB, slow above 100 ms
    assert!(!slow(PREVIEW_DISPLAY_TEXT, 0));
    assert!(!slow(PREVIEW_DISPLAY_TEXT, 1000 * 1024));
    assert!(slow(PREVIEW_DISPLAY_TEXT, 1001 * 1024));
    assert!(!slow(PREVIEW_DISPLAY_DOC, 200 * 1024));
    assert!(slow(PREVIEW_DISPLAY_DOC, 201 * 1024));
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    assert!(slow(PREVIEW_DISPLAY_RENDERED, 51 * 1024));
}

fn learn() {
    if no_display() {
        return;
    }
    // Hidden (realized, unmapped): no frame comes, the wait (2 s at most)
    // says nothing
    let hidden = setup(true);
    // SAFETY: the fixture's widgets and app
    unsafe {
        g::gtk_widget_set_visible(hidden.win, 0);
        assert_eq!(g::gtk_widget_get_mapped(hidden.content), 0);
        preview_busy_learn(hidden.app, PREVIEW_DISPLAY_RENDERED, 4096, now_us() - 10_000_000);
    }
    spin(2300);
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    teardown(hidden);
    let f = setup(true);
    // Too small to say anything: nothing learnt
    // SAFETY: the app
    unsafe { preview_busy_learn(f.app, PREVIEW_DISPLAY_RENDERED, 4095, now_us() - 10_000_000) };
    spin(100);
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    // A display of 4 KB that took 10 s: the cost becomes (2000 + 2.5 s) / 2 per KB
    // SAFETY: the fixture's widget and app
    unsafe {
        g::gtk_widget_queue_draw(f.content);
        preview_busy_learn(f.app, PREVIEW_DISPLAY_RENDERED, 4096, now_us() - 10_000_000);
    }
    wait_for(|| slow(PREVIEW_DISPLAY_RENDERED, 1024));
    assert!(slow(PREVIEW_DISPLAY_RENDERED, 1024));
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 0));
    // Half the measure (about 1.25 s per KB, not 2.5 s): 60 bytes are not slow
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 60));
    assert!(slow(PREVIEW_DISPLAY_RENDERED, 100));
    // The other kinds keep theirs
    assert!(!slow(PREVIEW_DISPLAY_DOC, 200 * 1024));
    assert!(!slow(PREVIEW_DISPLAY_TEXT, 1000 * 1024));
    teardown(f);
}
