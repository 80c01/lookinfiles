//! ssh_watch.rs on Windows: a thread waits for the socket in WSAPoll() and
//! wakes the source's context; prepare and check ask WSAPoll() for the real
//! state. Not WSAEventSelect(): it forces the socket non-blocking for as
//! long as it is registered, and libssh switches the socket back to blocking
//! once connected; that call then fails and the session never leaves the
//! "connecting" state. WSAPoll() leaves the socket's mode alone.

use super::*;
use ::glib::ffi::GMainContext;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};

const WAIT_SLICE_MS: c_int = 100; // how soon the thread sees a new condition or stop

const POLLRDNORM: i16 = 0x0100;
const POLLWRNORM: i16 = 0x0010;
const POLLERR: i16 = 0x0001;
const POLLHUP: i16 = 0x0002;
const POLLNVAL: i16 = 0x0004;
const SOCKET_ERROR: c_int = -1;

/// WSAPOLLFD
#[repr(C)]
struct WsaPollFd {
    fd: usize, // SOCKET
    events: i16,
    revents: i16,
}

extern "system" {
    fn WSAPoll(fds: *mut WsaPollFd, n: u32, timeout: c_int) -> c_int;
}

struct State {
    armed: bool,               // the thread may wait for the socket again
    fired: bool,               // it saw the socket ready since the last prepare
    ctx: *mut GMainContext,    // the source's, known from its first prepare
}

/// Shared by the source and the thread
pub struct Waiter {
    sock: usize,
    want: AtomicU32, // G_IO_IN / G_IO_OUT
    stop: AtomicBool,
    mu: Mutex<State>,
    cond: Condvar,
}

// SAFETY: ctx is a GMainContext reference, thread-safe in GLib, behind the mutex
unsafe impl Send for Waiter {}
unsafe impl Sync for Waiter {}

impl Drop for Waiter {
    fn drop(&mut self) {
        let ctx = self.mu.get_mut().unwrap_or_else(|e| e.into_inner()).ctx;
        if !ctx.is_null() {
            // SAFETY: the reference taken in prepare
            unsafe { ::glib::ffi::g_main_context_unref(ctx) };
        }
    }
}

impl Waiter {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.mu.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The socket's state (WSAPoll() does not wait with timeout 0)
fn poll_socket(sock: usize, want: c_uint, timeout_ms: c_int) -> c_uint {
    let mut p = WsaPollFd { fd: sock, events: 0, revents: 0 };
    if want & G_IO_IN != 0 {
        p.events |= POLLRDNORM;
    }
    if want & G_IO_OUT != 0 {
        p.events |= POLLWRNORM;
    }
    // SAFETY: one WSAPOLLFD
    let r = unsafe { WSAPoll(&mut p, 1, timeout_ms) };
    if r == SOCKET_ERROR {
        return G_IO_ERR;
    }
    if r == 0 {
        return 0;
    }
    let mut c = 0;
    if p.revents & POLLRDNORM != 0 {
        c |= G_IO_IN;
    }
    if p.revents & POLLWRNORM != 0 {
        c |= G_IO_OUT;
    }
    if p.revents & POLLHUP != 0 {
        c |= G_IO_HUP;
    }
    if p.revents & (POLLERR | POLLNVAL) != 0 {
        c |= G_IO_ERR;
    }
    c
}

fn waiter_main(w: Arc<Waiter>) {
    loop {
        {
            let mut s = w.lock();
            while !s.armed && !w.stop.load(Ordering::SeqCst) {
                s = w.cond.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        }
        if w.stop.load(Ordering::SeqCst) {
            break;
        }
        let ready = poll_socket(w.sock, w.want.load(Ordering::SeqCst), WAIT_SLICE_MS);
        if w.stop.load(Ordering::SeqCst) {
            break;
        }
        if ready == 0 {
            continue;
        }
        // Once, until the source has looked: a socket nobody reads must not spin
        let ctx = {
            let mut s = w.lock();
            s.armed = false;
            s.fired = true;
            if s.ctx.is_null() {
                null_mut()
            } else {
                // SAFETY: a live context, referenced by the waiter
                unsafe { ::glib::ffi::g_main_context_ref(s.ctx) }
            }
        };
        if !ctx.is_null() {
            // SAFETY: the reference just taken
            unsafe {
                ::glib::ffi::g_main_context_wakeup(ctx);
                ::glib::ffi::g_main_context_unref(ctx);
            }
        }
    }
}

unsafe fn waiter<'a>(source: *mut GSource) -> &'a Waiter {
    &*(*source.cast::<SshWatch>()).waiter
}

pub unsafe extern "C" fn prepare(source: *mut GSource, timeout: *mut c_int) -> gboolean {
    let t = waiter(source);
    {
        let mut s = t.lock();
        if s.ctx.is_null() {
            s.ctx = ::glib::ffi::g_main_context_ref(::glib::ffi::g_source_get_context(source));
        }
        if s.fired {
            // seen: the thread may wait again
            s.fired = false;
            s.armed = true;
            t.cond.notify_one();
        }
    }
    *timeout = -1;
    let w = &mut *source.cast::<SshWatch>();
    w.state = poll_socket(t.sock, w.want, 0);
    (w.state != 0) as gboolean
}

pub unsafe extern "C" fn check(source: *mut GSource) -> gboolean {
    let w = &mut *source.cast::<SshWatch>();
    w.state = poll_socket((*w.waiter).sock, w.want, 0);
    (w.state != 0) as gboolean
}

pub unsafe extern "C" fn finalize(source: *mut GSource) {
    let w = &mut *source.cast::<SshWatch>();
    let t = Arc::from_raw(w.waiter);
    w.waiter = std::ptr::null();
    t.stop.store(true, Ordering::SeqCst);
    {
        let _s = t.lock();
        t.cond.notify_one();
    }
    drop(t); // the thread drops its own reference within WAIT_SLICE_MS
}

pub unsafe fn start(source: *mut GSource, fd: i64) -> bool {
    let w = &mut *source.cast::<SshWatch>();
    let t = Arc::new(Waiter {
        sock: fd as usize,
        want: AtomicU32::new(w.want),
        stop: AtomicBool::new(false),
        mu: Mutex::new(State { armed: true, fired: false, ctx: null_mut() }),
        cond: Condvar::new(),
    });
    let theirs = Arc::clone(&t);
    w.waiter = Arc::into_raw(t);
    if std::thread::Builder::new().name("ssh-watch".into()).spawn(move || waiter_main(theirs)).is_err() {
        ::glib::ffi::g_source_unref(source); // finalize drops the last reference
        return false;
    }
    true
}

pub unsafe fn set_condition(w: &mut SshWatch) {
    (*w.waiter).want.store(w.want, Ordering::SeqCst); // prepare polls the new one at once
}
