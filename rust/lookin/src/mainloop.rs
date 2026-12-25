//! Work in a worker thread, its result handed back on the thread that
//! asked for it (what `g_task_run_in_thread()` did for the C modules). The
//! result comes back through a source of the asker's thread-default main
//! context (the main loop for the UI), at the default priority as a GTask's.

#![forbid(unsafe_code)]

use gtk4::glib::{self, thread_guard::ThreadGuard, ControlFlow, MainContext, Priority};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Run work in a new thread, then done with its result on this thread
/// (from its thread-default main context). When work panics, done is
/// dropped there too, without being called.
pub fn run_in_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    let context = MainContext::ref_thread_default();
    // The worker only carries it: used and dropped on this thread
    let done = ThreadGuard::new(done);
    std::thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(work)).ok();
        let mut back = Some((done, result));
        let source = glib::idle_source_new(None, Priority::DEFAULT, move || {
            if let Some((done, Some(result))) = back.take() {
                (done.into_inner())(result);
            }
            ControlFlow::Break
        });
        source.attach(Some(&context));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::thread::{self, ThreadId};

    /// Notes the thread that drops it
    struct Dropped(Rc<RefCell<Option<ThreadId>>>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.replace(Some(thread::current().id()));
        }
    }

    /// Run work with a context of its own until done is dropped: what done
    /// got (None: not called)
    fn run(work: impl FnOnce() -> i32 + Send + 'static) -> Option<i32> {
        let context = MainContext::new();
        context
            .with_thread_default(|| {
                let (got, dropped) = (Rc::new(RefCell::new(None)), Rc::new(RefCell::new(None)));
                let (g, d) = (got.clone(), Dropped(dropped.clone()));
                run_in_thread(work, move |v| {
                    let _d = &d;
                    g.replace(Some(v));
                });
                while dropped.borrow().is_none() {
                    context.iteration(true);
                }
                assert_eq!(*dropped.borrow(), Some(thread::current().id()));
                got.take()
            })
            .expect("a context of this thread")
    }

    #[test]
    fn the_result_comes_back_to_the_asking_thread() {
        assert_eq!(run(|| 42), Some(42));
    }

    #[test]
    fn a_panic_of_the_worker_drops_done_on_the_asking_thread() {
        assert_eq!(run(|| panic!("on purpose")), None);
    }
}
