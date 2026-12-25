//! A level-triggered GSource on a socket read and written by someone else
//! (libssh), see ssh_watch.rs. Unix: a plain GPollFD. Windows: a thread waits
//! in WSAPoll() and wakes the source's context; prepare and check ask
//! WSAPoll() for the real state.

use ::glib::ffi::{gboolean, gpointer, GSource, GSourceFunc, GSourceFuncs};
use std::ffi::{c_int, c_uint};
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

/// A source watching fd for cond (G_IO_IN and/or G_IO_OUT; hang-ups and
/// errors always), NULL when it cannot
///
/// # Safety
/// `fd` is a socket that outlives the source
pub unsafe extern "C" fn ssh_watch_new(fd: i64, cond: c_uint) -> *mut GSource {
    if fd < 0 {
        return null_mut();
    }
    let source = ::glib::ffi::g_source_new(
        std::ptr::addr_of!(WATCH_FUNCS).cast_mut(),
        std::mem::size_of::<SshWatch>() as c_uint,
    );
    let w = &mut *source.cast::<SshWatch>();
    w.want = cond & (G_IO_IN | G_IO_OUT);
    if !host::start(source, fd) {
        return null_mut();
    }
    ::glib::ffi::g_source_set_name(source, c"ssh_watch".as_ptr());
    source
}

/// Watch for another condition from now on
///
/// # Safety
/// `source` is NULL or from ssh_watch_new()
pub unsafe extern "C" fn ssh_watch_set_condition(source: *mut GSource, cond: c_uint) {
    if source.is_null() {
        return;
    }
    let w = &mut *source.cast::<SshWatch>();
    w.want = cond & (G_IO_IN | G_IO_OUT);
    host::set_condition(w);
    let ctx = ::glib::ffi::g_source_get_context(source);
    if !ctx.is_null() {
        ::glib::ffi::g_main_context_wakeup(ctx); // NULL: not attached yet
    }
}

/// What the socket reported when the source last woke
///
/// # Safety
/// `source` is NULL or from ssh_watch_new()
pub unsafe extern "C" fn ssh_watch_state(source: *mut GSource) -> c_uint {
    if source.is_null() {
        0
    } else {
        (*source.cast::<SshWatch>()).state
    }
}
