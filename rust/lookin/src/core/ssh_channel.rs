//! A libssh channel as a GIOStream (src/core/ssh_channel.h): the channel
//! state machine of the link thread, the requests posted to it, and the
//! three GObject types (SshChannel, its input and output streams).

use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Condvar, Mutex};

const WRITE_CHUNK_MAX: u32 = 32768; // max bytes per ssh_channel_write() call

// SshChannelKind
const KIND_EXEC: c_int = 0;
const KIND_SUBSYSTEM: c_int = 1;
const KIND_SHELL: c_int = 2;

// libssh
const SSH_OK: c_int = 0;
const SSH_ERROR: c_int = -1;
const SSH_AGAIN: c_int = -2;
const SSH_EOF: c_int = -127;
const SSH_CLOSED: c_int = 0x01;
const SSH_CLOSED_ERROR: c_int = 0x04;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_BROKEN_PIPE as IO_ERROR_BROKEN_PIPE; // and CONNECTION_CLOSED
use gtk4::gio::ffi::G_IO_ERROR_CLOSED as IO_ERROR_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED as IO_ERROR_CONNECTION_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_PENDING as IO_ERROR_PENDING;

use gtk4::glib::ffi::G_PRIORITY_DEFAULT as PRIORITY_DEFAULT;

type GError = c_void;
type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;
type Notify = Option<unsafe extern "C" fn(*mut c_void)>;

#[derive(Clone, Copy, PartialEq)]
enum State {
    WaitAttach,
    Opening,
    PtyReq,
    Requesting,
    Open,
    Closed,
}

/// SshChannelDriver
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Driver {
    pub(crate) link: *mut c_void,
    pub(crate) context: *mut c_void, // link thread's GMainContext
    pub(crate) link_ref: Option<unsafe extern "C" fn(*mut c_void)>,
    pub(crate) link_unref: Option<unsafe extern "C" fn(*mut c_void)>,
    pub(crate) poke: Option<unsafe extern "C" fn(*mut c_void)>, // called on the link thread to pump/re-poll
}

/// struct ssh_channel_callbacks_struct (libssh/callbacks.h): its size says
/// which members there are, so a newer libssh reads this one too
#[repr(C)]
struct ChannelCallbacks {
    size: usize,
    userdata: *mut c_void,
    data: *const c_void,
    eof: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>,
    close: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>,
    signal: *const c_void,
    exit_status: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, *mut c_void)>,
    exit_signal: Option<
        unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_char, c_int, *const c_char, *const c_char, *mut c_void),
    >,
    pty_request: *const c_void,
    shell_request: *const c_void,
    auth_agent_req: *const c_void,
    x11_req: *const c_void,
    pty_window_change: *const c_void,
    exec_request: *const c_void,
    env_request: *const c_void,
    subsystem_request: *const c_void,
    write_wontblock: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void) -> c_int>,
    open_response: *const c_void,
    request_response: *const c_void,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut GError;
    fn g_error_copy(error: *const GError) -> *mut GError;
    fn g_propagate_error(dest: *mut *mut GError, src: *mut GError);
    fn g_clear_error(error: *mut *mut GError);
    fn g_cancellable_set_error_if_cancelled(cancellable: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_cancellable_connect(
        cancellable: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void, *mut c_void),
        data: *mut c_void,
        destroy: Notify,
    ) -> c_ulong;
    fn g_cancellable_disconnect(cancellable: *mut c_void, handler_id: c_ulong);
    fn g_main_context_default() -> *mut c_void;
    fn g_main_context_is_owner(context: *mut c_void) -> Gboolean;
    fn g_main_context_ref(context: *mut c_void) -> *mut c_void;
    fn g_main_context_unref(context: *mut c_void);
    fn g_main_context_invoke(context: *mut c_void, function: SourceFunc, data: *mut c_void);
    fn g_main_context_invoke_full(
        context: *mut c_void,
        priority: c_int,
        function: SourceFunc,
        data: *mut c_void,
        notify: Notify,
    );
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_new_with_properties(
        object_type: usize,
        n_properties: c_uint,
        names: *const *const c_char,
        values: *const c_void,
    ) -> *mut c_void;
    fn g_task_new(
        source: *mut c_void,
        cancellable: *mut c_void,
        callback: AsyncReady,
        data: *mut c_void,
    ) -> *mut c_void;
    fn g_task_set_source_tag(task: *mut c_void, tag: *const c_void);
    fn g_task_set_check_cancellable(task: *mut c_void, check: Gboolean);
    fn g_task_get_cancellable(task: *mut c_void) -> *mut c_void;
    fn g_task_return_error(task: *mut c_void, error: *mut GError);
    fn g_task_return_int(task: *mut c_void, result: isize);
    fn g_task_return_boolean(task: *mut c_void, result: Gboolean);
    fn g_task_return_pointer(task: *mut c_void, result: *mut c_void, destroy: Notify);
    fn g_task_propagate_int(task: *mut c_void, error: *mut *mut GError) -> isize;
    fn g_task_propagate_boolean(task: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_type_check_instance_is_a(instance: *mut c_void, iface_type: usize) -> Gboolean;
    // libssh
    fn ssh_channel_get_session(channel: *mut c_void) -> *mut c_void;
    fn ssh_get_error(error: *mut c_void) -> *const c_char;
    fn ssh_is_connected(session: *mut c_void) -> c_int;
    fn ssh_get_status(session: *mut c_void) -> c_int;
    fn ssh_channel_get_exit_state(
        channel: *mut c_void,
        code: *mut u32,
        signal: *mut *mut c_char,
        core_dumped: *mut c_int,
    ) -> c_int;
    fn ssh_string_free_char(s: *mut c_char);
    fn ssh_set_channel_callbacks(channel: *mut c_void, cb: *mut ChannelCallbacks) -> c_int;
    fn ssh_remove_channel_callbacks(channel: *mut c_void, cb: *mut ChannelCallbacks) -> c_int;
    fn ssh_channel_is_open(channel: *mut c_void) -> c_int;
    fn ssh_channel_is_closed(channel: *mut c_void) -> c_int;
    fn ssh_channel_is_eof(channel: *mut c_void) -> c_int;
    fn ssh_channel_close(channel: *mut c_void) -> c_int;
    fn ssh_channel_free(channel: *mut c_void);
    fn ssh_channel_read_nonblocking(channel: *mut c_void, dest: *mut c_void, count: u32, is_stderr: c_int) -> c_int;
    fn ssh_channel_window_size(channel: *mut c_void) -> u32;
    fn ssh_channel_write(channel: *mut c_void, data: *const c_void, len: u32) -> c_int;
    fn ssh_channel_change_pty_size(channel: *mut c_void, cols: c_int, rows: c_int) -> c_int;
    fn ssh_channel_send_eof(channel: *mut c_void) -> c_int;
    fn ssh_channel_open_session(channel: *mut c_void) -> c_int;
    fn ssh_channel_request_pty_size(channel: *mut c_void, term: *const c_char, cols: c_int, rows: c_int) -> c_int;
    fn ssh_channel_request_exec(channel: *mut c_void, cmd: *const c_char) -> c_int;
    fn ssh_channel_request_subsystem(channel: *mut c_void, subsystem: *const c_char) -> c_int;
    fn ssh_channel_request_shell(channel: *mut c_void) -> c_int;
}

