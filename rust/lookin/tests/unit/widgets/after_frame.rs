//! after_frame: the function runs after the next frame of a shown window,
//! after the wait in a hidden one, never when cancelled; destroy follows;
//! no handle without a frame clock. Needs a display.

use crate::support::display::no_display;
use crate::support::{iterate, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::widgets::after_frame::{after_frame_cancel, after_frame_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "after_frame",
    display: true,
    cases: &[("no_clock", no_clock), ("after_paint", after_paint), ("wait", wait), ("cancel", cancel)],
    ..Suite::BASE
};

thread_local! {
    static FRAMES: Cell<i32> = const { Cell::new(0) };
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with_borrow(Clone::clone)
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

unsafe extern "C" fn on_paint(_clock: *mut gtk4::gdk::ffi::GdkFrameClock, _data: *mut c_void) {
    FRAMES.set(FRAMES.get() + 1);
}

unsafe extern "C" fn on_run(data: *mut c_void) -> i32 {
    // SAFETY: data is a static C string of the case
    let d = unsafe { CStr::from_ptr(data as *const c_char) }.to_str().unwrap();
    push(&format!("run {d} @{};", FRAMES.get()));
    1 // ignored: once only
}

unsafe extern "C" fn on_destroy(data: *mut c_void) {
    // SAFETY: data is a static C string of the case
    let d = unsafe { CStr::from_ptr(data as *const c_char) }.to_str().unwrap();
    push(&format!("destroy {d};"));
}

unsafe extern "C" fn on_run_null(data: *mut c_void) -> i32 {
    assert!(data.is_null());
    push("run NULL;");
    0
}

/// Run the main loop until calls holds n ';' or a second is over
fn wait_calls(n: usize) {
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        if calls().matches(';').count() >= n {
            break;
        }
        iterate(false);
    }
    // Nothing more comes after
    for _ in 0..20 {
        iterate(false);
    }
}

fn window_with(child: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK initialized, child a new widget
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_child(win.cast(), child);
        g::gtk_window_present(win.cast());
        let end = Instant::now() + Duration::from_secs(2);
        while g::gtk_widget_get_mapped(child) == 0 && Instant::now() < end {
            iterate(false);
        }
        assert!(g::gtk_widget_get_mapped(child) != 0);
        win
    }
}

fn new(w: *mut GtkWidget, wait: u32, run: unsafe extern "C" fn(*mut c_void) -> i32, data: Option<&'static CStr>, destroy: bool) -> *mut c_void {
    // SAFETY: w NULL or a widget; data a static string
    unsafe {
        after_frame_new(
            w.cast(),
            wait,
            Some(run),
            data.map_or(null_mut(), |d| d.as_ptr() as *mut c_void),
            if destroy { Some(on_destroy) } else { None },
        )
        .cast()
    }
}

fn label(text: &CStr) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    unsafe { g::gtk_label_new(text.as_ptr()) }
}

fn no_clock() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    assert!(new(null_mut(), 10, on_run, Some(c"a"), true).is_null());
    let loose = label(c"x");
    // SAFETY: a new widget
    unsafe { glib::gobject_ffi::g_object_ref_sink(loose.cast()) };
    assert!(new(loose, 10, on_run, Some(c"b"), true).is_null());
    wait_calls(1);
    assert_eq!(calls(), "");
    // SAFETY: NULL is allowed; the reference taken above
    unsafe {
        after_frame_cancel(null_mut());
        glib::gobject_ffi::g_object_unref(loose.cast());
    }
}

fn after_paint() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let l = label(c"shown");
    let win = window_with(l);
    // SAFETY: the window's frame clock; the handler is disconnected below
    let id = unsafe {
        let cb: unsafe extern "C" fn(*mut gtk4::gdk::ffi::GdkFrameClock, *mut c_void) = on_paint;
        glib::gobject_ffi::g_signal_connect_data(
            g::gtk_widget_get_frame_clock(win).cast(),
            c"after-paint".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut gtk4::gdk::ffi::GdkFrameClock, *mut c_void), unsafe extern "C" fn()>(cb)),
            null_mut(),
            None,
            0,
        )
    };
    // At rest: 200 ms without a frame
    let mut quiet = Instant::now();
    let mut seen = FRAMES.get();
    while quiet.elapsed() < Duration::from_millis(200) {
        iterate(false);
        if FRAMES.get() != seen {
            seen = FRAMES.get();
            quiet = Instant::now();
        }
    }
    FRAMES.set(0);
    // A long wait: only the frame (asked by after_frame_new) runs it
    let af = new(l, 5000, on_run, Some(c"a"), true);
    assert!(!af.is_null());
    assert_eq!(calls(), "");
    wait_calls(2);
    assert_eq!(calls(), "run a @1;destroy a;");
    // SAFETY: the handler connected above, the window of the case
    unsafe {
        glib::gobject_ffi::g_signal_handler_disconnect(g::gtk_widget_get_frame_clock(win).cast(), id);
        g::gtk_window_destroy(win.cast());
    }
}

fn wait() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let l = label(c"hidden");
    let win = window_with(l);
    // SAFETY: the window of the case
    unsafe { g::gtk_widget_set_visible(win, 0) };
    for _ in 0..20 {
        iterate(false);
    }
    // No frame comes: the wait runs out; data NULL: no destroy
    let t0 = Instant::now();
    assert!(!new(l, 30, on_run_null, None, true).is_null());
    wait_calls(1);
    assert_eq!(calls(), "run NULL;");
    assert!(t0.elapsed() >= Duration::from_millis(30));
    // SAFETY: the window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}

fn cancel() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let l = label(c"shown");
    let win = window_with(l);
    let af = new(l, 0, on_run, Some(c"a"), true);
    // SAFETY: the handle of after_frame_new()
    unsafe { after_frame_cancel(af.cast()) };
    assert_eq!(calls(), "destroy a;");
    // Without destroy
    // SAFETY: as above
    unsafe { after_frame_cancel(new(l, 0, on_run, Some(c"b"), false).cast()) };
    wait_calls(2);
    assert_eq!(calls(), "destroy a;");
    // SAFETY: the window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}
