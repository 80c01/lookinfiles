//! memory_trim: the trim of free memory.

use crate::support::Suite;
use lookin::core::memory_trim::{memory_trim_count, memory_trim_set_delay_ms, memory_trim_soon};

pub const SUITE: Suite = Suite { name: "memory_trim", display: false, cases: &[("debounced", debounced)], ..Suite::BASE };

/// Run the main loop for ms milliseconds
fn run_for(ms: u64) {
    let main_loop = glib::MainLoop::new(None, false);
    let l = main_loop.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || l.quit());
    main_loop.run();
}

#[cfg(target_env = "gnu")]
fn debounced() {
    memory_trim_set_delay_ms(50);
    let before = memory_trim_count();
    // Free scattered blocks, as a preview does
    // SAFETY: blocks from g_malloc, each freed once
    unsafe {
        let blocks: Vec<*mut std::ffi::c_void> = (0..2000).map(|_| glib::ffi::g_malloc(16 * 1024)).collect();
        for b in blocks {
            glib::ffi::g_free(b);
        }
    }

    // Calls closer than the delay: one trim, after the last one
    for _ in 0..5 {
        memory_trim_soon();
        run_for(20);
    }
    assert_eq!(memory_trim_count(), before);
    run_for(300);
    assert_eq!(memory_trim_count(), before + 1);

    // Nothing more without a new call
    run_for(150);
    assert_eq!(memory_trim_count(), before + 1);
    memory_trim_soon();
    run_for(300);
    assert_eq!(memory_trim_count(), before + 2);
}

#[cfg(not(target_env = "gnu"))]
fn debounced() {
    crate::support::skip("malloc_trim is glibc only");
}