/// An owned handle: `$free` runs on it once, when the value is dropped
macro_rules! owned_handle {
    ($(#[$m:meta])* $vis:vis struct $name:ident, |$p:ident| $free:expr) => {
        $(#[$m])*
        $vis struct $name(std::ptr::NonNull<std::ffi::c_void>);

        impl $name {
            /// Own `raw` (NULL: None)
            ///
            /// # Safety
            /// `raw` NULL or a handle of this kind that nothing else frees.
            $vis unsafe fn from_raw(raw: *mut std::ffi::c_void) -> Option<$name> {
                std::ptr::NonNull::new(raw).map($name)
            }

            $vis fn as_ptr(&self) -> *mut std::ffi::c_void {
                self.0.as_ptr()
            }
        }

        impl Drop for $name {
            fn drop(&mut self) {
                let $p = self.0.as_ptr();
                // SAFETY: the handle this value owns, freed once
                unsafe { $free }
            }
        }
    };
}
pub(crate) use owned_handle;

owned_handle!(
    /// A libssh channel: ssh_channel_free() when dropped, on the link thread
    /// (free_raw_channel(), ssh_channel_attach())
    pub(crate) struct Channel, |c| ssh_channel_free(c)
);

// ---------------------------------------------------------------------------
// The core: shared by the GObjects and the link
// ---------------------------------------------------------------------------

/// What the GObjects' threads read too (core->mu)
struct Shared {
    stopped: bool,
    has_exit: bool,
    exit_status: c_int,
    final_error: *mut GError,
}

/// Worker-thread synchronous waiter
struct SyncWaiter {
    mu: Mutex<(bool, isize, *mut GError)>,
    cond: Condvar,
}

/// Pending async (GTask) or sync (SyncWaiter) operation on the link thread
struct IoReq {
    core: *mut Core,
    task: *mut c_void,
    waiter: *const SyncWaiter,
    cancel: *mut c_void,
    cancel_id: c_ulong,
    rbuf: *mut u8,
    wbuf: *const u8,
    count: usize,
    is_stderr: bool,
    handled: bool,
}

pub struct Core {
    refs: AtomicI32,       // memory lifetime
    owner_refs: AtomicI32, // live GIO wrappers: SshChannel + in + out + err
    driver: Driver,
    kind: c_int,
    arg: Option<std::ffi::CString>,
    cols: c_int,
    rows: c_int,
    mu: Mutex<Shared>,
    // Link-thread-only state
    state: State,
    raw: Option<Channel>,
    cb: ChannelCallbacks,
    cb_installed: bool,
    open_channel: *mut c_void,
    open_task: *mut c_void,
    open_cancel_id: c_ulong,
    remote_eof: bool,
    remote_closed: bool,
    stdin_closed: bool,
    want_send_eof: bool,
    eof_sent: bool,
    local_closed: bool,
    dead: bool,
    resize_pending: bool,
    resize_cols: c_int,
    resize_rows: c_int,
    pending_read: [*mut IoReq; 2], // 0 = stdout, 1 = stderr
    pending_write: *mut IoReq,
    pending_close_out: *mut IoReq,
    exit_waiters: Option<Vec<*mut IoReq>>,
}

impl Core {
    /// The libssh channel, NULL before it is attached and once freed
    fn raw_ptr(&self) -> *mut c_void {
        self.raw.as_ref().map_or(null_mut(), Channel::as_ptr)
    }
}

unsafe fn shared<'a>(core: *const Core) -> std::sync::MutexGuard<'a, Shared> {
    (*core).mu.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn is_main_thread() -> bool {
    g_main_context_is_owner(g_main_context_default()) != 0
}

unsafe fn io_error(code: c_int, message: &CStr) -> *mut GError {
    g_error_new_literal(g_io_error_quark(), code, message.as_ptr())
}

unsafe fn make_closed_error(core: *const Core) -> *mut GError {
    let fe = shared(core).final_error;
    if !fe.is_null() {
        return g_error_copy(fe);
    }
    io_error(IO_ERROR_CLOSED, &tr("the SSH channel is closed"))
}

unsafe fn make_ssh_error(raw: *mut c_void, fallback: &CStr) -> *mut GError {
    let mut msg: *const c_char = std::ptr::null();
    let mut code = IO_ERROR_FAILED;
    if !raw.is_null() {
        let s = ssh_channel_get_session(raw);
        if !s.is_null() {
            msg = ssh_get_error(s);
            if ssh_is_connected(s) == 0 || ssh_get_status(s) & (SSH_CLOSED | SSH_CLOSED_ERROR) != 0 {
                code = IO_ERROR_CONNECTION_CLOSED;
            }
        }
    }
    if !msg.is_null() && *msg != 0 {
        let valid = glib::g_utf8_make_valid(msg, -1);
        let err = g_error_new_literal(g_io_error_quark(), code, valid);
        glib::g_free(valid.cast());
        return err;
    }
    g_error_new_literal(g_io_error_quark(), code, fallback.as_ptr())
}

fn sync_waiter() -> SyncWaiter {
    SyncWaiter { mu: Mutex::new((false, 0, null_mut())), cond: Condvar::new() }
}

unsafe fn sync_wait(w: &SyncWaiter, error: *mut *mut GError) -> isize {
    let mut g = w.mu.lock().unwrap_or_else(|e| e.into_inner());
    while !g.0 {
        g = w.cond.wait(g).unwrap_or_else(|e| e.into_inner());
    }
    let (res, err) = (g.1, g.2);
    drop(g);
    if !err.is_null() {
        g_propagate_error(error, err);
    }
    res
}

unsafe fn req_disconnect_cancel(r: *mut IoReq) {
    if !(*r).cancel.is_null() && (*r).cancel_id != 0 {
        g_cancellable_disconnect((*r).cancel, (*r).cancel_id);
        (*r).cancel_id = 0;
    }
}

unsafe fn req_finish(r: *mut IoReq, res: isize, err: *mut GError) {
    (*r).handled = true;
    req_disconnect_cancel(r);
    if !(*r).task.is_null() {
        if err.is_null() {
            g_task_return_int((*r).task, res);
        } else {
            g_task_return_error((*r).task, err);
        }
        glib::g_object_unref(std::mem::replace(&mut (*r).task, null_mut()));
    } else if !(*r).waiter.is_null() {
        let w = &*std::mem::replace(&mut (*r).waiter, std::ptr::null());
        let mut g = w.mu.lock().unwrap_or_else(|e| e.into_inner());
        *g = (true, res, err);
        w.cond.notify_one();
    } else if !err.is_null() {
        glib::g_error_free(err);
    }
}

unsafe extern "C" fn req_free(data: *mut c_void) {
    let r = data.cast::<IoReq>();
    if r.is_null() {
        return;
    }
    if !(*r).handled {
        req_finish(r, -1, io_error(IO_ERROR_CONNECTION_CLOSED, &tr("the SSH connection was closed")));
    }
    req_disconnect_cancel(r);
    let r = Box::from_raw(r);
    if !r.cancel.is_null() {
        glib::g_object_unref(r.cancel);
    }
    if !r.task.is_null() {
        glib::g_object_unref(r.task);
    }
    if !r.core.is_null() {
        ssh_channel_core_unref(r.core);
    }
}

unsafe extern "C" fn core_unref_notify(data: *mut c_void) {
    ssh_channel_core_unref(data.cast());
}

/// Move an IoReq out of the invoke's destroy-notify into channel ownership
unsafe fn req_take(r: *mut IoReq, watch_cancel: bool) -> *mut IoReq {
    let owned = Box::into_raw(Box::new(IoReq { ..std::ptr::read(r) }));
    (*r).handled = true;
    (*r).task = null_mut();
    (*r).waiter = std::ptr::null();
    (*r).cancel = null_mut();
    (*r).core = null_mut();
    if watch_cancel && !(*owned).cancel.is_null() {
        (*owned).cancel_id = g_cancellable_connect(
            (*owned).cancel,
            on_cancellable_fired,
            ssh_channel_core_ref((*owned).core).cast(),
            Some(core_unref_notify),
        );
    }
    owned
}

/// # Safety
/// `core` is a live core.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_core_ref(core: *mut Core) -> *mut Core {
    (*core).refs.fetch_add(1, Ordering::SeqCst);
    core
}

unsafe fn detach_open_cancel(core: *mut Core) {
    if !(*core).open_task.is_null() && (*core).open_cancel_id != 0 {
        let c = g_task_get_cancellable((*core).open_task);
        if !c.is_null() {
            g_cancellable_disconnect(c, (*core).open_cancel_id);
        }
        (*core).open_cancel_id = 0;
    }
}

unsafe fn clear_object(p: &mut *mut c_void) {
    let o = std::mem::replace(p, null_mut());
    if !o.is_null() {
        glib::g_object_unref(o);
    }
}

/// # Safety
/// `core` is NULL or a core whose ref the caller gives up.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_core_unref(core: *mut Core) {
    if core.is_null() || (*core).refs.fetch_sub(1, Ordering::SeqCst) != 1 {
        return;
    }
    detach_open_cancel(core);
    clear_object(&mut (*core).open_channel);
    clear_object(&mut (*core).open_task);
    let mut c = Box::from_raw(core);
    // The link thread freed the libssh channel (terminate_channel()); were
    // it left, it stays unfreed as in the C: libssh is not called off the
    // link thread
    std::mem::forget(c.raw.take());
    for r in c.exit_waiters.take().unwrap_or_default() {
        req_free(r.cast());
    }
    let sh = c.mu.get_mut().unwrap_or_else(|e| e.into_inner());
    g_clear_error(&mut sh.final_error);
    if !c.driver.context.is_null() {
        g_main_context_unref(c.driver.context);
    }
    if let (Some(unref), false) = (c.driver.link_unref, c.driver.link.is_null()) {
        unref(c.driver.link);
    }
}

unsafe fn core_poke(core: *mut Core) {
    if let (Some(poke), false) = ((*core).driver.poke, (*core).driver.link.is_null()) {
        poke((*core).driver.link);
    }
}

// ---------------------------------------------------------------------------
// Link-thread channel state machine
// ---------------------------------------------------------------------------

unsafe fn record_exit_status(core: *const Core, status: c_int) {
    let mut sh = shared(core);
    if !sh.has_exit {
        sh.has_exit = true;
        sh.exit_status = status;
    }
}

unsafe fn flush_exit_waiters(core: *mut Core, err: *const GError) {
    if (*core).exit_waiters.as_ref().is_none_or(Vec::is_empty) {
        return;
    }
    let (has, status) = {
        let sh = shared(core);
        (sh.has_exit, sh.exit_status)
    };
    if !has && err.is_null() && !(*core).remote_closed && !(*core).dead {
        return;
    }
    let list = (*core).exit_waiters.replace(Vec::new()).unwrap_or_default();
    for ew in list {
        if has {
            req_finish(ew, status as isize, null_mut());
        } else if !err.is_null() {
            req_finish(ew, -1, g_error_copy(err));
        } else {
            req_finish(ew, -1, null_mut());
        }
        req_free(ew.cast());
    }
}

unsafe fn poll_exit_state(core: *mut Core) {
    if (*core).raw.is_none() || shared(core).has_exit {
        return;
    }
    let mut code: u32 = 0;
    let mut sig: *mut c_char = null_mut();
    let mut core_dumped: c_int = 0;
    if ssh_channel_get_exit_state((*core).raw_ptr(), &mut code, &mut sig, &mut core_dumped) == SSH_OK {
        if !sig.is_null() {
            ssh_string_free_char(sig);
            record_exit_status(core, 128);
        } else if code != u32::MAX {
            record_exit_status(core, code as c_int);
        }
    }
}

unsafe fn free_raw_channel(core: *mut Core, send_close: bool) {
    let raw = (*core).raw_ptr();
    if raw.is_null() {
        return;
    }
    poll_exit_state(core);
    if (*core).cb_installed {
        ssh_remove_channel_callbacks(raw, &mut (*core).cb);
        (*core).cb_installed = false;
    }
    if send_close && ssh_channel_is_open(raw) != 0 && ssh_channel_is_closed(raw) == 0 {
        ssh_channel_close(raw);
    }
    (*core).raw = None; // ssh_channel_free()
}

unsafe fn fail_open_task(core: *mut Core, err: *const GError) {
    if (*core).open_task.is_null() {
        return;
    }
    detach_open_cancel(core);
    let t = std::mem::replace(&mut (*core).open_task, null_mut());
    clear_object(&mut (*core).open_channel);
    g_task_return_error(t, g_error_copy(err));
    glib::g_object_unref(t);
}

unsafe extern "C" fn object_unref_notify(o: *mut c_void) {
    glib::g_object_unref(o);
}

unsafe fn succeed_open_task(core: *mut Core) {
    if (*core).open_task.is_null() {
        return;
    }
    detach_open_cancel(core);
    let t = std::mem::replace(&mut (*core).open_task, null_mut());
    let ch = std::mem::replace(&mut (*core).open_channel, null_mut());
    g_task_return_pointer(t, ch, Some(object_unref_notify));
    glib::g_object_unref(t);
}

/// Finish and free the request of a slot
unsafe fn finish_slot(slot: *mut *mut IoReq, res: isize, err: *mut GError) {
    let r = std::mem::replace(&mut *slot, null_mut());
    req_finish(r, res, err);
    req_free(r.cast());
}

unsafe fn terminate_channel(core: *mut Core, err: *const GError, send_close: bool) {
    {
        let mut sh = shared(core);
        sh.stopped = true;
        if sh.final_error.is_null() && !err.is_null() {
            sh.final_error = g_error_copy(err);
        }
    }
    (*core).state = State::Closed;
    (*core).dead = true;
    free_raw_channel(core, send_close);
    for i in 0..2 {
        if !(*core).pending_read[i].is_null() {
            let e = if err.is_null() { null_mut() } else { g_error_copy(err) };
            finish_slot(&mut (*core).pending_read[i], if err.is_null() { 0 } else { -1 }, e);
        }
    }
    if !(*core).pending_write.is_null() {
        let e = if err.is_null() { make_closed_error(core) } else { g_error_copy(err) };
        finish_slot(&mut (*core).pending_write, -1, e);
    }
    if !(*core).pending_close_out.is_null() {
        finish_slot(&mut (*core).pending_close_out, 1, null_mut());
    }
    if !err.is_null() {
        fail_open_task(core, err);
    }
    flush_exit_waiters(core, err);
}

unsafe extern "C" fn on_ch_eof(_s: *mut c_void, _ch: *mut c_void, ud: *mut c_void) {
    (*ud.cast::<Core>()).remote_eof = true;
}

unsafe extern "C" fn on_ch_close(_s: *mut c_void, _ch: *mut c_void, ud: *mut c_void) {
    let core = ud.cast::<Core>();
    (*core).remote_closed = true;
    (*core).remote_eof = true;
}

unsafe extern "C" fn on_ch_exit_status(_s: *mut c_void, _ch: *mut c_void, st: c_int, ud: *mut c_void) {
    record_exit_status(ud.cast(), st);
}

unsafe extern "C" fn on_ch_exit_signal(
    _s: *mut c_void,
    _ch: *mut c_void,
    _sig: *const c_char,
    _cd: c_int,
    _msg: *const c_char,
    _lang: *const c_char,
    ud: *mut c_void,
) {
    record_exit_status(ud.cast(), 128);
}

unsafe extern "C" fn on_ch_write_wontblock(_s: *mut c_void, _ch: *mut c_void, _b: u32, _ud: *mut c_void) -> c_int {
    0
}

/// # Safety
/// Link thread; `core` a live core, `raw` NULL or a libssh channel.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_attach(core: *mut Core, raw: *mut c_void) {
    let channel = Channel::from_raw(raw);
    if (*core).dead || (*core).local_closed {
        drop(channel); // ssh_channel_free()
        return;
    }
    // The open task's cancellable may be cancelled already: its callback then
    // runs in g_cancellable_connect() below, ends the channel, and the other
    // refs may go (the link prunes it, the SshChannel is finalized); this one
    // keeps the core alive until the end (the C wrote to it once freed)
    ssh_channel_core_ref(core);
    (*core).raw = channel;
    let cb = &mut (*core).cb;
    *cb = std::mem::zeroed();
    cb.userdata = core.cast();
    // Keep the data callback NULL so libssh buffers per channel and
    // withholds WINDOW_ADJUST when no reader is draining that channel
    cb.eof = Some(on_ch_eof);
    cb.close = Some(on_ch_close);
    cb.exit_status = Some(on_ch_exit_status);
    cb.exit_signal = Some(on_ch_exit_signal);
    cb.write_wontblock = Some(on_ch_write_wontblock);
    cb.size = std::mem::size_of::<ChannelCallbacks>(); // ssh_callbacks_init()
    if ssh_set_channel_callbacks(raw, cb) == SSH_OK {
        (*core).cb_installed = true;
    }
    if !(*core).open_task.is_null() {
        let c = g_task_get_cancellable((*core).open_task);
        if !c.is_null() {
            (*core).open_cancel_id = g_cancellable_connect(
                c,
                on_cancellable_fired,
                ssh_channel_core_ref(core).cast(),
                Some(core_unref_notify),
            );
        }
    }
    (*core).state = State::Opening;
    ssh_channel_pump(core);
    ssh_channel_core_unref(core);
}

