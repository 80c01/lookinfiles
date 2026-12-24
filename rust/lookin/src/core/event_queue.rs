//! Events sent from any thread to the one thread that owns a state
//! (core/event_queue.rs): a list and the main context that thread waits in,
//! woken by every event. The thread's state needs no lock, and nothing but
//! events reaches it (ssh_link.rs, ssh_relay.rs).
#![forbid(unsafe_code)]

use gtk4::glib;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub struct EventQueue<T> {
    ctx: glib::MainContext,
    events: Mutex<Option<Vec<T>>>, // None: closed
}

impl<T> Default for EventQueue<T> {
    fn default() -> Self {
        EventQueue { ctx: glib::MainContext::new(), events: Mutex::new(Some(Vec::new())) }
    }
}

impl<T> EventQueue<T> {
    fn events(&self) -> MutexGuard<'_, Option<Vec<T>>> {
        self.events.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The main context of the thread that takes the events
    pub fn context(&self) -> &glib::MainContext {
        &self.ctx
    }

    /// Whether the calling thread is the one that takes the events
    pub fn is_owner(&self) -> bool {
        self.ctx.is_owner()
    }

    /// Send an event (any thread, never blocks); given back once the queue
    /// is closed
    pub fn push(&self, event: T) -> Result<(), T> {
        match self.events().as_mut() {
            Some(list) => list.push(event),
            None => return Err(event),
        }
        self.ctx.wakeup();
        Ok(())
    }

    /// Wait for a source of the context or an event: the events so far, in
    /// the order they were sent (none when a source woke it)
    pub fn wait(&self) -> Vec<T> {
        self.ctx.iteration(true);
        self.events().as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Take no event any more: those not handled yet
    pub fn close(&self) -> Vec<T> {
        self.events().take().unwrap_or_default()
    }
}

impl<T: Send + 'static> EventQueue<T> {
    /// Send the event `make` gives after a time, then again each time when
    /// `repeat`, until the timer is dropped
    pub fn timer(self: &Arc<Self>, after: Duration, repeat: bool, make: impl Fn() -> T + Send + 'static) -> Timer {
        let queue = Arc::clone(self);
        let source = glib::timeout_source_new(after, None, glib::Priority::DEFAULT, move || {
            if queue.push(make()).is_ok() && repeat {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        source.attach(Some(&self.ctx));
        Timer(source)
    }
}

/// A timer of an EventQueue, stopped when dropped (an event it sent already
/// still arrives)
pub struct Timer(glib::Source);

impl Drop for Timer {
    fn drop(&mut self) {
        self.0.destroy();
    }
}
