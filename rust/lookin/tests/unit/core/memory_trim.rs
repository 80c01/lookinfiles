//! memory_trim: the trim of free memory.

use crate::support::Suite;
use lookin::core::memory_trim::{count, set_delay_ms, soon};

pub const SUITE: Suite =
    Suite { name: "memory_trim", display: false, cases: &[("debounced", debounced)], ..Suite::BASE };

/// Run the main loop for ms milliseconds
fn run_for(ms: u64) {
    let main_loop = glib::MainLoop::new(None, false);
    let l = main_loop.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || l.quit());
    main_loop.run();
}

#[cfg(target_env = "gnu")]
fn debounced() {
    set_delay_ms(50);
    let before = count();
    // Free scattered blocks, as a preview does
    let blocks: Vec<Vec<u8>> = (0..2000).map(|_| vec![1u8; 16 * 1024]).collect();
    drop(std::hint::black_box(blocks));

    // Calls closer than the delay: one trim, after the last one
    for _ in 0..5 {
        soon();
        run_for(20);
    }
    assert_eq!(count(), before);
    run_for(300);
    assert_eq!(count(), before + 1);

    // Nothing more without a new call
    run_for(150);
    assert_eq!(count(), before + 1);
    soon();
    run_for(300);
    assert_eq!(count(), before + 2);
}

#[cfg(not(target_env = "gnu"))]
fn debounced() {
    crate::support::skip("malloc_trim is glibc only");
}