unsafe fn pump_read(core: *mut Core, idx: usize) {
    let r = (*core).pending_read[idx];
    if r.is_null() {
        return;
    }
    let mut cerr = null_mut();
    if g_cancellable_set_error_if_cancelled((*r).cancel, &mut cerr) != 0 {
        finish_slot(&mut (*core).pending_read[idx], -1, cerr);
        return;
    }
    if (*r).count == 0 || (*core).raw.is_none() {
        let fe = shared(core).final_error;
        let err = if (*r).count > 0 && !fe.is_null() { g_error_copy(fe) } else { null_mut() };
        finish_slot(&mut (*core).pending_read[idx], if err.is_null() { 0 } else { -1 }, err);
        return;
    }
    let raw = (*core).raw_ptr();
    let n = ssh_channel_read_nonblocking(raw, (*r).rbuf.cast(), (*r).count.min(i32::MAX as usize) as u32, idx as c_int);
    if n > 0 {
        finish_slot(&mut (*core).pending_read[idx], n as isize, null_mut());
    } else if n == SSH_EOF
        || (n == 0
            && ((*core).remote_eof
                || (*core).remote_closed
                || ssh_channel_is_eof(raw) != 0
                || ssh_channel_is_closed(raw) != 0))
    {
        (*core).remote_eof = true;
        finish_slot(&mut (*core).pending_read[idx], 0, null_mut());
    } else if n == SSH_ERROR {
        let err = make_ssh_error(raw, &tr("failed to read from the SSH channel"));
        terminate_channel(core, err, false);
        glib::g_error_free(err);
    }
}

