//! Run a function once a widget's next frame is on screen
//! (src/widgets/after_frame.h): what was just changed (a selected row, a
//! notice) is drawn before work that keeps the main loop busy.

use crate::gtk_glue::{self, GtkWidget};
use gtk4::gdk;
use gtk4::glib::{self, ControlFlow, Priority, SignalHandlerId, SourceId};
use gtk4::prelude::*;
use std::ffi::c_void;
use std::time::Duration;

type SourceFunc = unsafe extern "C" fn(*mut c_void) -> i32;
type DestroyNotify = unsafe extern "C" fn(*mut c_void);

/// The handle C holds (AfterFrame*): freed after the run or by
/// after_frame_cancel()
pub struct AfterFrame {
    func: Option<SourceFunc>,
    data: *mut c_void,
    destroy: Option<DestroyNotify>,
    clock: gdk::FrameClock,
    paint: Option<SignalHandlerId>,
    wait: Option<SourceId>,
    idle: Option<SourceId>,
}

/// Disconnects, removes the sources left, then destroy(data)
///
/// # Safety
/// `af` is a live handle of after_frame_new(), not used after.
unsafe fn free(af: *mut AfterFrame) {
    let mut af = Box::from_raw(af);
    if let Some(id) = af.paint.take() {
        af.clock.disconnect(id);
    }
    if let Some(id) = af.wait.take() {
        id.remove();
    }
    if let Some(id) = af.idle.take() {
        id.remove();
    }
    if let Some(destroy) = af.destroy {
        if !af.data.is_null() {
            destroy(af.data);
        }
    }
}

/// Painted (or waited enough): run out of the frame clock
///
/// # Safety
/// `af` is a live handle.
unsafe fn schedule(af: *mut AfterFrame) {
    let a = &mut *af;
    if let Some(id) = a.paint.take() {
        a.clock.disconnect(id);
    }
    if let Some(id) = a.wait.take() {
        id.remove();
    }
    if a.idle.is_none() {
        // Above idle priority: a text view validating a large buffer keeps
        // the main loop busy just below the redraw priority
        a.idle = Some(glib::idle_add_local_full(Priority::DEFAULT, move || {
            // SAFETY: the idle is removed when the handle is freed
            unsafe {
                // The source ends with this run: not removed by free()
                (*af).idle = None;
                if let Some(func) = (*af).func {
                    func((*af).data);
                }
                free(af);
            }
            ControlFlow::Break
        }));
    }
}

/// fn(data) runs once from the main loop (idle) after the next frame of
/// widget is painted, or after max_wait_ms if none comes; destroy(data)
/// follows. NULL without running fn when widget has no frame clock.
///
/// # Safety
/// `widget` is NULL or a widget; fn and destroy take data.
#[no_mangle]
pub unsafe extern "C" fn after_frame_new(widget: *mut GtkWidget, max_wait_ms: u32, func: Option<SourceFunc>, data: *mut c_void, destroy: Option<DestroyNotify>) -> *mut AfterFrame {
    if widget.is_null() {
        return std::ptr::null_mut();
    }
    gtk_glue::adopt();
    let widget = gtk_glue::borrow_c(widget);
    let Some(clock) = widget.frame_clock() else {
        return std::ptr::null_mut();
    };
    let af = Box::into_raw(Box::new(AfterFrame { func, data, destroy, clock: clock.clone(), paint: None, wait: None, idle: None }));
    // SAFETY (both): the handler and the timeout go with the handle
    (*af).paint = Some(clock.connect_after_paint(move |_| unsafe { schedule(af) }));
    (*af).wait = Some(glib::timeout_add_local(Duration::from_millis(max_wait_ms as u64), move || {
        unsafe {
            (*af).wait = None;
            schedule(af);
        }
        ControlFlow::Break
    }));
    widget.queue_draw();
    af
}

/// Not run any more; destroy(data) is called
///
/// # Safety
/// `af` is NULL or a live handle, not used after.
#[no_mangle]
pub unsafe extern "C" fn after_frame_cancel(af: *mut AfterFrame) {
    if !af.is_null() {
        free(af);
    }
}
