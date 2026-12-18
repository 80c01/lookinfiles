//! Remote commands on libssh exec channels (src/core/ssh_link_exec.h): no
//! ssh program started, no login of its own. stdin is written and stdout and
//! stderr read together, in a main context of the call's own.

use super::ssh_channel::{ssh_channel_force_close, ssh_channel_get_stderr, ssh_channel_wait_exit_sync};
use super::ssh_link::{ssh_link_open_channel_sync, SshLink};
use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

const CHUNK: usize = 16384;
const CHANNEL_KIND_EXEC: c_int = 0;
use gtk4::glib::ffi::G_PRIORITY_DEFAULT as PRIORITY_DEFAULT;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED as IO_ERROR_CONNECTION_CLOSED;

type GError = c_void;
type Ready = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_main_context_new() -> *mut c_void;
    fn g_main_context_unref(context: *mut c_void);
    fn g_main_context_iteration(context: *mut c_void, may_block: Gboolean) -> Gboolean;
    fn g_main_context_push_thread_default(context: *mut c_void);
    fn g_main_context_pop_thread_default(context: *mut c_void);
    fn g_main_context_default() -> *mut c_void;
    fn g_main_context_is_owner(context: *mut c_void) -> Gboolean;
    fn g_io_stream_get_input_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_get_output_stream(stream: *mut c_void) -> *mut c_void;
    fn g_input_stream_read_async(stream: *mut c_void, buffer: *mut c_void, count: usize, prio: c_int, cancellable: *mut c_void, cb: Ready, data: *mut c_void);
    fn g_input_stream_read_finish(stream: *mut c_void, result: *mut c_void, error: *mut *mut GError) -> isize;
    fn g_output_stream_write_all_async(stream: *mut c_void, buffer: *const c_void, count: usize, prio: c_int, cancellable: *mut c_void, cb: Ready, data: *mut c_void);
    fn g_output_stream_write_all_finish(stream: *mut c_void, result: *mut c_void, bytes_written: *mut usize, error: *mut *mut GError) -> Gboolean;
    fn g_output_stream_close_async(stream: *mut c_void, prio: c_int, cancellable: *mut c_void, cb: AsyncReady, data: *mut c_void);
    fn g_output_stream_close_finish(stream: *mut c_void, result: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut GError;
    fn g_propagate_error(dest: *mut *mut GError, src: *mut GError);
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
}

/// Reads stdout and stderr and writes stdin together until all three are
/// done
struct Run {
    src: [*mut c_void; 2], // stdout, stderr
    buf: [Vec<u8>; 2],
    chunk: [Box<[u8; CHUNK]>; 2],
    sink: *mut c_void,
    cancel: *mut c_void,
    pending: i32,         // reads, write and close in flight
    error: *mut GError,   // the first one
}

unsafe fn keep_error(r: &mut Run, e: *mut GError) {
    if r.error.is_null() {
        r.error = e;
    } else {
        glib::g_error_free(e);
    }
}

unsafe fn read_next(r: *mut Run, i: usize) {
    (*r).pending += 1;
    let buf = (*r).chunk[i].as_mut_ptr();
    g_input_stream_read_async((*r).src[i], buf.cast(), CHUNK, PRIORITY_DEFAULT, (*r).cancel, on_read, r.cast());
}

unsafe extern "C" fn on_read(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let r = data.cast::<Run>();
    let i = if source == (*r).src[0] { 0 } else { 1 };
    let mut e = null_mut();
    let n = g_input_stream_read_finish(source, res, &mut e);
    (*r).pending -= 1;
    if n < 0 {
        keep_error(&mut *r, e);
    } else if n > 0 {
        let run = &mut *r;
        run.buf[i].extend_from_slice(&run.chunk[i][..n as usize]);
        if (*r).error.is_null() {
            read_next(r, i);
        }
    }
}

unsafe extern "C" fn on_closed(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let r = data.cast::<Run>();
    // Not an error of the command: it may end without reading its input
    g_output_stream_close_finish(source, res, null_mut());
    (*r).pending -= 1;
}

unsafe fn close_sink(r: *mut Run) {
    (*r).pending += 1;
    g_output_stream_close_async((*r).sink, PRIORITY_DEFAULT, (*r).cancel, Some(on_closed), r.cast());
}