unsafe fn pump_write(core: *mut Core) {
    let r = (*core).pending_write;
    if r.is_null() {
        return;
    }
    let mut cerr = null_mut();
    if g_cancellable_set_error_if_cancelled((*r).cancel, &mut cerr) != 0 {
        finish_slot(&mut (*core).pending_write, -1, cerr);
        return;
    }
    if (*r).count == 0 {
        finish_slot(&mut (*core).pending_write, 0, null_mut());
        return;
    }
    let raw = (*core).raw_ptr();
    if raw.is_null() || (*core).remote_closed || ssh_channel_is_closed(raw) != 0 {
        let e = io_error(IO_ERROR_BROKEN_PIPE, &tr("the SSH channel was closed by the remote machine"));
        finish_slot(&mut (*core).pending_write, -1, e);
        return;
    }
    let win = ssh_channel_window_size(raw);
    if win == 0 {
        return; // wait for WINDOW_ADJUST, never block
    }
    let n = (*r).count.min(win.min(WRITE_CHUNK_MAX) as usize) as u32;
    let wr = ssh_channel_write(raw, (*r).wbuf.cast(), n);
    if wr > 0 {
        finish_slot(&mut (*core).pending_write, wr as isize, null_mut());
    } else if wr == SSH_ERROR {
        let err = make_ssh_error(raw, &tr("failed to write to the SSH channel"));
        terminate_channel(core, err, false);
        glib::g_error_free(err);
    }
}

