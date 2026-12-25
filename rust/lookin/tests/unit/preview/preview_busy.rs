//! Unit tests of preview_busy (rust/lookin/src/preview/preview_busy.rs): the
//! notice built hidden above the preview, shown after the delay (dimming the
//! preview, the name in its label), moved at once to the next rendering
//! while shown, hidden by stop and after a cancellation, show_then running
//! its function once the notice is drawn (or at once when the preview is
//! not on screen, never when cancelled) and destroying its data in every
//! case, expect_slow from the start costs. Waits poll, up to a few seconds.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::gui::{first, last, next, same, to, visible};
use crate::support::{poll, setenv, Suite};
use gtk4::gio::Cancellable;
use gtk4::prelude::*;
use gtk4::{Align, Label, Overlay, Spinner, Widget, Window};
use lookin::core::app_types::App;
use lookin::preview::preview_busy::*;
use std::cell::Cell;
use std::ffi::c_int;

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

struct Fixture {
    win: Window,
    content: Label,
    wrap: Overlay,
    notice: Widget,
    label: Label,
    spinner: Spinner,
    app: App,
}

fn setup(shown: bool) -> Fixture {
    let app = app_new();
    let win = Window::new();
    win.set_default_size(400, 300);
    let content = Label::new(Some("previous"));
    let wrap = preview_busy_wrap(content.upcast_ref());
    assert!(same(&wrap.child().unwrap(), &content));
    let notice = next(&content);
    let (spinner, label) = (to(first(&notice)), to(last(&notice)));
    win.set_child(Some(&wrap));
    preview_busy_attach(app, &wrap);
    assert!(preview_busy_attached(app) != 0);
    if shown {
        win.present();
        assert!(poll(|| content.is_mapped()));
    }
    Fixture { win, content, wrap, notice, label, spinner, app }
}

fn teardown(f: Fixture) {
    preview_busy_stop(f.app);
    f.win.destroy();
    spin(20);
}

fn start(app: App, name: Option<&str>, c: Option<&Cancellable>) {
    preview_busy_start(app, name.map(str::as_bytes), c);
}

fn built() {
    if no_display() {
        return;
    }
    let f = setup(false);
    assert!(!visible(&f.notice));
    assert!(f.notice.has_css_class("preview-busy"));
    assert!(!f.notice.can_target());
    assert_eq!(f.notice.halign(), Align::Center);
    assert_eq!(f.notice.valign(), Align::Start);
    assert_eq!(f.notice.margin_top(), 24);
    assert_eq!(f.label.ellipsize(), gtk4::pango::EllipsizeMode::Middle);
    assert!(f.wrap.hexpands() && f.wrap.vexpands());
    // Without a notice: nothing happens
    let none = app_new();
    let c = Cancellable::new();
    start(none, Some("x"), Some(&c));
    preview_busy_stop(none);
    preview_busy_learn(none, PREVIEW_DISPLAY_TEXT, 100000, 0);
    teardown(f);
}

fn delay() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let c = Cancellable::new();
    // NULL or cancelled: no notice
    start(f.app, Some("a.txt"), None);
    let done = Cancellable::new();
    done.cancel();
    start(f.app, Some("a.txt"), Some(&done));
    spin(250);
    assert!(!visible(&f.notice));

    start(f.app, Some("a.txt"), Some(&c));
    spin(40); // before the delay
    assert!(!visible(&f.notice));
    assert!(poll(|| visible(&f.notice)));
    assert_eq!(f.label.text(), "Rendering a.txt…");
    assert!((f.content.opacity() - 0.45).abs() < 0.01);
    assert!(f.spinner.is_spinning());

    // Shown: the next rendering takes it at once
    let c2 = Cancellable::new();
    start(f.app, Some("b.md"), Some(&c2));
    assert!(visible(&f.notice));
    assert_eq!(f.label.text(), "Rendering b.md…");
    // The previous cancellable is no longer followed
    c.cancel();
    spin(50);
    assert!(visible(&f.notice));

    preview_busy_stop(f.app);
    assert!(!visible(&f.notice));
    assert!((f.content.opacity() - 1.0).abs() < 0.01);
    assert!(!f.spinner.is_spinning());
    // Stopped before the delay: never shown
    let c3 = Cancellable::new();
    start(f.app, Some("c"), Some(&c3));
    preview_busy_stop(f.app);
    spin(250);
    assert!(!visible(&f.notice));
    // A NULL name
    start(f.app, None, Some(&c3));
    assert!(poll(|| visible(&f.notice)));
    assert_eq!(f.label.text(), "Rendering …");
    // Cancelled: hidden once idle
    c3.cancel();
    assert!(visible(&f.notice));
    assert!(poll(|| !visible(&f.notice)));
    assert!((f.content.opacity() - 1.0).abs() < 0.01);
    // Cancelled before the delay: never shown
    let c4 = Cancellable::new();
    start(f.app, Some("d"), Some(&c4));
    c4.cancel();
    spin(250);
    assert!(!visible(&f.notice));
    teardown(f);
}

