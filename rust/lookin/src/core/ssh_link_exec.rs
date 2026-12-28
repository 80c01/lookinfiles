//! Remote commands on libssh exec channels (core/ssh_link_exec.rs): no
//! ssh program started, no login of its own. stdin is written and stdout and
//! stderr read together, in a main context of the call's own.

#![forbid(unsafe_code)]

use super::ssh_channel::{ChannelKind, SshChannel};
use super::ssh_link::SshLink;
use crate::gettext::tr;
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use std::cell::RefCell;
use std::ffi::{c_int, CStr};
use std::rc::Rc;

const CHUNK: usize = 16384;

/// The most kept of what a command writes
const OUTPUT_MAX: usize = 512 << 20;

fn too_long() -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::MessageTooLarge, &tr("the remote command wrote too much"))
}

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
                    if run.buf[i].len() > OUTPUT_MAX && run.error.is_none() {
                        run.error = Some(too_long());
                    }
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
fn collect(ch: &SshChannel, input: &[u8], cancel: Option<&gio::Cancellable>) -> Run {
    let ctx = glib::MainContext::new();
    let r: Shared = Rc::default();
    // the channel completes in the thread-default context
    let done = ctx.with_thread_default(|| {
        read_next(&r, &ch.stdout(), 0, cancel);
        read_next(&r, &ch.stderr(), 1, cancel);
        write_input(&r, &ch.stdin(), input, cancel);
        while r.borrow().pending > 0 {
            ctx.iteration(true);
        }
    });
    if done.is_err() {
        keep_error(&r, glib::Error::new(gio::IOErrorEnum::Failed, "cannot use a main context"));
    }
    r.take()
}

/// An exit status, stdout and stderr
type Output = (c_int, Vec<u8>, Vec<u8>);

impl SshLink {
    /// Open an exec channel of command on link and run it here (not the main
    /// thread)
    fn run_here(&self, command: &CStr, input: &[u8], cancel: Option<&gio::Cancellable>) -> Result<Output, glib::Error> {
        let ch = self.open_channel_sync(ChannelKind::Exec(command.to_owned()), None, cancel)?;
        let run = collect(&ch, input, cancel);
        if let Some(e) = run.error {
            return Err(e);
        }
        let code = ch.wait_exit(cancel)?;
        if code < 0 {
            // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
            let m = tr("the remote command ended without an exit status");
            return Err(glib::Error::new(gio::IOErrorEnum::BrokenPipe, &m));
        }
        let [out, err] = run.buf;
        Ok((code, out, err))
    }

    /// Run command on link: write input to its stdin, then close it; its exit
    /// status, stdout and stderr. On the main thread it waits for a worker
    /// thread (the channel's blocking calls refuse the main thread).
    pub fn exec(&self, command: &CStr, input: &[u8], cancel: Option<&gio::Cancellable>) -> Result<Output, glib::Error> {
        if !glib::MainContext::default().is_owner() {
            return self.run_here(command, input, cancel);
        }
        std::thread::scope(|s| {
            let worker = std::thread::Builder::new()
                .name("ssh-exec".into())
                .spawn_scoped(s, || self.run_here(command, input, cancel));
            let failed = || glib::Error::new(gio::IOErrorEnum::Failed, "");
            worker.expect("thread").join().unwrap_or_else(|_| Err(failed()))
        })
    }
}
