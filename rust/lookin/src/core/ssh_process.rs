//! A remote command as a subprocess or a libssh channel
//! (core/ssh_process.rs): its standard input and output, stopped or
//! waited for. Standard error is dropped.

#[cfg(have_libssh)]
use super::ssh_channel::{ssh_channel_force_close, ssh_channel_get_stderr, ssh_channel_wait_exit_sync};
use gtk4::gio::{self, prelude::*};
use gtk4::glib::translate::from_glib_none;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

/// What runs the command
enum Runner {
    /// A local ssh program
    Subprocess(gio::Subprocess),
    /// A channel of the machine's link (an SshChannel)
    #[cfg(have_libssh)]
    Channel(gio::IOStream),
}

pub struct SshProcess {
    runner: Runner,
    #[cfg_attr(not(have_libssh), allow(dead_code))] // joined only with libssh
    drain: Option<std::thread::JoinHandle<()>>, // reads the channel's stderr
    ended: bool,                                // waited for, or stopped
}

/// The channel object as ssh_channel.rs takes it
#[cfg(have_libssh)]
fn raw_channel(ch: &gio::IOStream) -> *mut super::ssh_channel::SshChannel {
    use gtk4::glib::translate::ToGlibPtr;
    let p: *mut gio::ffi::GIOStream = ch.to_glib_none().0;
    p.cast()
}

/// A stream handed to the drain thread
#[cfg(have_libssh)]
struct Stream(gio::InputStream);
// SAFETY: a GInputStream is a GObject, its refcount is atomic; the drain
// thread is its only user
#[cfg(have_libssh)]
unsafe impl Send for Stream {}

/// Unread stderr would fill the channel's window and stall stdout too
#[cfg(have_libssh)]
fn drain_stderr(err: Stream) {
    let mut buf = [0u8; 4096];
    while err.0.read(&mut buf[..], gio::Cancellable::NONE).is_ok_and(|n| n > 0) {}
}

impl SshProcess {
    /// A process of a GSubprocess started with stdin and stdout pipes
    pub fn of_subprocess(p: gio::Subprocess) -> SshProcess {
        SshProcess { runner: Runner::Subprocess(p), drain: None, ended: false }
    }

    /// A process of an opened SshChannel (exec)
    #[cfg(have_libssh)]
    pub fn of_channel(channel: gio::IOStream) -> SshProcess {
        // SAFETY: an SshChannel; its stderr is a stream it owns, taken with
        // a ref of our own
        let err: Option<gio::InputStream> =
            unsafe { (|p: *mut c_void| (!p.is_null()).then(|| from_glib_none(p.cast::<gio::ffi::GInputStream>())))(ssh_channel_get_stderr(raw_channel(&channel))) };
        let drain = err.map(|err| {
            let err = Stream(err);
            std::thread::Builder::new().name("ssh-stderr".into()).spawn(move || drain_stderr(err)).expect("thread")
        });
        SshProcess { runner: Runner::Channel(channel), drain, ended: false }
    }

    /// Its standard input (None: a subprocess without the pipe)
    pub fn stdin(&self) -> Option<gio::OutputStream> {
        match &self.runner {
            Runner::Subprocess(p) => p.stdin_pipe(),
            #[cfg(have_libssh)]
            Runner::Channel(c) => Some(c.output_stream()),
        }
    }

    /// Its standard output (None: a subprocess without the pipe)
    pub fn stdout(&self) -> Option<gio::InputStream> {
        match &self.runner {
            Runner::Subprocess(p) => p.stdout_pipe(),
            #[cfg(have_libssh)]
            Runner::Channel(c) => Some(c.input_stream()),
        }
    }

    /// Stop it
    pub fn force_exit(&mut self) {
        self.ended = true;
        match &self.runner {
            Runner::Subprocess(p) => p.force_exit(),
            #[cfg(have_libssh)]
            // SAFETY: an SshChannel
            Runner::Channel(c) => unsafe { ssh_channel_force_close(raw_channel(c)) },
        }
    }

