//! Debug log of the libssh links (core/ssh_trace.rs): off unless
//! LOOKINFILES_SSH_LOG names a file; libssh's own messages and the link's
//! steps are appended there, one line each, with the time and thread.
//! Callers format the text and call ssh_trace_bytes().

#![forbid(unsafe_code)]

use super::ssh_lib::{self, Session};
use std::cell::RefCell;
use std::ffi::c_int;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, Once};

static LOG: Mutex<Option<File>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);

fn write_line(text: &[u8]) {
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = log.as_mut() {
        let stamp = gtk4::glib::DateTime::now_local().and_then(|now| now.format("%H:%M:%S.%f")).unwrap_or_default();
        let thread = std::thread::current();
        let thread = thread.name().map_or_else(|| format!("{:?}", thread.id()), str::to_owned);
        let mut line = Vec::with_capacity(stamp.len() + text.len() + 24);
        line.extend_from_slice(stamp.as_bytes());
        line.extend_from_slice(format!(" [{thread}] ").as_bytes());
        line.extend_from_slice(text);
        line.push(b'\n');
        let _ = f.write_all(&line);
        let _ = f.flush();
    }
}

thread_local! {
    // libssh repeats the same message on every call of a busy loop: one
    // line, then how many times it came again, written when another comes
    static LAST: RefCell<(Option<Vec<u8>>, u32)> = const { RefCell::new((None, 0)) };
}

/// A message of libssh, for the log
fn on_libssh_log(priority: c_int, function: &[u8], message: &[u8]) {
    let mut line = format!("libssh({}) ", priority).into_bytes();
    line.extend_from_slice(function);
    line.extend_from_slice(b": ");
    line.extend_from_slice(message);
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if last.0.as_deref() == Some(&line[..]) {
            last.1 += 1;
            return;
        }
        if last.1 > 0 {
            write_line(format!("libssh: (previous message {} more times)", last.1).as_bytes());
            last.1 = 0;
        }
        write_line(&line);
        last.0 = Some(line);
    });
}

/// Read LOOKINFILES_SSH_LOG once
pub fn ssh_trace_setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(path) = std::env::var_os("LOOKINFILES_SSH_LOG") else { return };
        if path.is_empty() {
            return;
        }
        if let Ok(f) = std::fs::OpenOptions::new().append(true).create(true).open(&path) {
            *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
            ON.store(true, Ordering::Release);
            write_line(b"---- ssh log started");
        }
    });
}

/// Whether the log is on
pub fn ssh_trace_enabled() -> bool {
    ON.load(Ordering::Acquire)
}

/// Append one line of bytes, up to a NUL (no-op when off)
pub fn ssh_trace_bytes(text: &[u8]) {
    if ON.load(Ordering::Acquire) {
        write_line(crate::glib::until_nul(text));
    }
}

/// Route libssh's own messages of the calling thread to the log
pub fn ssh_trace_thread() {
    if ssh_trace_enabled() {
        ssh_lib::log_to(on_libssh_log);
    }
}

/// One line with the session's resolved options
pub fn ssh_trace_session(session: &Session) {
    if !ssh_trace_enabled() {
        return;
    }
    let r = session.resolved();
    let mut line = b"connect ".to_vec();
    line.extend_from_slice(r.user.as_deref().unwrap_or(b"?"));
    line.push(b'@');
    line.extend_from_slice(r.host.as_deref().unwrap_or(b"?"));
    line.extend_from_slice(format!(" port {} proxy=", r.port).as_bytes());
    line.extend_from_slice(r.proxy_command.as_deref().unwrap_or(b"none"));
    line.extend_from_slice(b" (libssh ");
    line.extend_from_slice(&ssh_lib::version());
    line.push(b')');
    write_line(&line);
}

/// true for the first 300 calls on counter, then one in a thousand
pub fn ssh_trace_sample(counter: &AtomicU32) -> bool {
    if !ON.load(Ordering::Acquire) {
        return false;
    }
    let n = counter.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    n <= 300 || n % 1000 == 0
}
