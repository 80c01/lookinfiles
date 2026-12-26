//! Run a function once a widget's next frame is on screen
//! (widgets/after_frame.rs): what was just changed (a selected row, a
//! notice) is drawn before work that keeps the main loop busy.

#![forbid(unsafe_code)]

use gtk4::gdk;
use gtk4::glib::{self, ControlFlow, Priority, SignalHandlerId, SourceId};
use gtk4::prelude::*;
use std::time::Duration;

struct WaitState {
    func: Option<Box<dyn FnOnce()>>,
    clock: gdk::FrameClock,
    paint: Option<SignalHandlerId>,
    wait: Option<SourceId>,
    idle: Option<SourceId>,
}

type WaitRc = std::rc::Rc<std::cell::RefCell<WaitState>>;

/// A run waiting for a frame (after_frame()): its handler and sources hold
/// it until it runs or FrameWait::cancel()
pub struct FrameWait(WaitRc);

impl WaitState {
    /// Disconnects and removes the frame handler and the timeout
    fn stop(&mut self) {
        if let Some(id) = self.paint.take() {
            self.clock.disconnect(id);
        }
        if let Some(id) = self.wait.take() {
            id.remove();
        }
    }
}

fn wait_schedule(state: &WaitRc) {
    let mut s = state.borrow_mut();
    s.stop();
    if s.idle.is_none() {
        let state = state.clone();
        // Above idle priority: a text view validating a large buffer keeps
        // the main loop busy just below the redraw priority
        s.idle = Some(glib::idle_add_local_full(Priority::DEFAULT, move || {
            let func = {
                let mut s = state.borrow_mut();
                s.idle = None; // the source ends with this run
                s.func.take()
            };
            if let Some(func) = func {
                func();
            }
            ControlFlow::Break
        }));
    }
}

/// func runs once from the main loop (idle) after the next frame of widget
/// is painted, or after max_wait_ms if none comes.
/// None without running func when widget has no frame clock. Dropping the
/// handle without cancel() lets the run happen.
pub fn after_frame(
    widget: &impl IsA<gtk4::Widget>,
    max_wait_ms: u32,
    func: impl FnOnce() + 'static,
) -> Option<FrameWait> {
    let clock = widget.frame_clock()?;
    let state: WaitRc = std::rc::Rc::new(std::cell::RefCell::new(WaitState {
        func: Some(Box::new(func)),
        clock: clock.clone(),
        paint: None,
        wait: None,
        idle: None,
    }));
    let paint = clock.connect_after_paint(glib::clone!(
        #[strong]
        state,
        move |_| wait_schedule(&state)
    ));
    let wait = glib::timeout_add_local(
        Duration::from_millis(max_wait_ms as u64),
        glib::clone!(
            #[strong]
            state,
            move || {
                state.borrow_mut().wait = None; // the source ends with this run
                wait_schedule(&state);
                ControlFlow::Break
            }
        ),
    );
    {
        let mut s = state.borrow_mut();
        s.paint = Some(paint);
        s.wait = Some(wait);
    }
    widget.queue_draw();
    Some(FrameWait(state))
}

impl FrameWait {
    /// Not run any more (func dropped)
    pub fn cancel(self) {
        let func = {
            let mut s = self.0.borrow_mut();
            s.stop();
            if let Some(id) = s.idle.take() {
                id.remove();
            }
            s.func.take()
        };
        drop(func);
    }
}
