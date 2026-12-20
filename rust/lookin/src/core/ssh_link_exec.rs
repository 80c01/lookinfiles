//! Remote commands on libssh exec channels (core/ssh_link_exec.rs): no
//! ssh program started, no login of its own. stdin is written and stdout and
//! stderr read together, in a main context of the call's own.

use super::ssh_channel::{ssh_channel_force_close, ssh_channel_get_stderr, ssh_channel_wait_exit_sync, SshChannel};
use super::ssh_link::{ssh_link_open_channel_sync, SshLink};
use crate::gettext::tr;
use crate::glib::{self as g, Gboolean};
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_full, from_glib_none, ToGlibPtr};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::rc::Rc;

const CHUNK: usize = 16384;
const CHANNEL_KIND_EXEC: c_int = 0;

type GError = c_void;

/// What the reads, the write and the close in flight share
#[derive(Default)]
struct Run {
    buf: [Vec<u8>; 2],          // stdout, stderr
    pending: i32,               // reads, write and close in flight
    error: Option<glib::Error>, // the first one
}

type Shared = Rc<RefCell<Run>>;

fn keep_error(r: &Shared, e: glib::Error) {
    let mut r = r.borrow_mut();
    if r.error.is_none() {
        r.error = Some(e);
    }
}

fn read_next(r: &Shared, src: &gio::InputStream, i: usize, cancel: Option<&gio::Cancellable>) {
    r.borrow_mut().pending += 1;
    let (r2, src2, cancel2) = (r.clone(), src.clone(), cancel.cloned());
    src.read_async(vec![0u8; CHUNK], glib::Priority::DEFAULT, cancel, move |res| {
        r2.borrow_mut().pending -= 1;
        match res {
            Err((_, e)) => keep_error(&r2, e),
            Ok((chunk, n)) if n > 0 => {
                let more = {
                    let mut run = r2.borrow_mut();
                    run.buf[i].extend_from_slice(&chunk[..n]);
                    run.error.is_none()
                };
                if more {
                    read_next(&r2, &src2, i, cancel2.as_ref());
                }
            }
            Ok(_) => {}
        }
    });
}

fn close_sink(r: &Shared, sink: &gio::OutputStream, cancel: Option<&gio::Cancellable>) {
    r.borrow_mut().pending += 1;
    let r2 = r.clone();
    // Not an error of the command: it may end without reading its input
    sink.close_async(glib::Priority::DEFAULT, cancel, move |_| r2.borrow_mut().pending -= 1);
}

/// Write input to sink, then close it (EOF: the command reads no more)
fn write_input(r: &Shared, sink: &gio::OutputStream, input: &[u8], cancel: Option<&gio::Cancellable>) {
    if input.is_empty() {
        close_sink(r, sink, cancel);
        return;
    }
    r.borrow_mut().pending += 1;
    let (r2, sink2, cancel2) = (r.clone(), sink.clone(), cancel.cloned());
    sink.write_all_async(input.to_vec(), glib::Priority::DEFAULT, cancel, move |res| {
        r2.borrow_mut().pending -= 1;
        // A failed write is not an error of the command either (as above)
        if matches!(res, Ok((_, _, None))) {
            close_sink(&r2, &sink2, cancel2.as_ref());
        }
    });
}

/// stdout and stderr of a channel, input written to its stdin, run in a
/// main context of its own; the first error, if any
fn collect(ch: &gio::IOStream, stderr: Option<gio::InputStream>, input: &[u8], cancel: Option<&gio::Cancellable>) -> Run {
    let ctx = glib::MainContext::new();
    let r: Shared = Rc::default();
    // the channel completes in the thread-default context
    let done = ctx.with_thread_default(|| {
        read_next(&r, &ch.input_stream(), 0, cancel);
        if let Some(err) = &stderr {
            read_next(&r, err, 1, cancel);
        }
        write_input(&r, &ch.output_stream(), input, cancel);
        while r.borrow().pending > 0 {
            ctx.iteration(true);
        }
    });
    if done.is_err() {
        keep_error(&r, glib::Error::new(gio::IOErrorEnum::Failed, "cannot use a main context"));
    }
    r.take()
}

