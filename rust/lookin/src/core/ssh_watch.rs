//! A level-triggered GSource on a socket read and written by someone else
//! (libssh), see ssh_watch.rs. Unix: a plain GPollFD. Windows: a thread waits
//! in WSAPoll() and wakes the source's context; prepare and check ask
//! WSAPoll() for the real state.

use ::glib::ffi::{gboolean, gpointer, GSource, GSourceFunc, GSourceFuncs};
use ::glib::translate::from_glib_full;
use std::ffi::{c_int, c_uint};
#[cfg(windows)]
use std::ptr::null_mut;

use gtk4::glib::ffi::G_IO_ERR;
use gtk4::glib::ffi::G_IO_HUP;
use gtk4::glib::ffi::G_IO_IN;
use gtk4::glib::ffi::G_IO_OUT;
const G_SOURCE_REMOVE: gboolean = 0;

#[repr(C)]
struct SshWatch {
    source: GSource,
    want: c_uint,
    state: c_uint, // last reported
    #[cfg(not(windows))]
    pfd: ::glib::ffi::GPollFD,
    #[cfg(windows)]
    waiter: *const win::Waiter, // Arc::into_raw
}

#[cfg(not(windows))]
mod host {
    use super::*;

    pub unsafe extern "C" fn prepare(_source: *mut GSource, timeout: *mut c_int) -> gboolean {
        *timeout = -1;
        0
    }

    pub unsafe extern "C" fn check(source: *mut GSource) -> gboolean {
        let w = &mut *source.cast::<SshWatch>();
        w.state = w.pfd.revents as c_uint;
        (w.state != 0) as gboolean
    }

    pub unsafe extern "C" fn finalize(_source: *mut GSource) {}

    pub unsafe fn start(source: *mut GSource, fd: i64) -> bool {
        let w = &mut *source.cast::<SshWatch>();
        w.pfd.fd = fd as c_int;
        w.pfd.events = (w.want | G_IO_HUP | G_IO_ERR) as u16;
        ::glib::ffi::g_source_add_poll(source, &mut w.pfd);
        true
    }

    pub unsafe fn set_condition(w: &mut SshWatch) {
        w.pfd.events = (w.want | G_IO_HUP | G_IO_ERR) as u16;
    }
}

#[cfg(windows)]
#[path = "ssh_watch_windows.rs"]
mod win;
#[cfg(windows)]
use win as host;

// Read only: GLib takes it as a mutable pointer but never writes it
static WATCH_FUNCS: GSourceFuncs = GSourceFuncs {
    prepare: Some(host::prepare),
    check: Some(host::check),
    dispatch: Some(dispatch),
    finalize: Some(host::finalize),
    closure_callback: None,
    closure_marshal: None,
};

unsafe extern "C" fn dispatch(_source: *mut GSource, callback: GSourceFunc, data: gpointer) -> gboolean {
    match callback {
        Some(f) => f(data),
        None => G_SOURCE_REMOVE,
    }
}

/// Calls a function while a socket is ready, until dropped
pub struct SocketWatch(::glib::Source);

impl SocketWatch {
    /// Watch the socket fd for cond (G_IO_IN and/or G_IO_OUT; hang-ups and
    /// errors always), `ready` called by ctx; None when it cannot. The
    /// socket is never closed: it must outlive the watch, else ctx polls
    /// another one.
    pub fn new(
        fd: i64,
        cond: c_uint,
        ctx: &::glib::MainContext,
        ready: impl Fn() + Send + 'static,
    ) -> Option<SocketWatch> {
        if fd < 0 {
            return None;
        }
        // SAFETY: the source of WATCH_FUNCS is an SshWatch, all zeros is a
        // valid one until start() fills it; the closure goes with the source
        unsafe {
            let source = ::glib::ffi::g_source_new(
                std::ptr::addr_of!(WATCH_FUNCS).cast_mut(),
                std::mem::size_of::<SshWatch>() as c_uint,
            );
            (*source.cast::<SshWatch>()).want = cond & (G_IO_IN | G_IO_OUT);
            if !host::start(source, fd) {
                return None; // start() freed it
            }
            ::glib::ffi::g_source_set_name(source, c"ssh_watch".as_ptr());
            let f: Box<Box<dyn Fn() + Send>> = Box::new(Box::new(ready));
            ::glib::ffi::g_source_set_callback(source, Some(call), Box::into_raw(f).cast(), Some(drop_call));
            let source: ::glib::Source = from_glib_full(source);
            source.attach(Some(ctx));
            Some(SocketWatch(source))
        }
    }

    fn raw(&self) -> *mut SshWatch {
        self.0.as_ptr().cast()
    }

    /// Watch for another condition from now on (the thread of the context)
    pub fn set_condition(&self, cond: c_uint) {
        // SAFETY: our source; its fields are only used by the thread that
        // runs the context, this one
        unsafe {
            (*self.raw()).want = cond & (G_IO_IN | G_IO_OUT);
            host::set_condition(&mut *self.raw());
        }
        if let Some(ctx) = self.0.context() {
            ctx.wakeup();
        }
    }

    /// What the socket reported when the source last woke
    pub fn state(&self) -> c_uint {
        // SAFETY: as set_condition()
        unsafe { (*self.raw()).state }
    }
}

impl Drop for SocketWatch {
    fn drop(&mut self) {
        self.0.destroy();
    }
}

unsafe extern "C" fn call(f: gpointer) -> gboolean {
    (*f.cast::<Box<dyn Fn() + Send>>())();
    ::glib::ffi::GTRUE
}

unsafe extern "C" fn drop_call(f: gpointer) {
    drop(Box::from_raw(f.cast::<Box<dyn Fn() + Send>>()));
}