unsafe fn pump_control(core: *mut Core) {
    let raw = (*core).raw_ptr();
    if raw.is_null() {
        return;
    }
    if (*core).resize_pending
        && (*core).cols > 0
        && (*core).rows > 0
        && ssh_channel_change_pty_size(raw, (*core).resize_cols, (*core).resize_rows) != SSH_AGAIN
    {
        (*core).resize_pending = false;
    }
    if (*core).want_send_eof
        && !(*core).eof_sent
        && (*core).pending_write.is_null()
        && ((*core).remote_closed || ssh_channel_is_closed(raw) != 0 || ssh_channel_send_eof(raw) != SSH_AGAIN)
    {
        (*core).eof_sent = true;
        (*core).want_send_eof = false;
    }
    if !(*core).pending_close_out.is_null() && (!(*core).want_send_eof || (*core).eof_sent) {
        finish_slot(&mut (*core).pending_close_out, 1, null_mut());
    }
}

/// # Safety
/// Link thread; `core` a live core.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_pump(core: *mut Core) {
    if (*core).dead {
        return;
    }
    if (*core).local_closed {
        terminate_channel(core, std::ptr::null(), true);
        return;
    }
    if (*core).state == State::WaitAttach || (*core).raw.is_none() {
        return;
    }
    let raw = (*core).raw_ptr();
    if (*core).state == State::Opening {
        let rc = ssh_channel_open_session(raw);
        if rc == SSH_AGAIN {
            return;
        }
        if rc != SSH_OK {
            let err = make_ssh_error(raw, &tr("could not open an SSH channel"));
            terminate_channel(core, err, false);
            glib::g_error_free(err);
            return;
        }
        (*core).state = if (*core).cols > 0 && (*core).rows > 0 { State::PtyReq } else { State::Requesting };
    }
    if (*core).state == State::PtyReq {
        let term = match &(*core).arg {
            Some(a) if (*core).kind == KIND_SHELL && !a.as_bytes().is_empty() => a.as_ptr(),
            _ => c"xterm-256color".as_ptr(),
        };
        let rc = ssh_channel_request_pty_size(raw, term, (*core).cols, (*core).rows);
        if rc == SSH_AGAIN {
            return;
        }
        if rc != SSH_OK {
            let err = make_ssh_error(raw, &tr("could not request a remote terminal"));
            terminate_channel(core, err, true);
            glib::g_error_free(err);
            return;
        }
        (*core).state = State::Requesting;
    }
    if (*core).state == State::Requesting {
        let arg = |default: &'static CStr| (*core).arg.as_ref().map_or(default.as_ptr(), |a| a.as_ptr());
        let rc = match (*core).kind {
            KIND_EXEC => ssh_channel_request_exec(raw, arg(c"true")),
            KIND_SUBSYSTEM => ssh_channel_request_subsystem(raw, arg(c"sftp")),
            _ => ssh_channel_request_shell(raw),
        };
        if rc == SSH_AGAIN {
            return;
        }
        if rc != SSH_OK {
            let err = make_ssh_error(raw, &tr("the remote machine refused the channel request"));
            terminate_channel(core, err, true);
            glib::g_error_free(err);
            return;
        }
        (*core).state = State::Open;
        succeed_open_task(core);
    }
    if (*core).state == State::Open {
        if ssh_channel_is_eof(raw) != 0 {
            (*core).remote_eof = true;
        }
        if ssh_channel_is_closed(raw) != 0 {
            (*core).remote_eof = true;
            (*core).remote_closed = true;
        }
        if (*core).remote_eof || (*core).remote_closed {
            poll_exit_state(core);
        }
        pump_read(core, 0);
        if !(*core).dead {
            pump_read(core, 1);
        }
        if !(*core).dead {
            pump_write(core);
        }
        if !(*core).dead {
            pump_control(core);
        }
        if !(*core).dead {
            flush_exit_waiters(core, std::ptr::null());
        }
    }
}

