//! after_frame: the function runs after the next frame of a shown window,
//! after the wait in a hidden one, never when cancelled; what it holds is
//! dropped after it (or on cancel); no handle without a frame clock. Needs
//! a display.

use crate::support::display::no_display;
use crate::support::{iterate, Suite};
use gtk4::prelude::*;
use lookin::widgets::after_frame::after_frame;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "after_frame",
    display: true,
    cases: &[("no_clock", no_clock), ("after_paint", after_paint), ("wait", wait), ("cancel", cancel)],
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with_borrow(Clone::clone)
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

/// Held by a function: "destroy <name>;" when dropped
struct Guard(&'static str);

impl Drop for Guard {
    fn drop(&mut self) {
        push(&format!("destroy {};", self.0));
    }
}

/// A function pushing "run <name> @<frames>;", holding a guard
fn run(name: &'static str, frames: &Rc<Cell<i32>>) -> impl FnOnce() + 'static {
    let guard = Guard(name);
    let frames = frames.clone();
    move || {
        let guard = guard; // the whole guard, dropped after the run
        push(&format!("run {} @{};", guard.0, frames.get()));
    }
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

fn window_with(child: &gtk4::Label) -> gtk4::Window {
    let win = gtk4::Window::new();
    win.set_child(Some(child));
    win.present();
    let end = Instant::now() + Duration::from_secs(2);
    while !child.is_mapped() && Instant::now() < end {
        iterate(false);
    }
    assert!(child.is_mapped());
    win
}

fn no_clock() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let frames = Rc::new(Cell::new(0));
    let loose = gtk4::Label::new(Some("x"));
    assert!(after_frame(&loose, 10, run("b", &frames)).is_none());
    // The function is dropped without running
    assert_eq!(calls(), "destroy b;");
    wait_calls(2);
    assert_eq!(calls(), "destroy b;");
}

fn after_paint() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let l = gtk4::Label::new(Some("shown"));
    let win = window_with(&l);
    let frames = Rc::new(Cell::new(0));
    let clock = win.frame_clock().expect("a frame clock");
    let id = clock.connect_after_paint(glib::clone!(
        #[strong]
        frames,
        move |_| frames.set(frames.get() + 1)
    ));
    // At rest: 200 ms without a frame
    let mut quiet = Instant::now();
    let mut seen = frames.get();
    while quiet.elapsed() < Duration::from_millis(200) {
        iterate(false);
        if frames.get() != seen {
            seen = frames.get();
            quiet = Instant::now();
        }
    }
    frames.set(0);
    // A long wait: only the frame (asked by after_frame) runs it
    let af = after_frame(&l, 5000, run("a", &frames));
    assert!(af.is_some());
    assert_eq!(calls(), "");
    wait_calls(2);
    assert_eq!(calls(), "run a @1;destroy a;");
    clock.disconnect(id);
    win.destroy();
}

fn wait() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let l = gtk4::Label::new(Some("hidden"));
    let win = window_with(&l);
    win.set_visible(false);
    for _ in 0..20 {
        iterate(false);
    }
    // No frame comes: the wait runs out; the handle dropped: still run
    let t0 = Instant::now();
    assert!(after_frame(&l, 30, || push("run NULL;")).is_some());
    wait_calls(1);
    assert_eq!(calls(), "run NULL;");
    assert!(t0.elapsed() >= Duration::from_millis(30));
    win.destroy();
}

fn cancel() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let l = gtk4::Label::new(Some("shown"));
    let win = window_with(&l);
    let frames = Rc::new(Cell::new(0));
    after_frame(&l, 0, run("a", &frames)).expect("a handle").cancel();
    assert_eq!(calls(), "destroy a;");
    // Without anything held
    after_frame(&l, 0, || push("run b;")).expect("a handle").cancel();
    wait_calls(2);
    assert_eq!(calls(), "destroy a;");
    win.destroy();
}
