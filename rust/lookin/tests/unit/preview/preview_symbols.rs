//! Unit tests of preview_symbols (rust/lookin/src/preview/preview_symbols.rs):
//! the symbols of a source preview listed by the tag bar, at their lines
//! moved by the first line, sorted by line, the language of a script from
//! its first line; nothing for a format without symbols, a NULL text, no
//! preview cancellable; a scan whose preview was replaced meanwhile is
//! dropped. Waits poll. Needs a display: skipped without one.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::{wait_for, Suite};
use gtk4::gio::Cancellable;
use gtk4::prelude::*;
use gtk4::{ListView, ScrolledWindow, TextBuffer, TextView, Window};
use lookin::core::app_types::App;
use lookin::preview::preview_symbols::preview_symbols_start;
use lookin::preview::preview_tagbar::{preview_tagbar_list, preview_tagbar_set_shown, preview_tagbar_wrap};
use std::ffi::{c_int, c_uint};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "preview_symbols",
    display: true,
    cases: &[("symbols", symbols), ("dropped", dropped)],
    ..Suite::BASE
};

const TEN_SECONDS: Duration = Duration::from_secs(10);

struct Fixture {
    app: App,
    win: Window,
    buffer: TextBuffer,
}

fn setup() -> Fixture {
    let app = app_new();
    app.settings_update(|s| s.preview_tagbar = true);
    app.preview_cancellable.set(Some(Cancellable::new()));
    let win = Window::new();
    win.set_default_size(800, 400);
    let view = TextView::new();
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    win.set_child(Some(&preview_tagbar_wrap(app, sw.upcast_ref(), &view)));
    let buffer = view.buffer();
    let text: String = (0..60).map(|i| format!("line {i}\n")).collect();
    buffer.set_text(&text);
    win.present();
    preview_tagbar_set_shown(app, true);
    Fixture { app, win, buffer }
}

fn teardown(f: Fixture) {
    f.app.preview_cancellable.get().expect("a cancellable").cancel();
    f.win.destroy();
    f.app.preview_cancellable.clear();
    // app kept (leaked): a scan cancelled meanwhile still reads it when it returns
}

fn list(f: &Fixture) -> Option<ListView> {
    preview_tagbar_list(f.app).and_downcast()
}

fn n_rows(f: &Fixture) -> c_uint {
    list(f).map_or(0, |l| l.model().unwrap().n_items())
}

fn spin_until_rows(f: &Fixture, want: c_uint) -> bool {
    wait_for(TEN_SECONDS, || n_rows(f) == want)
}

/// The cancellable's last reference held by the scan: gone once it ended
fn wait_scan_end(owner: Cancellable) {
    let weak = owner.downgrade();
    drop(owner);
    assert!(wait_for(TEN_SECONDS, || weak.upgrade().is_none()));
}

/// The line row i moves the cursor to (row 0: the symbols' kind, "Functions")
fn row_line(f: &Fixture, i: c_uint) -> c_int {
    list(f).expect("the list").emit_by_name::<()>("activate", &[&i]);
    f.buffer.iter_at_mark(&f.buffer.get_insert()).line()
}

const C_TEXT: &str = "static int helper(int a) {\n    return a;\n}\n\nint main(void) {\n    return 0;\n}\n";

fn start(app: App, name: &str, text: Option<&str>, first_line: c_int) {
    preview_symbols_start(app, name.as_bytes(), text.map(str::as_bytes), first_line);
}

/// A new preview: its cancellable replaces the old one
fn new_preview(f: &Fixture, cancel: bool) {
    let old = f.app.preview_cancellable.replace(Some(Cancellable::new()));
    if cancel {
        old.expect("a cancellable").cancel();
    }
}

fn symbols() {
    if no_display() {
        return;
    }
    let f = setup();
    // C: helper at line 0, main at line 4; moved by the first line
    start(f.app, "a.c", Some(C_TEXT), 10);
    assert!(spin_until_rows(&f, 3));
    assert_eq!(row_line(&f, 1), 10);
    assert_eq!(row_line(&f, 2), 14);

    // A new preview's scan replaces them: Python, from line 0
    new_preview(&f, true);
    start(f.app, "b.py", Some("def one():\n    pass\n\n\ndef two():\n    pass\ndef three():\n    pass\n"), 0);
    assert!(spin_until_rows(&f, 4));
    assert_eq!(row_line(&f, 1), 0);
    assert_eq!(row_line(&f, 2), 4);
    assert_eq!(row_line(&f, 3), 6);
    teardown(f);

    // No extension: the language from the first line (a new tag bar: its
    // groups expanded)
    let f = setup();
    start(f.app, "script", Some("#!/usr/bin/env python3\n\ndef run():\n    pass\n"), 0);
    assert!(spin_until_rows(&f, 2));
    assert_eq!(row_line(&f, 1), 2);
    teardown(f);

    // A class and its method: a group of each kind
    let f = setup();
    start(f.app, "k.py", Some("class K:\n    def m(self):\n        pass\n"), 0);
    assert!(spin_until_rows(&f, 4));
    assert_eq!(row_line(&f, 1), 0);
    assert_eq!(row_line(&f, 3), 1);
    teardown(f);
}

fn dropped() {
    if no_display() {
        return;
    }
    let f = setup();
    // Not a scanned format, NULL text, NULL app: nothing started
    start(f.app, "e.md", Some("# Title\n"), 0);
    start(f.app, "a.c", None, 0);
    let keep = f.app.preview_cancellable.take();
    start(f.app, "a.c", Some(C_TEXT), 0);
    // A scan holds a reference to its preview's cancellable: none
    assert_eq!(keep.expect("a cancellable").ref_count(), 1);
    f.app.preview_cancellable.set(Some(Cancellable::new()));

    // The preview replaced (not cancelled) while it scans: dropped
    let old = f.app.preview_cancellable.get().unwrap();
    start(f.app, "a.c", Some(C_TEXT), 0);
    new_preview(&f, false);
    wait_scan_end(old);
    assert_eq!(n_rows(&f), 0);

    // A scan that ends while the preview is the same: listed
    start(f.app, "a.c", Some(C_TEXT), 0);
    assert!(spin_until_rows(&f, 3));
    teardown(f);
}
