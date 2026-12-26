//! Unit tests of preview_full (rust/lookin/src/preview/preview_full.rs): the
//! bar hidden until a preview stops short, its text for bytes, pages and
//! slides (singular and plural), update_shown choosing slides or bytes, the
//! button asking the whole file at once under the limits (the preview
//! stale, the bar "Loading…", the button off), the confirmation above them
//! (Cancel keeps it, Load asks, another file shown meanwhile drops it),
//! reset forgetting another file's request, no bar: nothing. Needs a
//! display: skipped without one.

use crate::support::app::{app_new, while_ticking};
use crate::support::display::no_display;
use crate::support::gui::{all_of, click, find, first, is, last, next, same, sensitive, to, tooltip, visible};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Button, Label, Widget, Window};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::preview::preview_doc::PreviewDoc;
use lookin::preview::preview_full::FullUnit;
use lookin::preview::preview_full::*;
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use std::cell::{Cell, RefCell};
use std::path::Path;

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

thread_local! {
    static STALE: Cell<i32> = const { Cell::new(0) };
    static DIALOG_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn on_stale(_app: App) {
    STALE.set(STALE.get() + 1);
}

struct Fixture {
    app: App,
    win: Window,
    bar: Widget,
    label: Label,
    button: Button,
}

fn setup() -> Fixture {
    STALE.set(0);
    let app = app_new();
    app_events_subscribe(app, AppEvent::PreviewStale, Some(on_stale));
    let win = Window::new();
    let content = Label::new(Some("preview"));
    let wrap = preview_full_wrap(app, content.upcast_ref());
    assert!(is::<gtk4::Box>(&wrap));
    let bar = first(&wrap);
    assert!(same(&next(&bar), &content));
    let (label, button) = (to(first(&bar)), to(last(&bar)));
    win.set_child(Some(&window_overlay_new(Some(&wrap))));
    app.window.set(Some(&win));
    win.present();
    Fixture { app, win, bar, label, button }
}

fn teardown(f: Fixture) {
    let app = f.app;
    f.win.destroy();
    drop(f); // (what it holds would keep the widgets)
             // The bar gone with its box: the calls do nothing
    assert!(!preview_full_has_bar(app));
    assert!(!wanted(app, Some("/a")));
    update(app, Some("/a"), 1, 2);
    app_events_free(app);
}

fn update(app: App, path: Option<&str>, shown: i64, total: i64) {
    preview_full_update(app, path.map(Path::new), shown, total);
}

fn update_count(app: App, path: &str, shown: i64, total: i64, kind: FullUnit) {
    preview_full_update_count(app, Some(Path::new(path)), shown, total, kind);
}

fn wanted(app: App, path: Option<&str>) -> bool {
    preview_full_wanted(app, path.map(Path::new))
}

fn reset(app: App, path: &str) {
    preview_full_reset(app, Some(Path::new(path)));
}

/// The dialog, once it is there, answered: 0 OK, 1 Cancel, 2 OK with another
/// file shown meanwhile, 3 dismissed; its message (the label that wraps) kept
fn drive(app: App, win: &Window, answer: i32) {
    let Some(dialog) = find::<AppDialog>(win) else { return };
    let message = all_of::<Label>(&dialog).into_iter().filter(Label::wraps).last();
    DIALOG_TEXT.set(message.map(|l| l.text().into()));
    if answer == 2 {
        update(app, Some("/other"), 1, 2);
    }
    match answer {
        3 => dismiss_top(win),
        1 => dialog.response(APP_RESPONSE_CANCEL),
        _ => dialog.response(APP_RESPONSE_OK),
    }
}

/// A click, the dialog it may show answered
fn click_and(f: &Fixture, answer: i32) {
    DIALOG_TEXT.set(None);
    let (app, win) = (f.app, f.win.clone());
    while_ticking(5, move || drive(app, &win, answer), || click(&f.button));
}

fn click_answer(f: &Fixture, a: i32) {
    click_and(f, a);
    assert!(DIALOG_TEXT.with_borrow(Option::is_some));
}

/// A click that must not ask: a dialog that comes anyway is cancelled
fn click_direct(f: &Fixture) {
    click_and(f, 1);
    assert!(DIALOG_TEXT.with_borrow(Option::is_none));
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
    assert!(!visible(&f.bar));
    assert_eq!(f.button.label().as_deref(), Some("Load Whole File"));
    assert!(!f.button.is_focusable());
    assert_eq!(tooltip(&f.button).as_deref(), Some("Load Whole File into the Preview"));
    assert!(!wanted(app, None));
    // Whole, or nothing shown: hidden
    update(app, Some("/a"), 10, 10);
    assert!(!visible(&f.bar));
    update(app, Some("/a"), -1, 10);
    assert!(!visible(&f.bar));
    update(app, None, 1, 10);
    assert!(!visible(&f.bar));
    // Bytes
    update(app, Some("/a"), 1000, 2000000);
    assert!(visible(&f.bar));
    assert_eq!(f.label.text(), "Partial preview: 1.0\u{a0}kB of 2.0\u{a0}MB shown");
    // Pages and slides, by the total
    update_count(app, "/a", 0, 1 + 1, FullUnit::Pages);
    assert_eq!(f.label.text(), "Partial preview: 0 of 2 pages shown");
    update_count(app, "/a", 1, 3, FullUnit::Pages);
    assert_eq!(f.label.text(), "Partial preview: 1 of 3 pages shown");
    update_count(app, "/a", 0, 1, FullUnit::Slides);
    assert_eq!(f.label.text(), "Partial preview: 0 of 1 slide drawn");
    update_count(app, "/a", 3, 7, FullUnit::Slides);
    assert_eq!(f.label.text(), "Partial preview: 3 of 7 slides drawn");
    // update_shown: slides while some are not drawn, else the bytes
    let mut doc = PreviewDoc::new();
    doc.parts = 9;
    doc.parts_drawn = 4;
    preview_full_update_shown(app, Some(Path::new("/a")), Some(&doc), 5, 10);
    assert_eq!(f.label.text(), "Partial preview: 4 of 9 slides drawn");
    doc.parts_drawn = 9;
    preview_full_update_shown(app, Some(Path::new("/a")), Some(&doc), 5, 10);
    assert_eq!(f.label.text(), "Partial preview: 5 bytes of 10 bytes shown");
    preview_full_update_shown(app, Some(Path::new("/a")), None, -1, 10);
    assert!(!visible(&f.bar));

    // The button under the limit: asked at once
    update(app, Some("/a"), 10, 64 * 1024 * 1024);
    assert!(!wanted(app, Some("/a")));
    click_direct(&f);
    assert!(wanted(app, Some("/a")));
    assert!(!wanted(app, Some("/b")));
    assert!(!wanted(app, None));
    assert_eq!(STALE.get(), 1);
    assert_eq!(f.label.text(), "Loading the whole file…");
    assert!(!sensitive(&f.button));
    // Shown again in part: the button back
    update(app, Some("/a"), 10, 20);
    assert!(sensitive(&f.button));
    // reset: the same file keeps its request and bar
    reset(app, "/a");
    assert!(wanted(app, Some("/a")));
    assert!(visible(&f.bar));
    // another forgets both
    reset(app, "/b");
    assert!(!wanted(app, Some("/a")));
    assert!(!visible(&f.bar));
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
    assert!(sensitive(&f.button));
    // Dismissed: kept too
    click_answer(&f, 3);
    assert!(!wanted(app, Some("/big")));
    assert_eq!(STALE.get(), 0);
    // Load
    click_answer(&f, 0);
    assert!(wanted(app, Some("/big")));
    assert_eq!(STALE.get(), 1);
    // Another file shown while it asks: dropped
    update_count(app, "/doc", 1, 101, FullUnit::Pages);
    click_answer(&f, 2);
    assert!(dialog_text().contains("This document has 101 pages."));
    assert!(!wanted(app, Some("/doc")));
    assert!(!wanted(app, Some("/other")));
    assert_eq!(STALE.get(), 1);
    // 100 pages: no question; 101 slides: one
    update_count(app, "/doc", 1, 100, FullUnit::Pages);
    click_direct(&f);
    assert!(wanted(app, Some("/doc")));
    update_count(app, "/s", 1, 101, FullUnit::Slides);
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
    let app = app_new();
    update(app, Some("/a"), 1, 2);
    update_count(app, "/a", 1, 2, FullUnit::Pages);
    preview_full_update_shown(app, Some(Path::new("/a")), None, 1, 2);
    reset(app, "/a");
    assert!(!wanted(app, Some("/a")));
}
