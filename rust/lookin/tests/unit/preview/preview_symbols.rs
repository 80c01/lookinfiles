//! Unit tests of preview_symbols (rust/lookin/src/preview/preview_symbols.rs):
//! the symbols of a source preview listed by the tag bar, at their lines
//! moved by the first line, sorted by line, the language of a script from
//! its first line; nothing for a format without symbols, a NULL text, no
//! preview cancellable; a scan whose preview was replaced meanwhile is
//! dropped. Waits poll. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{cstr, iterate, Suite};
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::preview::preview_symbols::preview_symbols_start;
use lookin::preview::preview_tagbar::{preview_tagbar_list, preview_tagbar_set_shown, preview_tagbar_wrap};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_symbols",
    display: true,
    cases: &[("symbols", symbols), ("dropped", dropped)],
    ..Suite::BASE
};

struct Fixture {
    app: *mut AppData,
    win: *mut g::GtkWidget,
    buffer: *mut g::GtkTextBuffer,
    vadj: *mut g::GtkAdjustment,
}

fn setup() -> Fixture {
    // SAFETY: a zeroed AppData is what g_new0() gave; GTK is started
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).settings.preview_tagbar = 1;
        (*app).preview_cancellable = gio::g_cancellable_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 400);
        let view = g::gtk_text_view_new();
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        g::gtk_window_set_child(win.cast(), preview_tagbar_wrap(app, sw, view));
        let buffer = gobject::g_object_ref(g::gtk_text_view_get_buffer(view.cast()).cast()).cast();
        let vadj = gobject::g_object_ref(g::gtk_scrollable_get_vadjustment(view.cast()).cast()).cast();
        let text: String = (0..60).map(|i| format!("line {i}\n")).collect();
        let t = cstr(&text);
        g::gtk_text_buffer_set_text(buffer, t.as_ptr(), -1);
        g::gtk_window_present(win.cast());
        preview_tagbar_set_shown(app, 1);
        Fixture { app, win, buffer, vadj }
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's objects
    unsafe {
        gio::g_cancellable_cancel((*f.app).preview_cancellable);
        g::gtk_window_destroy(f.win.cast());
        gobject::g_object_unref(f.buffer.cast());
        gobject::g_object_unref(f.vadj.cast());
        gobject::g_object_unref((*f.app).preview_cancellable.cast());
        (*f.app).preview_cancellable = null_mut();
    }
    // app kept (leaked): a scan cancelled meanwhile still reads it when it returns
}

fn n_rows(f: &Fixture) -> c_uint {
    // SAFETY: the fixture's app; the list's model
    unsafe {
        let list = preview_tagbar_list(f.app);
        if list.is_null() {
            return 0;
        }
        gio::g_list_model_get_n_items(g::gtk_list_view_get_model(list.cast()).cast())
    }
}

fn spin_until_rows(f: &Fixture, want: c_uint) -> bool {
    let cap = Instant::now() + Duration::from_secs(10);
    while n_rows(f) != want && Instant::now() < cap {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    n_rows(f) == want
}

/// Run the loop while a scan finishes: its task gone with its reference
fn spin_task(r: *mut gobject::GWeakRef) {
    let cap = Instant::now() + Duration::from_secs(10);
    while Instant::now() < cap {
        // SAFETY: an initialized weak reference
        let o = unsafe { gobject::g_weak_ref_get(r) };
        if o.is_null() {
            break;
        }
        // SAFETY: the reference just taken
        unsafe { gobject::g_object_unref(o) };
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The cancellable's last reference held by the scan: gone once it ended
fn wait_scan_end(owner: *mut gio::GCancellable) {
    // SAFETY: a zeroed GWeakRef is initialized by g_weak_ref_init()
    let mut r: gobject::GWeakRef = unsafe { std::mem::zeroed() };
    // SAFETY: a live object, our reference dropped
    unsafe {
        gobject::g_weak_ref_init(&mut r, owner.cast());
        gobject::g_object_unref(owner.cast());
    }
    spin_task(&mut r);
    // SAFETY: the weak reference initialized above
    unsafe {
        assert!(gobject::g_weak_ref_get(&mut r).is_null());
        gobject::g_weak_ref_clear(&mut r);
    }
}

/// The line row i moves the cursor to (row 0: the symbols' kind, "Functions")
fn row_line(f: &Fixture, i: c_uint) -> c_int {
    // SAFETY: the tag bar's list; the fixture's buffer
    unsafe {
        gobject::g_signal_emit_by_name(preview_tagbar_list(f.app).cast(), c"activate".as_ptr(), i);
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_mark(f.buffer, &mut it, g::gtk_text_buffer_get_insert(f.buffer));
        g::gtk_text_iter_get_line(&it)
    }
}

const C_TEXT: &str = "static int helper(int a) {\n    return a;\n}\n\nint main(void) {\n    return 0;\n}\n";

fn start(app: *mut AppData, name: &str, text: Option<&str>, first_line: c_int) {
    let n = cstr(name);
    let t = text.map(cstr);
    // SAFETY: NULL or the app; C strings
    unsafe { preview_symbols_start(app, n.as_ptr(), t.as_ref().map_or(null::<c_char>(), |t| t.as_ptr()), first_line) };
}

/// A new preview: its cancellable replaces the old one
fn new_preview(f: &Fixture, cancel: bool) {
    // SAFETY: the fixture's app
    unsafe {
        if cancel {
            gio::g_cancellable_cancel((*f.app).preview_cancellable);
        }
        gobject::g_object_unref((*f.app).preview_cancellable.cast());
        (*f.app).preview_cancellable = gio::g_cancellable_new();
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
    start(null_mut(), "a.c", Some(C_TEXT), 0);
    // SAFETY: the fixture's app and its cancellable
    unsafe {
        let keep = (*f.app).preview_cancellable;
        (*f.app).preview_cancellable = null_mut();
        start(f.app, "a.c", Some(C_TEXT), 0);
        (*f.app).preview_cancellable = keep;
        // A scan holds a reference to its preview's cancellable: none
        let mut r: gobject::GWeakRef = std::mem::zeroed();
        gobject::g_weak_ref_init(&mut r, keep.cast());
        gobject::g_object_add_weak_pointer(keep.cast(), (&mut (*f.app).preview_cancellable as *mut *mut gio::GCancellable).cast());
        gobject::g_object_unref(keep.cast());
        assert!(gobject::g_weak_ref_get(&mut r).is_null());
        gobject::g_weak_ref_clear(&mut r);
        assert!((*f.app).preview_cancellable.is_null());
        (*f.app).preview_cancellable = gio::g_cancellable_new();

        // The preview replaced (not cancelled) while it scans: dropped
        let old = gobject::g_object_ref((*f.app).preview_cancellable.cast()).cast::<gio::GCancellable>();
        start(f.app, "a.c", Some(C_TEXT), 0);
        new_preview(&f, false);
        wait_scan_end(old);
    }
    assert_eq!(n_rows(&f), 0);

    // A scan that ends while the preview is the same: listed
    start(f.app, "a.c", Some(C_TEXT), 0);
    assert!(spin_until_rows(&f, 3));
    teardown(f);
}