    /// Wait for its end (a worker thread for a channel): its exit status,
    /// -1 when unknown
    pub fn wait(&mut self) -> c_int {
        let status = match &self.runner {
            Runner::Subprocess(p) => {
                let _ = p.wait(gio::Cancellable::NONE);
                if p.has_exited() { p.exit_status() } else { -1 }
            }
            #[cfg(have_libssh)]
            Runner::Channel(c) => {
                let mut status: c_int = -1;
                // SAFETY: an SshChannel; status a location of ours
                if unsafe { ssh_channel_wait_exit_sync(raw_channel(c), null_mut(), &mut status, null_mut()) } == 0 {
                    status = -1;
                }
                status
            }
        };
        self.ended = true;
        status
    }
}

impl Drop for SshProcess {
    fn drop(&mut self) {
        if !self.ended {
            self.force_exit();
        }
        #[cfg(have_libssh)]
        if let Runner::Channel(c) = &self.runner {
            // SAFETY: an SshChannel: the drain's read ends
            unsafe { ssh_channel_force_close(raw_channel(c)) };
            if let Some(d) = self.drain.take() {
                let _ = d.join();
            }
        }
    }
}

/// # Safety
/// `proc_` a GSubprocess started with stdin and stdout pipes.
pub unsafe extern "C" fn ssh_process_new_subprocess(proc_: *mut c_void) -> *mut SshProcess {
    Box::into_raw(Box::new(SshProcess::of_subprocess(from_glib_none(proc_.cast::<gio::ffi::GSubprocess>()))))
}

/// # Safety
/// `channel` an opened SshChannel (exec).
pub unsafe extern "C" fn ssh_process_new_channel(channel: *mut c_void) -> *mut SshProcess {
    #[cfg(have_libssh)]
    {
        Box::into_raw(Box::new(SshProcess::of_channel(from_glib_none(channel.cast::<gio::ffi::GIOStream>()))))
    }
    #[cfg(not(have_libssh))]
    {
        let _ = channel;
        null_mut()
    }
}

/// # Safety
/// `p` from ssh_process_new_*().
pub unsafe extern "C" fn ssh_process_get_stdin(p: *mut SshProcess) -> *mut c_void {
    // the stream stays owned by the process
    (*p).stdin().map_or(null_mut(), |s| s.as_ptr().cast())
}

/// # Safety
/// `p` from ssh_process_new_*().
pub unsafe extern "C" fn ssh_process_get_stdout(p: *mut SshProcess) -> *mut c_void {
    // the stream stays owned by the process
    (*p).stdout().map_or(null_mut(), |s| s.as_ptr().cast())
}

/// # Safety
/// `p` from ssh_process_new_*().
pub unsafe extern "C" fn ssh_process_force_exit(p: *mut SshProcess) {
    (*p).force_exit()
}

/// # Safety
/// `p` from ssh_process_new_*(); a worker thread for a channel.
pub unsafe extern "C" fn ssh_process_wait(p: *mut SshProcess) -> c_int {
    (*p).wait()
}

/// # Safety
/// `p` NULL or from ssh_process_new_*(), not used afterwards.
pub unsafe extern "C" fn ssh_process_free(p: *mut SshProcess) {
    if !p.is_null() {
        drop(Box::from_raw(p));
    }
}

/// An SshProcess owned from Rust: freed (stopped first when still running)
/// when dropped
pub struct Process(Box<SshProcess>);

impl Process {
    /// # Safety
    /// `p` NULL or from ssh_process_new_*(), owned by the result.
    pub unsafe fn from_raw(p: *mut SshProcess) -> Option<Process> {
        (!p.is_null()).then(|| Process(Box::from_raw(p)))
    }

    /// Its standard input, None without the pipe
    pub fn try_stdin(&self) -> Option<gio::OutputStream> {
        self.0.stdin()
    }

    /// Its standard output, None without the pipe
    pub fn try_stdout(&self) -> Option<gio::InputStream> {
        self.0.stdout()
    }

    /// Its standard input
    pub fn stdin(&self) -> gio::OutputStream {
        self.0.stdin().expect("a pipe")
    }

    /// Its standard output
    pub fn stdout(&self) -> gio::InputStream {
        self.0.stdout().expect("a pipe")
    }

    /// Stop it
    pub fn force_exit(&mut self) {
        self.0.force_exit()
    }

    /// Wait for its end (a worker thread for a channel): its exit status,
    /// -1 when unknown
    pub fn wait(&mut self) -> c_int {
        self.0.wait()
    }
}
