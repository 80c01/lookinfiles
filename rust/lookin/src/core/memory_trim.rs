//! Give the memory malloc keeps free back to the system
//! (core/memory_trim.rs). glibc only; elsewhere the calls do nothing.

use super::profile;
use crate::mainloop;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::time::Duration;

/// MEMORY_TRIM_DELAY_MS
const DELAY_MS: u32 = 2000;

thread_local! {
    static DELAY: Cell<u32> = const { Cell::new(DELAY_MS) };
    static TIMER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    static RUNNING: Cell<bool> = const { Cell::new(false) }; // a trim on its worker thread
    static WANTED: Cell<bool> = const { Cell::new(false) };  // asked again while it ran
}

/// Trims done so far: read by the test thread, written on the main one
static DONE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim() {
    extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: glibc's own function
    unsafe { malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn trim() {}

fn trim_thread() {
    let start = profile::start();
    let mut before = -1i64;
    if start != 0 {
        before = profile::memory().0;
    }
    trim();
    if start != 0 {
        let after = profile::memory().0;
        profile::done(start, || {
            format!("malloc_trim: {} MB given back ({} MB resident)", (before - after) / 1024, after / 1024)
                .into_bytes()
        });
    }
}

fn on_timer() {
    TIMER.set(None);
    if RUNNING.get() {
        WANTED.set(true);
        return;
    }
    RUNNING.set(true);
    mainloop::run_in_thread(trim_thread, |()| {
        RUNNING.set(false);
        DONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if WANTED.replace(false) {
            soon();
        }
    });
}

/// Trim once no call came for the delay
pub fn soon() {
    if cfg!(all(target_os = "linux", target_env = "gnu")) {
        if let Some(timer) = TIMER.take() {
            timer.remove();
        }
        let delay = Duration::from_millis(DELAY.get().into());
        let id = glib::timeout_add_local_full(delay, glib::Priority::LOW, || {
            on_timer();
            glib::ControlFlow::Break
        });
        TIMER.set(Some(id));
    }
}

/// Trims done so far
pub fn count() -> u32 {
    DONE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The delay of soon() (tests)
pub fn set_delay_ms(ms: u32) {
    DELAY.set(ms);
}
