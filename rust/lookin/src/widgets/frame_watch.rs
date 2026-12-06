//! Frame timings for the performance probe (src/widgets/frame_watch.h):
//! with LOOKIN_PROFILE set, each frame of the window is timed from its
//! frame clock's "before-paint" to its "after-paint", the first one is
//! marked "first frame", and the first idle moment after it ends the
//! start-up. Does nothing without the variable.

use crate::core::profile::{profile_enabled, profile_frame, profile_mark, profile_startup_done, ProfileFramePhases};
use crate::gtk_glue::{self, GtkWidget};
use gtk4::glib::{self, ControlFlow, Priority};
use gtk4::prelude::*;
use std::cell::Cell;

/// The frame being timed. Our handlers run after GTK's own for each phase
/// (connected after them, at the window's realize): each one marks the end
/// of its phase.
struct Frame {
    start_us: Cell<i64>,
    /// End of the last phase run
    phase_end_us: Cell<i64>,
    phases: Cell<(i64, i64, i64)>,
    painted: Cell<bool>,
    first_seen: Cell<bool>,
}

thread_local! {
    static FRAME: Frame = const {
        Frame {
            start_us: Cell::new(0),
            phase_end_us: Cell::new(0),
            phases: Cell::new((-1, -1, -1)),
            painted: Cell::new(false),
            first_seen: Cell::new(false),
        }
    };
}

/// The time since the end of the previous phase
fn phase_done(f: &Frame) -> i64 {
    let now = glib::monotonic_time();
    let spent = now - f.phase_end_us.get();
    f.phase_end_us.set(now);
    spent
}

fn on_before_paint() {
    FRAME.with(|f| {
        let now = glib::monotonic_time();
        f.start_us.set(now);
        f.phase_end_us.set(now);
        f.phases.set((-1, -1, -1));
        f.painted.set(false);
    });
}

/// End of a phase: 0 update, 1 layout, 2 paint
fn on_phase(phase: usize) {
    FRAME.with(|f| {
        if f.start_us.get() != 0 {
            let spent = phase_done(f);
            let mut p = f.phases.get();
            match phase {
                0 => p.0 = spent,
                1 => p.1 = spent,
                _ => p.2 = spent,
            }
            f.phases.set(p);
        }
        if phase == 2 {
            f.painted.set(true);
        }
    });
}

fn on_after_paint() {
    let first = FRAME.with(|f| {
        if f.start_us.get() == 0 {
            return false;
        }
        let (update_us, layout_us, paint_us) = f.phases.get();
        let phases = ProfileFramePhases { update_us, layout_us, paint_us };
        // SAFETY: phases lives for the call
        unsafe { profile_frame(glib::monotonic_time() - f.start_us.get(), f.painted.get() as i32, &phases) };
        f.start_us.set(0);
        !f.first_seen.replace(true)
    });
    if first {
        // SAFETY: a static label
        unsafe { profile_mark(c"first frame".as_ptr()) };
        // Below the redraws and the results already queued
        glib::idle_add_local_full(Priority::LOW, || {
            profile_startup_done();
            ControlFlow::Break
        });
    }
}

/// Watch the frames of window (call before it is shown)
///
/// # Safety
/// `window` is a widget.
#[no_mangle]
pub unsafe extern "C" fn frame_watch_attach(window: *mut GtkWidget) {
    if profile_enabled() == 0 {
        return;
    }
    gtk_glue::adopt();
    gtk_glue::borrow_c(window).connect_realize(|window| {
        let Some(clock) = window.frame_clock() else { return };
        clock.connect_before_paint(|_| on_before_paint());
        clock.connect_update(|_| on_phase(0));
        clock.connect_layout(|_| on_phase(1));
        clock.connect_paint(|_| on_phase(2));
        clock.connect_after_paint(|_| on_after_paint());
    });
}