unsafe extern "C" fn on_written(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let r = data.cast::<Run>();
    (*r).pending -= 1;
    // A failed write is not an error of the command either (as above)
    if g_output_stream_write_all_finish(source, res, null_mut(), null_mut()) == 0 {
        return;
    }
    close_sink(r); // EOF: the command reads no more
}

unsafe fn to_bytes(v: &[u8]) -> *mut c_void {
    g_bytes_new(v.as_ptr().cast(), v.len())
}

unsafe fn run_here(link: *mut c_void, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, err: *mut *mut c_void, error: *mut *mut GError) -> bool {
    let ch = ssh_link_open_channel_sync(link.cast::<SshLink>(), CHANNEL_KIND_EXEC, command, 0, 0, cancel, error);
    if ch.is_null() {
        return false;
    }
    let ctx = g_main_context_new();
    let mut run = Box::new(Run {
        src: [g_io_stream_get_input_stream(ch.cast()), ssh_channel_get_stderr(ch)],
        buf: [Vec::new(), Vec::new()],
        chunk: [Box::new([0; CHUNK]), Box::new([0; CHUNK])],
        sink: g_io_stream_get_output_stream(ch.cast()),
        cancel,
        pending: 0,
        error: null_mut(),
    });
    let r: *mut Run = &mut *run;
    g_main_context_push_thread_default(ctx); // the channel completes there
    read_next(r, 0);
    read_next(r, 1);
    let mut len = 0usize;
    let data = if input.is_null() { std::ptr::null() } else { g_bytes_get_data(input, &mut len) };
    if len > 0 {
        (*r).pending += 1;
        g_output_stream_write_all_async((*r).sink, data, len, PRIORITY_DEFAULT, cancel, on_written, r.cast());
    } else {
        close_sink(r);
    }
    while (*r).pending > 0 {
        g_main_context_iteration(ctx, 1);
    }
    g_main_context_pop_thread_default(ctx);

    let mut code: c_int = -1;
    if (*r).error.is_null() {
        ssh_channel_wait_exit_sync(ch, cancel, &mut code, &mut (*r).error);
    }
    if (*r).error.is_null() && code < 0 {
        let m = tr("the remote command ended without an exit status");
        (*r).error = g_error_new_literal(g_io_error_quark(), IO_ERROR_CONNECTION_CLOSED, m.as_ptr());
    }
    ssh_channel_force_close(ch);
    glib::g_object_unref(ch.cast());
    g_main_context_unref(ctx);
    if !(*r).error.is_null() {
        g_propagate_error(error, (*r).error);
        return false;
    }
    *status = code;
    *out = to_bytes(&run.buf[0]);
    if !err.is_null() {
        *err = to_bytes(&run.buf[1]);
    }
    true
}

struct Call {
    link: *mut c_void,
    command: *const c_char,
    input: *mut c_void,
    cancel: *mut c_void,
    status: *mut c_int,
    out: *mut *mut c_void,
    err: *mut *mut c_void,
    error: *mut *mut GError,
}
// SAFETY: the caller waits for the thread, which alone uses these meanwhile
unsafe impl Send for Call {}

/// Run command on link: write input (NULL: none) to its stdin, then close
/// it; collect stdout and stderr. On the main thread it waits for a worker
/// thread (the channel's sync calls refuse the main thread).
///
/// # Safety
/// `link` a link; `command` a C string; `input` NULL or a GBytes; `cancel`
/// NULL or a GCancellable; `status`, `out` valid; `err`, `error` NULL or
/// valid.
pub unsafe extern "C" fn ssh_link_exec(link: *mut c_void, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, err: *mut *mut c_void, error: *mut *mut GError) -> Gboolean {
    *out = null_mut();
    if !err.is_null() {
        *err = null_mut();
    }
    if g_main_context_is_owner(g_main_context_default()) == 0 {
        return run_here(link, command, input, cancel, status, out, err, error) as Gboolean;
    }
    let c = Call { link, command, input, cancel, status, out, err, error };
    let worker = std::thread::Builder::new().name("ssh-exec".into()).spawn(move || {
        let c = c;
        // SAFETY: the pointers stay valid: this thread is joined below
        unsafe { run_here(c.link, c.command, c.input, c.cancel, c.status, c.out, c.err, c.error) }
    });
    worker.expect("thread").join().unwrap_or(false) as Gboolean
}
