//! Work in a worker thread, its result handed back on the thread that
//! asked for it: what `g_task_run_in_thread()` does for the C modules. The
//! result comes back through a source of the asker's thread-default main
//! context (the main loop for the UI), at the default priority as a GTask's.

use crate::glib::Gboolean;
use std::ffi::{c_int, c_uint, c_void};

#[allow(non_camel_case_types)]
type GSourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;

pub use gtk4::glib::ffi::G_PRIORITY_DEFAULT as PRIORITY_DEFAULT;
pub use gtk4::glib::ffi::G_PRIORITY_LOW as PRIORITY_LOW;

extern "C" {
    fn g_main_context_ref_thread_default() -> *mut c_void;
    fn g_main_context_unref(context: *mut c_void);
    fn g_idle_source_new() -> *mut c_void;
    fn g_source_set_priority(source: *mut c_void, priority: c_int);
    fn g_source_set_callback(source: *mut c_void, func: GSourceFunc, data: *mut c_void, notify: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_source_attach(source: *mut c_void, context: *mut c_void) -> c_uint;
    fn g_source_unref(source: *mut c_void);
    fn g_timeout_add_full(priority: c_int, interval: c_uint, func: GSourceFunc, data: *mut c_void, notify: Option<unsafe extern "C" fn(*mut c_void)>) -> c_uint;
    pub fn g_source_remove(id: c_uint) -> Gboolean;
}

/// A value that only the asking thread uses, carried by the worker
struct Carried<T>(T);
// SAFETY: the worker only moves it; it is used and dropped on the thread
// of the main context it goes back to
unsafe impl<T> Send for Carried<T> {}

type Callback = Box<dyn FnOnce()>;

unsafe extern "C" fn run_once(data: *mut c_void) -> Gboolean {
    let f = Box::from_raw(data as *mut Callback);
    f();
    0 // G_SOURCE_REMOVE
}

/// Run work in a new thread, then done with its result on this thread
/// (from its thread-default main context)
pub fn run_in_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    // SAFETY: GLib reference counting; the context is thread-safe
    let context = Carried(unsafe { g_main_context_ref_thread_default() });
    let done = Carried(done);
    std::thread::spawn(move || {
        let result = work();
        let (context, done) = (context, done);
        let callback: Callback = Box::new(move || (done.0)(result));
        // SAFETY: the source owns the callback until it runs once
        unsafe {
            let source = g_idle_source_new();
            g_source_set_priority(source, PRIORITY_DEFAULT);
            g_source_set_callback(source, run_once, Box::into_raw(Box::new(callback)).cast(), None);
            g_source_attach(source, context.0);
            g_source_unref(source);
            g_main_context_unref(context.0);
        }
    });
}

/// Call f once after ms milliseconds on the default main context; the
/// source id (to g_source_remove() it before)
pub fn timeout_once(priority: c_int, ms: c_uint, f: impl FnOnce() + 'static) -> c_uint {
    unsafe extern "C" fn drop_callback(data: *mut c_void) {
        drop(Box::from_raw(data as *mut Option<Callback>));
    }
    unsafe extern "C" fn fire(data: *mut c_void) -> Gboolean {
        if let Some(f) = (*(data as *mut Option<Callback>)).take() {
            f();
        }
        0 // G_SOURCE_REMOVE: drop_callback frees the box
    }
    let callback: Option<Callback> = Some(Box::new(f));
    // SAFETY: the source owns the box and frees it when removed
    unsafe { g_timeout_add_full(priority, ms, fire, Box::into_raw(Box::new(callback)).cast(), Some(drop_callback)) }
}
