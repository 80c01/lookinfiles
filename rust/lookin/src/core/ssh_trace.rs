//! Debug log of the libssh links (core/ssh_trace.rs): off unless
//! LOOKINFILES_SSH_LOG names a file; libssh's own messages and the link's
//! steps are appended there, one line each, with the time and thread.
//! ssh_trace() itself is a static inline wrapper in the header (Rust cannot
//! define C-variadic functions): it formats the text and calls
//! ssh_trace_text().

use crate::glib::{self, Gboolean};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::fs::File;
use std::io::Write;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, Once};

const SSH_OPTIONS_HOST: c_int = 0;
const SSH_OPTIONS_USER: c_int = 4;
const SSH_OPTIONS_PROXYCOMMAND: c_int = 19;
const SSH_LOG_DEBUG: c_int = 3;

type LogCallback = unsafe extern "C" fn(c_int, *const c_char, *const c_char, *mut c_void);

extern "C" {
    fn g_date_time_new_now_local() -> *mut glib::GDateTime;
    fn g_date_time_format(dt: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_thread_self() -> *mut c_void;
    fn ssh_set_log_callback(cb: LogCallback) -> c_int;
    fn ssh_set_log_level(level: c_int) -> c_int;
    fn ssh_options_get(session: *mut c_void, kind: c_int, value: *mut *mut c_char) -> c_int;
    fn ssh_options_get_port(session: *mut c_void, port: *mut c_uint) -> c_int;
    fn ssh_version(req: c_int) -> *const c_char;
    fn ssh_string_free_char(s: *mut c_char);
}

static LOG: Mutex<Option<File>> = Mutex::new(None);
static ON: AtomicBool = AtomicBool::new(false);

fn write_line(text: &[u8]) {
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = log.as_mut() {
        // SAFETY: GLib calls; the formatted stamp is freed here
        let (stamp, thread) = unsafe {
            let now = g_date_time_new_now_local();
            let stamp = glib::take(g_date_time_format(now, c"%H:%M:%S.%f".as_ptr())).unwrap_or_default();
            glib::g_date_time_unref(now);
            (stamp, g_thread_self())
        };
        let mut line = Vec::with_capacity(stamp.len() + text.len() + 24);
        line.extend_from_slice(&stamp);
        line.extend_from_slice(format!(" [{:p}] ", thread).as_bytes());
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

fn text_or(p: *const c_char, empty: &'static [u8]) -> Vec<u8> {
    if p.is_null() {
        empty.to_vec()
    } else {
        // SAFETY: a C string from libssh
        unsafe { CStr::from_ptr(p) }.to_bytes().to_vec()
    }
}

unsafe extern "C" fn on_libssh_log(priority: c_int, function: *const c_char, buffer: *const c_char, _data: *mut c_void) {
    let mut line = format!("libssh({}) ", priority).into_bytes();
    line.extend_from_slice(&text_or(function, b""));
    line.extend_from_slice(b": ");
    line.extend_from_slice(&text_or(buffer, b""));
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
pub extern "C" fn ssh_trace_setup() {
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
pub extern "C" fn ssh_trace_enabled() -> Gboolean {
    ON.load(Ordering::Acquire) as Gboolean
}

/// Append one line (no-op when off); ssh_trace() of the header formats it
///
/// # Safety
/// `text` NULL or a C string.
pub unsafe extern "C" fn ssh_trace_text(text: *const c_char) {
    if ON.load(Ordering::Acquire) && !text.is_null() {
        write_line(CStr::from_ptr(text).to_bytes());
    }
}

/// Append one line of bytes (no-op when off)
pub fn ssh_trace_bytes(text: &[u8]) {
    if ON.load(Ordering::Acquire) {
        write_line(glib_until_nul(text));
    }
}

fn glib_until_nul(text: &[u8]) -> &[u8] {
    &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]
}

/// Route libssh's own messages of the calling thread to the log
pub extern "C" fn ssh_trace_thread() {
    if !ON.load(Ordering::Acquire) {
        return;
    }
    // SAFETY: libssh keeps the callback and level per thread
    unsafe {
        ssh_set_log_callback(on_libssh_log);
        ssh_set_log_level(SSH_LOG_DEBUG);
    }
}

/// One line with the session's resolved options
///
/// # Safety
/// `session` NULL or a libssh session.
pub unsafe extern "C" fn ssh_trace_session(session: *mut c_void) {
    if !ON.load(Ordering::Acquire) || session.is_null() {
        return;
    }
    let (mut host, mut user, mut proxy) = (null_mut(), null_mut(), null_mut());
    let mut port: c_uint = 0;
    ssh_options_get(session, SSH_OPTIONS_HOST, &mut host);
    ssh_options_get(session, SSH_OPTIONS_USER, &mut user);
    ssh_options_get(session, SSH_OPTIONS_PROXYCOMMAND, &mut proxy);
    ssh_options_get_port(session, &mut port);
    let mut line = b"connect ".to_vec();
    line.extend_from_slice(&text_or(user, b"?"));
    line.push(b'@');
    line.extend_from_slice(&text_or(host, b"?"));
    line.extend_from_slice(format!(" port {} proxy=", port).as_bytes());
    line.extend_from_slice(&text_or(proxy, b"none"));
    line.extend_from_slice(b" (libssh ");
    line.extend_from_slice(&text_or(ssh_version(0), b"(null)"));
    line.push(b')');
    write_line(&line);
    ssh_string_free_char(host);
    ssh_string_free_char(user);
    ssh_string_free_char(proxy);
}

/// TRUE for the first 300 calls on *counter, then one in a thousand
///
/// # Safety
/// `counter` a valid guint, only used atomically.
pub unsafe extern "C" fn ssh_trace_sample(counter: *mut c_uint) -> Gboolean {
    if !ON.load(Ordering::Acquire) {
        return 0;
    }
    let n = AtomicU32::from_ptr(counter).fetch_add(1, Ordering::SeqCst).wrapping_add(1);
    (n <= 300 || n % 1000 == 0) as Gboolean
}
