//! Give the memory malloc keeps free back to the system
//! (src/core/memory_trim.h). glibc only; elsewhere the calls do nothing.

use crate::mainloop;
use std::cell::Cell;
use std::ffi::{c_char, c_uint};

/// MEMORY_TRIM_DELAY_MS
const DELAY_MS: c_uint = 2000;

thread_local! {
    static DELAY: Cell<c_uint> = const { Cell::new(DELAY_MS) };
    static TIMER: Cell<c_uint> = const { Cell::new(0) };
    static RUNNING: Cell<bool> = const { Cell::new(false) }; // a trim on its worker thread
    static WANTED: Cell<bool> = const { Cell::new(false) };  // asked again while it ran
}

/// Trims done so far: read by the test thread, written on the main one
static DONE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

extern "C" {
    fn profile_start() -> i64;
    fn profile_done(start_us: i64, format: *const c_char, ...);
    fn profile_memory(rss_kb: *mut i64, peak_kb: *mut i64) -> crate::glib::Gboolean;
}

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
    // SAFETY: the profile functions of src/core/profile.h
    unsafe {
        let start = profile_start();
        let (mut before, mut after, mut peak) = (-1i64, -1i64, -1i64);
        if start != 0 {
            profile_memory(&mut before, &mut peak);
        }
        trim();
        if start != 0 {
            profile_memory(&mut after, &mut peak);
            profile_done(start, c"malloc_trim: %lld MB given back (%lld MB resident)".as_ptr(), (before - after) / 1024, after / 1024);
        }
    }
}

fn on_timer() {
    TIMER.set(0);
    if RUNNING.get() {
        WANTED.set(true);
        return;
    }
    RUNNING.set(true);
    mainloop::run_in_thread(trim_thread, |()| {
        RUNNING.set(false);
        DONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if WANTED.replace(false) {
            memory_trim_soon();
        }
    });
}

#[no_mangle]
pub extern "C" fn memory_trim_soon() {
    if cfg!(all(target_os = "linux", target_env = "gnu")) {
        let timer = TIMER.get();
        if timer != 0 {
            // SAFETY: our own pending source
            unsafe { mainloop::g_source_remove(timer) };
        }
        TIMER.set(mainloop::timeout_once(mainloop::PRIORITY_LOW, DELAY.get(), on_timer));
    }
}

#[no_mangle]
pub extern "C" fn memory_trim_count() -> c_uint {
    DONE.load(std::sync::atomic::Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn memory_trim_set_delay_ms(ms: c_uint) {
    DELAY.set(ms);
}