/// The exit status of a channel, waited for
fn wait_exit(ch: &gio::IOStream, cancel: Option<&gio::Cancellable>) -> Result<c_int, glib::Error> {
    let mut code: c_int = -1;
    let mut error: *mut GError = null_mut();
    let raw: *mut gio::ffi::GIOStream = ch.to_glib_none().0;
    let c: *mut gio::ffi::GCancellable = cancel.to_glib_none().0;
    // SAFETY: an SshChannel, NULL or a cancellable; the error handed over
    unsafe {
        ssh_channel_wait_exit_sync(raw.cast(), c.cast(), &mut code, &mut error);
        if !error.is_null() {
            return Err(from_glib_full(error.cast::<glib::ffi::GError>()));
        }
    }
    Ok(code)
}

/// run_here() once the channel is open: the status, stdout and stderr
fn run_channel(ch: gio::IOStream, input: &[u8], cancel: Option<&gio::Cancellable>) -> Result<(c_int, Vec<u8>, Vec<u8>), glib::Error> {
    let raw: *mut gio::ffi::GIOStream = ch.to_glib_none().0;
    let raw = raw.cast::<SshChannel>();
    // SAFETY: an SshChannel; its stderr a stream it owns, taken with a ref
    let stderr: Option<gio::InputStream> = unsafe {
        let p = ssh_channel_get_stderr(raw).cast::<gio::ffi::GInputStream>();
        (!p.is_null()).then(|| from_glib_none(p))
    };
    let mut run = collect(&ch, stderr, input, cancel);
    let mut code: c_int = -1;
    if run.error.is_none() {
        match wait_exit(&ch, cancel) {
            Ok(c) => code = c,
            Err(e) => run.error = Some(e),
        }
    }
    if run.error.is_none() && code < 0 {
        let m = tr("the remote command ended without an exit status");
        // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
        run.error = Some(glib::Error::new(gio::IOErrorEnum::BrokenPipe, &m.to_string_lossy()));
    }
    // SAFETY: an SshChannel
    unsafe { ssh_channel_force_close(raw) };
    match run.error {
        Some(e) => Err(e),
        None => {
            let [out, err] = run.buf;
            Ok((code, out, err))
        }
    }
}

/// Open an exec channel of command on link and run it here (not the main
/// thread)
///
/// # Safety
/// `link` a link; `command` a C string; `cancel` NULL or a GCancellable.
/// The error is None when the channel did not open and said nothing.
unsafe fn run_here(link: *mut c_void, command: *const c_char, input: &[u8], cancel: *mut c_void)
                   -> Result<(c_int, Vec<u8>, Vec<u8>), Option<glib::Error>> {
    let mut error: *mut GError = null_mut();
    let ch = ssh_link_open_channel_sync(link.cast::<SshLink>(), CHANNEL_KIND_EXEC, command, 0, 0, cancel, &mut error);
    if ch.is_null() {
        return Err((!error.is_null()).then(|| from_glib_full(error.cast::<glib::ffi::GError>())));
    }
    let cancel: Option<gio::Cancellable> = (!cancel.is_null()).then(|| from_glib_none(cancel.cast::<gio::ffi::GCancellable>()));
    run_channel(from_glib_full(ch.cast::<gio::ffi::GIOStream>()), input, cancel.as_ref()).map_err(Some)
}

struct Call {
    link: *mut c_void,
    command: *const c_char,
    cancel: *mut c_void,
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
    let input: Vec<u8> = if input.is_null() {
        Vec::new()
    } else {
        let b: glib::Bytes = from_glib_none(input.cast::<glib::ffi::GBytes>());
        b.to_vec()
    };
    let res = if !glib::MainContext::default().is_owner() {
        run_here(link, command, &input, cancel)
    } else {
        let c = Call { link, command, cancel };
        let worker = std::thread::Builder::new().name("ssh-exec".into()).spawn(move || {
            let c = c;
            // SAFETY: the pointers stay valid: this thread is joined below
            unsafe { run_here(c.link, c.command, &input, c.cancel) }
        });
        match worker.expect("thread").join() {
            Ok(r) => r,
            Err(_) => Err(None),
        }
    };
    match res {
        Ok((code, o, e)) => {
            *status = code;
            *out = g::bytes_new(&o);
            if !err.is_null() {
                *err = g::bytes_new(&e);
            }
            1
        }
        Err(e) => {
            if let Some(e) = e {
                g::set_gerror(error, e);
            }
            0
        }
    }
}
