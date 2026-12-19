//! A remote command as a subprocess or a libssh channel
//! (core/ssh_process.rs): its standard input and output, stopped or
//! waited for. Standard error is dropped.

#[cfg(have_libssh)]
use super::ssh_channel::{ssh_channel_force_close, ssh_channel_get_stderr, ssh_channel_wait_exit_sync, SshChannel};
use crate::glib::{self, Gboolean};
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

extern "C" {
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdin_pipe(p: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdout_pipe(p: *mut c_void) -> *mut c_void;
    fn g_subprocess_force_exit(p: *mut c_void);
    fn g_subprocess_wait(p: *mut c_void, cancel: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_subprocess_get_if_exited(p: *mut c_void) -> Gboolean;
    fn g_subprocess_get_exit_status(p: *mut c_void) -> c_int;
    fn g_io_stream_get_input_stream(s: *mut c_void) -> *mut c_void;
    fn g_io_stream_get_output_stream(s: *mut c_void) -> *mut c_void;
}

#[cfg(have_libssh)]
extern "C" {
    fn g_input_stream_read(s: *mut c_void, buf: *mut c_void, count: usize, cancel: *mut c_void, error: *mut *mut c_void) -> isize;
}

pub struct SshProcess {
    proc_: *mut c_void,   // a GSubprocess, or
    channel: *mut c_void, // an SshChannel
    drain: Option<std::thread::JoinHandle<()>>, // reads the channel's stderr
    ended: bool,          // waited for, or stopped
}

/// # Safety
/// `proc_` a GSubprocess started with stdin and stdout pipes.
pub unsafe extern "C" fn ssh_process_new_subprocess(proc_: *mut c_void) -> *mut SshProcess {
    Box::into_raw(Box::new(SshProcess { proc_: g_object_ref(proc_), channel: null_mut(), drain: None, ended: false }))
}

#[cfg(have_libssh)]
struct Stream(*mut c_void);
// SAFETY: a GInputStream is a GObject, its refcount is atomic; the drain
// thread is its only reader
#[cfg(have_libssh)]
unsafe impl Send for Stream {}

/// Unread stderr would fill the channel's window and stall stdout too
#[cfg(have_libssh)]
fn drain_stderr(err: Stream) {
    let mut buf = [0u8; 4096];
    // SAFETY: err holds a ref of a live GInputStream
    unsafe {
        while g_input_stream_read(err.0, buf.as_mut_ptr().cast(), buf.len(), null_mut(), null_mut()) > 0 {}
        glib::g_object_unref(err.0);
    }
}

/// # Safety
/// `channel` an opened SshChannel (exec).
pub unsafe extern "C" fn ssh_process_new_channel(channel: *mut c_void) -> *mut SshProcess {
    #[cfg(have_libssh)]
    {
        let channel = g_object_ref(channel);
        let err = Stream(g_object_ref(ssh_channel_get_stderr(channel.cast::<SshChannel>())));
        let drain = std::thread::Builder::new().name("ssh-stderr".into()).spawn(move || drain_stderr(err)).expect("thread");
        Box::into_raw(Box::new(SshProcess { proc_: null_mut(), channel, drain: Some(drain), ended: false }))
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
    let p = &*p;
    if !p.proc_.is_null() {
        g_subprocess_get_stdin_pipe(p.proc_)
    } else {
        g_io_stream_get_output_stream(p.channel)
    }
}

/// # Safety
/// `p` from ssh_process_new_*().
pub unsafe extern "C" fn ssh_process_get_stdout(p: *mut SshProcess) -> *mut c_void {
    let p = &*p;
    if !p.proc_.is_null() {
        g_subprocess_get_stdout_pipe(p.proc_)
    } else {
        g_io_stream_get_input_stream(p.channel)
    }
}

/// # Safety
/// `p` from ssh_process_new_*().
pub unsafe extern "C" fn ssh_process_force_exit(p: *mut SshProcess) {
    let p = &mut *p;
    p.ended = true;
    if !p.proc_.is_null() {
        g_subprocess_force_exit(p.proc_);
        return;
    }
    #[cfg(have_libssh)]
    ssh_channel_force_close(p.channel.cast::<SshChannel>());
}

/// # Safety
/// `p` from ssh_process_new_*(); a worker thread for a channel.
pub unsafe extern "C" fn ssh_process_wait(p: *mut SshProcess) -> c_int {
    let p = &mut *p;
    if !p.proc_.is_null() {
        g_subprocess_wait(p.proc_, null_mut(), null_mut());
        p.ended = true;
        return if g_subprocess_get_if_exited(p.proc_) != 0 { g_subprocess_get_exit_status(p.proc_) } else { -1 };
    }
    #[allow(unused_mut)]
    let mut status: c_int = -1;
    #[cfg(have_libssh)]
    if ssh_channel_wait_exit_sync(p.channel.cast::<SshChannel>(), null_mut(), &mut status, null_mut()) == 0 {
        status = -1;
    }
    p.ended = true;
    status
}

/// # Safety
/// `p` NULL or from ssh_process_new_*(), not used afterwards.
pub unsafe extern "C" fn ssh_process_free(p: *mut SshProcess) {
    if p.is_null() {
        return;
    }
    if !(*p).ended {
        ssh_process_force_exit(p);
    }
    let mut p = Box::from_raw(p);
    if !p.proc_.is_null() {
        glib::g_object_unref(p.proc_);
    } else {
        #[cfg(have_libssh)]
        ssh_channel_force_close(p.channel.cast::<SshChannel>()); // the drain's read ends
        if let Some(d) = p.drain.take() {
            let _ = d.join();
        }
        glib::g_object_unref(p.channel);
    }
}

/// An SshProcess owned from Rust: freed (stopped first when still running)
/// when dropped
pub struct Process(*mut SshProcess);

impl Process {
    /// # Safety
    /// `p` NULL or from ssh_process_new_*(), owned by the result.
    pub unsafe fn from_raw(p: *mut SshProcess) -> Option<Process> {
        (!p.is_null()).then_some(Process(p))
    }

    /// Its standard input
    pub fn stdin(&self) -> gtk4::gio::OutputStream {
        // SAFETY: a live process; the stream is its own, taken with a ref
        unsafe { gtk4::glib::translate::from_glib_none(ssh_process_get_stdin(self.0).cast::<gtk4::gio::ffi::GOutputStream>()) }
    }

    /// Its standard output
    pub fn stdout(&self) -> gtk4::gio::InputStream {
        // SAFETY: a live process; the stream is its own, taken with a ref
        unsafe { gtk4::glib::translate::from_glib_none(ssh_process_get_stdout(self.0).cast::<gtk4::gio::ffi::GInputStream>()) }
    }

    /// Stop it
    pub fn force_exit(&mut self) {
        // SAFETY: a live process
        unsafe { ssh_process_force_exit(self.0) }
    }

    /// Wait for its end (a worker thread for a channel): its exit status,
    /// -1 when unknown
    pub fn wait(&mut self) -> c_int {
        // SAFETY: a live process
        unsafe { ssh_process_wait(self.0) }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: owned, not used afterwards
        unsafe { ssh_process_free(self.0) }
    }
}
