//! A remote command as a subprocess or a libssh channel
//! (core/ssh_process.rs): its standard input and output, stopped or
//! waited for. Standard error is dropped.

#[cfg(have_libssh)]
use super::ssh_channel::{ssh_channel_force_close, ssh_channel_get_stderr, ssh_channel_wait_exit_sync};
use gtk4::gio;
#[cfg(have_libssh)]
use gtk4::gio::prelude::*;
#[cfg(have_libssh)]
use gtk4::glib::translate::from_glib_none;
use std::ffi::c_int;
#[cfg(have_libssh)]
use std::ffi::c_void;
#[cfg(have_libssh)]
use std::ptr::null_mut;

/// What runs the command
#[derive(Clone)]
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
    ended: bool, // waited for, or stopped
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

impl Runner {
    fn stop(&self) {
        match self {
            Runner::Subprocess(p) => p.force_exit(),
            #[cfg(have_libssh)]
            // SAFETY: an SshChannel
            Runner::Channel(c) => unsafe { ssh_channel_force_close(raw_channel(c)) },
        }
    }
}

/// Stops a process from any thread, while another uses it
pub struct Stopper(Runner);

// SAFETY: a GObject's refcount is atomic, and g_subprocess_force_exit() and
// ssh_channel_force_close(), all a Stopper calls, take any thread
unsafe impl Send for Stopper {}
unsafe impl Sync for Stopper {}

impl Stopper {
    pub fn stop(&self) {
        self.0.stop();
    }
}

/// The streams of an ssh run, for a caller that reads and writes them itself
pub struct SshStreams {
    pub stdin: gio::OutputStream,
    pub stdout: gio::InputStream,
    pub stderr: Option<gio::InputStream>,
    pub stopper: Stopper,
}

impl SshStreams {
    /// Of a GSubprocess started with its three pipes
    pub fn of_subprocess(p: gio::Subprocess) -> SshStreams {
        SshStreams {
            stdin: p.stdin_pipe().expect("a pipe"),
            stdout: p.stdout_pipe().expect("a pipe"),
            stderr: p.stderr_pipe(),
            stopper: Stopper(Runner::Subprocess(p)),
        }
    }

    /// Of an SshChannel
    #[cfg(have_libssh)]
    pub fn of_channel(channel: gio::IOStream) -> SshStreams {
        SshStreams {
            stdin: channel.output_stream(),
            stdout: channel.input_stream(),
            stderr: channel_stderr(&channel),
            stopper: Stopper(Runner::Channel(channel)),
        }
    }
}

/// The standard error of an SshChannel
#[cfg(have_libssh)]
fn channel_stderr(channel: &gio::IOStream) -> Option<gio::InputStream> {
    // SAFETY: an SshChannel; its stderr is a stream it owns, taken with a
    // ref of our own
    unsafe {
        let err: *mut c_void = ssh_channel_get_stderr(raw_channel(channel));
        (!err.is_null()).then(|| from_glib_none(err.cast::<gio::ffi::GInputStream>()))
    }
}

impl SshProcess {
    /// A process of a GSubprocess started with stdin and stdout pipes
    pub fn of_subprocess(p: gio::Subprocess) -> SshProcess {
        SshProcess { runner: Runner::Subprocess(p), drain: None, ended: false }
    }

    /// A process of an opened SshChannel (exec)
    #[cfg(have_libssh)]
    pub fn of_channel(channel: gio::IOStream) -> SshProcess {
        let drain = channel_stderr(&channel).map(|err| {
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
        self.runner.stop();
    }

    /// Wait for its end (a worker thread for a channel): its exit status,
    /// -1 when unknown
    pub fn wait(&mut self) -> c_int {
        let status = match &self.runner {
            Runner::Subprocess(p) => {
                let _ = p.wait(gio::Cancellable::NONE);
                if p.has_exited() {
                    p.exit_status()
                } else {
                    -1
                }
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

/// An SshProcess owned from Rust: freed (stopped first when still running)
/// when dropped
pub struct Process(Box<SshProcess>);

impl From<SshProcess> for Process {
    fn from(p: SshProcess) -> Process {
        Process(Box::new(p))
    }
}

impl Process {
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

    /// What stops it from another thread
    pub fn stopper(&self) -> Stopper {
        Stopper(self.0.runner.clone())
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