/// # Safety
/// Link thread; `core` a live core.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_wants_write(core: *const Core) -> Gboolean {
    let c = &*core;
    if c.dead || c.raw.is_none() {
        return 0;
    }
    if matches!(c.state, State::Opening | State::PtyReq | State::Requesting) {
        return 1;
    }
    if c.state != State::Open {
        return 0;
    }
    ((!c.pending_write.is_null() && ssh_channel_window_size(c.raw_ptr()) > 0)
        || c.resize_pending
        || (c.want_send_eof && !c.eof_sent && c.pending_write.is_null())) as Gboolean
}

/// # Safety
/// Link thread; `core` a live core; `error` NULL or a GError.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_fail(core: *mut Core, error: *const GError) {
    if (*core).dead {
        return;
    }
    let err = if error.is_null() {
        io_error(IO_ERROR_CONNECTION_CLOSED, &tr("the SSH connection was closed"))
    } else {
        g_error_copy(error)
    };
    terminate_channel(core, err, false);
    glib::g_error_free(err);
}

/// # Safety
/// `core` a live core.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_is_dead(core: *const Core) -> Gboolean {
    (*core).dead as Gboolean
}

// ---------------------------------------------------------------------------
// Posting requests from caller threads to the link thread
// ---------------------------------------------------------------------------