thread_local! {
    static THEN_CALLS: Cell<i32> = const { Cell::new(0) };
    static DESTROY_CALLS: Cell<i32> = const { Cell::new(0) };
}

/// Counts its drop, as the destroy notify of the C API did for data 7
struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        DESTROY_CALLS.set(DESTROY_CALLS.get() + 1);
    }
}

fn show(app: App, name: &str, c: Option<&Cancellable>, data: usize) {
    let guard = (data == 7).then(|| Guard);
    let then = Box::new(move || {
        let _held = &guard;
        THEN_CALLS.set(THEN_CALLS.get() + 1);
    });
    preview_busy_show_then(app, name.as_bytes(), c, then);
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
    let c = Cancellable::new();
    show(hidden.app, "a", Some(&c), 7);
    assert_eq!(calls(), (1, 1));
    assert!(!visible(&hidden.notice));
    show(hidden.app, "a", None, 7);
    assert_eq!(THEN_CALLS.get(), 2);
    // Cancelled: never run, destroyed
    let gone = Cancellable::new();
    gone.cancel();
    show(hidden.app, "a", Some(&gone), 7);
    assert_eq!(calls(), (2, 3));
    teardown(hidden);

    let f = setup(true);
    reset_calls();
    show(f.app, "slow.md", Some(&gone), 7);
    assert_eq!(calls(), (0, 1));
    // On screen: the notice at once, the function after its frame
    show(f.app, "slow.md", Some(&c), 7);
    assert!(visible(&f.notice));
    assert_eq!(f.label.text(), "Rendering slow.md…");
    assert_eq!(THEN_CALLS.get(), 0);
    assert!(poll(|| THEN_CALLS.get() >= 1));
    assert_eq!(calls(), (1, 2));
    // A second one for the same rendering replaces the first; stop drops it
    show(f.app, "slow.md", Some(&c), 7);
    show(f.app, "slow.md", Some(&c), 7);
    assert_eq!(DESTROY_CALLS.get(), 3);
    preview_busy_stop(f.app);
    assert_eq!(DESTROY_CALLS.get(), 4);
    spin(200);
    assert_eq!(THEN_CALLS.get(), 1);
    // A cancellation drops it too
    let c2 = Cancellable::new();
    show(f.app, "x", Some(&c2), 7);
    c2.cancel();
    assert_eq!(DESTROY_CALLS.get(), 5);
    spin(200);
    assert_eq!(THEN_CALLS.get(), 1);
    // NULL data: not destroyed
    let c3 = Cancellable::new();
    show(f.app, "y", Some(&c3), 0);
    assert!(poll(|| THEN_CALLS.get() >= 2));
    assert_eq!(calls(), (2, 5));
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
    hidden.win.set_visible(false);
    assert!(!hidden.content.is_mapped());
    preview_busy_learn(hidden.app, PREVIEW_DISPLAY_RENDERED, 4096, glib::monotonic_time() - 10_000_000);
    spin(2300);
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    teardown(hidden);
    let f = setup(true);
    // Too small to say anything: nothing learnt
    preview_busy_learn(f.app, PREVIEW_DISPLAY_RENDERED, 4095, glib::monotonic_time() - 10_000_000);
    spin(100);
    assert!(!slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    // A display of 4 KB that took 10 s: the cost becomes (2000 + 2.5 s) / 2 per KB
    f.content.queue_draw();
    preview_busy_learn(f.app, PREVIEW_DISPLAY_RENDERED, 4096, glib::monotonic_time() - 10_000_000);
    poll(|| slow(PREVIEW_DISPLAY_RENDERED, 1024));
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
