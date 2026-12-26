//! A remote command as a subprocess or a libssh channel
//! (core/ssh_process.rs): its standard input and output, stopped or
//! waited for. Standard error is dropped.

#[cfg(have_libssh)]
use super::ssh_channel::{ChannelCloser, SshChannel};
use gtk4::gio;
use std::ffi::c_int;

/// What runs the command
enum Runner {
    /// A local ssh program
    Subprocess(gio::Subprocess),
    /// A channel of the machine's link
    #[cfg(have_libssh)]
    Channel(SshChannel),
}

pub struct SshProcess {
    runner: Runner,
    #[cfg_attr(not(have_libssh), allow(dead_code))] // joined only with libssh
    drain: Option<std::thread::JoinHandle<()>>, // reads the channel's stderr
    ended: bool, // waited for, or stopped
}

impl Runner {
    fn stopper(&self) -> Stopper {
        Stopper(match self {
            Runner::Subprocess(p) => Stop::Subprocess(Killable(p.clone())),
            #[cfg(have_libssh)]
            Runner::Channel(c) => Stop::Channel(c.closer()),
        })
    }
}

/// A subprocess that other threads may only kill
struct Killable(gio::Subprocess);

// SAFETY: a GObject's refcount is atomic, and g_subprocess_force_exit(), all
// a Killable calls, takes any thread
unsafe impl Send for Killable {}
unsafe impl Sync for Killable {}

impl Killable {
    fn kill(&self) {
        self.0.force_exit();
    }
}

enum Stop {
    Subprocess(Killable),
    #[cfg(have_libssh)]
    Channel(ChannelCloser),
}

/// Stops a process from any thread, while another uses it
pub struct Stopper(Stop);

impl Stopper {
    pub fn stop(&self) {
        match &self.0 {
            Stop::Subprocess(p) => p.kill(),
            #[cfg(have_libssh)]
            Stop::Channel(c) => c.close(),
        }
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
            stopper: Stopper(Stop::Subprocess(Killable(p))),
        }
    }

    /// Of a channel
    #[cfg(have_libssh)]
    pub fn of_channel(channel: &SshChannel) -> SshStreams {
        SshStreams {
            stdin: channel.stdin(),
            stdout: channel.stdout(),
            stderr: Some(channel.stderr()),
            stopper: Stopper(Stop::Channel(channel.closer())),
        }
    }
}

impl SshProcess {
    /// A process of a GSubprocess started with stdin and stdout pipes
    pub fn of_subprocess(p: gio::Subprocess) -> SshProcess {
        SshProcess { runner: Runner::Subprocess(p), drain: None, ended: false }
    }

    /// A process of an opened channel (exec)
    #[cfg(have_libssh)]
    pub fn of_channel(channel: SshChannel) -> SshProcess {
        let drain =
            std::thread::Builder::new().name("ssh-stderr".into()).spawn(channel.stderr_drain()).expect("thread");
        SshProcess { runner: Runner::Channel(channel), drain: Some(drain), ended: false }
    }

    /// Its standard input (None: a subprocess without the pipe)
    pub fn stdin(&self) -> Option<gio::OutputStream> {
        match &self.runner {
            Runner::Subprocess(p) => p.stdin_pipe(),
            #[cfg(have_libssh)]
            Runner::Channel(c) => Some(c.stdin()),
        }
    }

    /// Its standard output (None: a subprocess without the pipe)
    pub fn stdout(&self) -> Option<gio::InputStream> {
        match &self.runner {
            Runner::Subprocess(p) => p.stdout_pipe(),
            #[cfg(have_libssh)]
            Runner::Channel(c) => Some(c.stdout()),
        }
    }

    /// Stop it
    pub fn force_exit(&mut self) {
        self.ended = true;
        self.runner.stopper().stop();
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
            Runner::Channel(c) => c.wait_exit(None).unwrap_or(-1),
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
            c.force_close(); // the drain's read ends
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
        self.0.runner.stopper()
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