unsafe fn cancel_slot(slot: *mut *mut IoReq) {
    let r = *slot;
    let mut err = null_mut();
    if !r.is_null() && g_cancellable_set_error_if_cancelled((*r).cancel, &mut err) != 0 {
        finish_slot(slot, -1, err);
    }
}

unsafe extern "C" fn on_cancel_on_link(data: *mut c_void) -> Gboolean {
    let core = data.cast::<Core>();
    if !(*core).dead {
        if !(*core).open_task.is_null() {
            let mut err = null_mut();
            if g_cancellable_set_error_if_cancelled(g_task_get_cancellable((*core).open_task), &mut err) != 0 {
                terminate_channel(core, err, true);
                glib::g_error_free(err);
                core_poke(core);
                ssh_channel_core_unref(core);
                return 0;
            }
        }
        cancel_slot(&mut (*core).pending_read[0]);
        cancel_slot(&mut (*core).pending_read[1]);
        cancel_slot(&mut (*core).pending_write);
        if let Some(list) = (*core).exit_waiters.as_mut() {
            for i in (0..list.len()).rev() {
                let ew = list[i];
                let mut err = null_mut();
                if g_cancellable_set_error_if_cancelled((*ew).cancel, &mut err) != 0 {
                    req_finish(ew, -1, err);
                    list.remove(i);
                    req_free(ew.cast());
                }
            }
        }
    }
    ssh_channel_core_unref(core);
    0
}

unsafe extern "C" fn on_cancellable_fired(_cancel: *mut c_void, data: *mut c_void) {
    let core = data.cast::<Core>();
    g_main_context_invoke((*core).driver.context, on_cancel_on_link, ssh_channel_core_ref(core).cast());
}

unsafe extern "C" fn invoke_read(data: *mut c_void) -> Gboolean {
    let r = data.cast::<IoReq>();
    let core = (*r).core;
    let idx = (*r).is_stderr as usize;
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled((*r).cancel, &mut err) != 0 {
        req_finish(r, -1, err);
        return 0;
    }
    if (*core).dead {
        let fe = shared(core).final_error;
        if fe.is_null() {
            req_finish(r, 0, null_mut());
        } else {
            req_finish(r, -1, g_error_copy(fe));
        }
        return 0;
    }
    if !(*core).pending_read[idx].is_null() {
        req_finish(r, -1, io_error(IO_ERROR_PENDING, &tr("read already in progress")));
        return 0;
    }
    (*core).pending_read[idx] = req_take(r, true);
    ssh_channel_pump(core);
    core_poke(core);
    0
}

unsafe extern "C" fn invoke_write(data: *mut c_void) -> Gboolean {
    let r = data.cast::<IoReq>();
    let core = (*r).core;
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled((*r).cancel, &mut err) != 0 {
        req_finish(r, -1, err);
        return 0;
    }
    if (*core).dead || (*core).stdin_closed {
        req_finish(r, -1, make_closed_error(core));
        return 0;
    }
    if !(*core).pending_write.is_null() {
        req_finish(r, -1, io_error(IO_ERROR_PENDING, &tr("write already in progress")));
        return 0;
    }
    (*core).pending_write = req_take(r, true);
    ssh_channel_pump(core);
    core_poke(core);
    0
}

unsafe extern "C" fn invoke_close_out(data: *mut c_void) -> Gboolean {
    let r = data.cast::<IoReq>();
    let core = (*r).core;
    (*core).stdin_closed = true;
    (*core).want_send_eof = true;
    if (*core).dead || (*core).eof_sent || !(*core).pending_close_out.is_null() {
        req_finish(r, 1, null_mut());
        return 0;
    }
    (*core).pending_close_out = req_take(r, false);
    ssh_channel_pump(core);
    core_poke(core);
    0
}

unsafe extern "C" fn invoke_force_close(data: *mut c_void) -> Gboolean {
    let core = data.cast::<Core>();
    (*core).local_closed = true;
    if !(*core).dead {
        terminate_channel(core, std::ptr::null(), true);
        core_poke(core);
    }
    ssh_channel_core_unref(core);
    0
}

struct ResizeCall {
    core: *mut Core,
    cols: c_int,
    rows: c_int,
}

unsafe extern "C" fn invoke_resize(data: *mut c_void) -> Gboolean {
    let rc = Box::from_raw(data.cast::<ResizeCall>());
    let core = rc.core;
    if !(*core).dead {
        (*core).resize_cols = rc.cols;
        (*core).resize_rows = rc.rows;
        (*core).resize_pending = true;
        ssh_channel_pump(core);
        core_poke(core);
    }
    ssh_channel_core_unref(core);
    0
}

unsafe extern "C" fn invoke_wait_exit(data: *mut c_void) -> Gboolean {
    let ew = data.cast::<IoReq>();
    let core = (*ew).core;
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled((*ew).cancel, &mut err) != 0 {
        req_finish(ew, -1, err);
        return 0;
    }
    let (has, status, fe) = {
        let sh = shared(core);
        (sh.has_exit, sh.exit_status, sh.final_error)
    };
    if has {
        req_finish(ew, status as isize, null_mut());
        return 0;
    }
    if (*core).dead || (*core).remote_closed {
        req_finish(ew, -1, if fe.is_null() { null_mut() } else { g_error_copy(fe) });
        return 0;
    }
    let owned = req_take(ew, true);
    (*core).exit_waiters.get_or_insert_with(Vec::new).push(owned);
    0
}

/// Whether the channel stopped, with a copy of its error (when wanted)
unsafe fn core_is_stopped(core: *const Core, out_err: *mut *mut GError) -> bool {
    let sh = shared(core);
    if sh.stopped && !out_err.is_null() && !sh.final_error.is_null() {
        *out_err = g_error_copy(sh.final_error);
    }
    sh.stopped
}

unsafe fn core_owner_release(core: *mut Core) {
    if core.is_null() {
        return;
    }
    if (*core).owner_refs.fetch_sub(1, Ordering::SeqCst) == 1 && !core_is_stopped(core, null_mut()) {
        g_main_context_invoke((*core).driver.context, invoke_force_close, ssh_channel_core_ref(core).cast());
    }
    ssh_channel_core_unref(core);
}

unsafe fn req_new(core: *mut Core, task: *mut c_void, waiter: *const SyncWaiter, cancel: *mut c_void) -> *mut IoReq {
    Box::into_raw(Box::new(IoReq {
        core: ssh_channel_core_ref(core),
        task,
        waiter,
        cancel: if cancel.is_null() { null_mut() } else { g_object_ref(cancel) },
        cancel_id: 0,
        rbuf: null_mut(),
        wbuf: std::ptr::null(),
        count: 0,
        is_stderr: false,
        handled: false,
    }))
}

unsafe fn req_post(core: *mut Core, f: SourceFunc, r: *mut IoReq) {
    g_main_context_invoke_full((*core).driver.context, PRIORITY_DEFAULT, f, r.cast(), Some(req_free));
}

/// g_return_val_if_fail(): FALSE (and a critical message) when cond fails
/// g_return_val_if_fail(): the warning when `cond` is false
pub(crate) fn check(cond: bool, function: &CStr, expression: &CStr) -> bool {
    if !cond {
        glib::return_if_fail_warning(function, expression);
    }
    cond
}

#[path = "ssh_channel_types.rs"]
mod types;
pub use types::*;
