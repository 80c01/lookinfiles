//! What the suites share (the Rust side of the old tests/*.h): the suite
//! type, C string helpers, the main loop, the display.

#![allow(dead_code)] // each suite uses a part

pub mod disk_tree;
pub mod app;
pub mod canvas_page_test;
pub mod dialog;
pub mod display;
pub mod editor;
pub mod editor_raw;
pub mod fake_volumes;
pub mod code_types;
pub mod diff_tab_spy;
pub mod diff_tab_spy_raw;
pub mod fake_lsp;
pub mod text;
#[cfg(have_vte)]
pub mod vte_terminal;
pub mod gif_writer;
pub mod garray;
pub mod gui;
#[cfg(have_vte)]
pub mod panels_app;
pub mod preview_doc;
pub mod preview_raw;
pub mod raw;
pub mod raw_slots;
pub mod md_out;
pub mod mode_state;
pub mod media_test_files;
pub mod terminal_spy;
pub mod runner;
pub mod widget_tree;
pub mod git_repo_fixture;
pub mod git_view;
pub mod game_tab;
pub mod ipynb_test_tab;
pub mod msg_builder;
pub mod ole_builder;
pub mod org_test_util;
pub mod sftp_test_server;
pub mod slide;
pub mod ssh_test_server;
pub mod tnef_builder;
pub mod utf8;
pub mod vim_typing;
pub mod zip_builder;

use std::ffi::{c_char, CStr, CString};
use std::time::{Duration, Instant};

/// A test suite: what an old tests/test_<module>.c was
pub struct Suite {
    /// The first part of the test paths (`/<name>/<case>`), unique
    pub name: &'static str,
    /// Needs a display (run under xvfb-run when there is none); each case
    /// starts with `if no_display() { return; }`
    pub display: bool,
    /// The cases, in order: (name, function)
    pub cases: &'static [(&'static str, fn())],
    /// Run before g_test_init() (what an old main() did first: the
    /// environment, a home of the test...)
    pub init: Option<fn()>,
    /// Run after the cases (an old main()'s cleanup)
    pub fini: Option<fn()>,
}

impl Suite {
    /// The defaults of the optional fields: `Suite { name, display, cases,
    /// ..Suite::BASE }`
    pub const BASE: Suite = Suite { name: "", display: false, cases: &[], init: None, fini: None };
}

/// A C string of s (panics on a NUL byte); keep it alive while its
/// pointer is used: `let p = cstr("a"); f(p.as_ptr())`
pub fn cstr(s: &str) -> CString {
    CString::new(s).expect("no NUL byte in a test string")
}

/// The text of a C string the callee keeps (NULL: None)
///
/// # Safety
/// p is NULL or a valid NUL-terminated string living as long as 'a
pub unsafe fn borrowed<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(p) }.to_str().expect("UTF-8"))
    }
}

/// The text of a string field of the application (None: unset)
pub fn text(b: &lookin::core::app_slots::Bytes) -> Option<String> {
    b.get().map(|v| String::from_utf8(v).expect("UTF-8"))
}

/// The text of a C string handed over (freed with g_free; NULL: None)
///
/// # Safety
/// p is NULL or a string from g_malloc the caller owns
pub unsafe fn owned(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(p) }.to_str().expect("UTF-8").to_string();
    unsafe { glib::ffi::g_free(p.cast()) };
    Some(s)
}

/// A NULL-terminated array of C strings (`const gchar* const*`), its
/// strings kept with it
pub struct CStrv {
    strings: Vec<CString>,
    ptrs: Vec<*const c_char>,
}

impl CStrv {
    pub fn new(items: &[&str]) -> Self {
        let strings: Vec<CString> = items.iter().map(|s| cstr(s)).collect();
        let mut ptrs: Vec<*const c_char> = strings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        CStrv { strings, ptrs }
    }
    pub fn as_ptr(&self) -> *const *const c_char {
        self.ptrs.as_ptr()
    }
    /// The pointer of item i (to compare a returned pointer with)
    pub fn item(&self, i: usize) -> *const c_char {
        self.ptrs[i]
    }
}

/// One iteration of the default main context (`g_main_context_iteration`)
pub fn iterate(may_block: bool) -> bool {
    glib::MainContext::default().iteration(may_block)
}

/// Iterate the main context (blocking) until done() holds
pub fn wait_until(mut done: impl FnMut() -> bool) {
    while !done() {
        iterate(true);
    }
}

/// Iterate the main context (without blocking) until done() holds or the
/// time is up; the last value of done()
pub fn wait_for(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    while !done() {
        if Instant::now() >= end {
            return done();
        }
        iterate(false);
    }
    true
}

/// wait_for() 10 seconds, resting while there is nothing to do
pub fn poll(mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    done()
}

/// Noon of a day, local time, in seconds since 1970
pub fn local_noon(y: i32, m: i32, d: i32) -> i64 {
    gtk4::glib::DateTime::from_local(y, m, d, 12, 0, 0.0).expect("a date").to_unix()
}

/// A new directory under the temporary one (`g_dir_make_tmp`), its path
pub fn tmp_dir(template: &str) -> std::path::PathBuf {
    let t = cstr(template);
    // SAFETY: a valid template; the result is a g_malloc'd path
    let p = unsafe { owned(glib::ffi::g_dir_make_tmp(t.as_ptr(), std::ptr::null_mut())) };
    p.expect("temporary directory").into()
}

/// `g_setenv(name, value, TRUE)`: GLib's own environment, read by C and Rust
/// alike (the suite runs in a process of its own)
pub fn setenv(name: &str, value: &str) {
    glib::setenv(name, value, true).expect("setenv");
}

/// `g_unsetenv(name)`
pub fn unsetenv(name: &str) {
    let n = cstr(name);
    // SAFETY: a valid string; the suite runs on one thread
    unsafe { glib::ffi::g_unsetenv(n.as_ptr()) };
}

/// `g_test_skip(msg)`: the case then returns
pub fn skip(msg: &str) {
    let m = cstr(msg);
    // SAFETY: a valid string, inside a GLib test
    unsafe { glib::ffi::g_test_skip(m.as_ptr()) };
}

/// The case fails, once it has gone on to its end
pub fn fail() {
    // SAFETY: inside a GLib test
    unsafe { glib::ffi::g_test_fail() };
}

/// The number format of the first locale of names installed, until the value
/// goes: None when there is none (a suite's cases run on one thread)
pub fn numeric_locale(names: &[&str]) -> Option<NumericLocale> {
    // SAFETY: setlocale on the suite's only thread; the saved name copied
    // before another call
    unsafe {
        let old = CStr::from_ptr(libc::setlocale(libc::LC_NUMERIC, std::ptr::null())).to_owned();
        let set = names.iter().any(|n| !libc::setlocale(libc::LC_NUMERIC, cstr(n).as_ptr()).is_null());
        set.then_some(NumericLocale(old))
    }
}

/// See `numeric_locale()`: the locale before it, set again when dropped
pub struct NumericLocale(CString);

impl Drop for NumericLocale {
    fn drop(&mut self) {
        // SAFETY: as in numeric_locale()
        unsafe { libc::setlocale(libc::LC_NUMERIC, self.0.as_ptr()) };
    }
}

/// A text buffer for a suite without a display: GTK need not be started
pub fn plain_buffer(text: &str) -> gtk4::TextBuffer {
    use gtk4::prelude::TextBufferExt;
    let buffer = glib::Object::new::<gtk4::TextBuffer>();
    buffer.set_text(text);
    buffer
}

/// The strings of a NULL-terminated array handed over (freed with
/// g_strfreev; NULL: empty)
///
/// # Safety
/// p is NULL or a `gchar**` from g_malloc the caller owns
pub unsafe fn strv(p: *mut *mut c_char) -> Vec<String> {
    let mut out = Vec::new();
    if p.is_null() {
        return out;
    }
    let mut i = 0;
    loop {
        // SAFETY: a NULL-terminated array
        let s = unsafe { *p.add(i) };
        if s.is_null() {
            break;
        }
        out.push(unsafe { CStr::from_ptr(s) }.to_str().expect("UTF-8").to_string());
        i += 1;
    }
    unsafe { glib::ffi::g_strfreev(p) };
    out
}

/// In the subprocess of trap_subprocess()
pub fn subprocess() -> bool {
    // SAFETY: no precondition
    unsafe { glib::ffi::g_test_subprocess() != 0 }
}

/// The current case run again in a subprocess (subprocess() is true there),
/// for the trap_assert() after it; seconds at most, 0 for no limit
pub fn trap_subprocess(seconds: u64) {
    // SAFETY: NULL for the current case
    unsafe { glib::ffi::g_test_trap_subprocess(std::ptr::null(), seconds * 1_000_000, glib::ffi::G_TEST_SUBPROCESS_DEFAULT) };
}

// What trap_assert() checks (gtestutils.h: the g_test_trap_assert_*() macros)
pub const TRAP_PASSED: u64 = 0;
pub const TRAP_FAILED: u64 = 1;
pub const TRAP_STDOUT: u64 = 2;
pub const TRAP_STDOUT_UNMATCHED: u64 = 3;
pub const TRAP_STDERR: u64 = 4;

/// The last subprocess ended as what says, or its output matches pattern
#[track_caller]
pub fn trap_assert(what: u64, pattern: Option<&str>) {
    let at = std::panic::Location::caller();
    let (file, pattern) = (cstr(at.file()), pattern.map(cstr));
    let pattern = pattern.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
    // SAFETY: C strings, NULL for no pattern
    unsafe { glib::ffi::g_test_trap_assertions(std::ptr::null(), file.as_ptr(), at.line() as i32, c"".as_ptr(), what, pattern) };
}

/// `g_test_expect_message(domain, level, pattern)`: the next message logged
/// matching it is expected (not fatal), checked by
/// `assert_expected_messages()`
pub fn expect_message(domain: Option<&str>, level: glib::ffi::GLogLevelFlags, pattern: &str) {
    let (d, p) = (domain.map(cstr), cstr(pattern));
    // SAFETY: valid strings (GLib copies them), inside a GLib test
    unsafe { glib::ffi::g_test_expect_message(d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()), level, p.as_ptr()) };
}

/// `g_test_assert_expected_messages()`: every expected message came
#[track_caller]
pub fn assert_expected_messages() {
    let at = std::panic::Location::caller();
    let file = cstr(at.file());
    // SAFETY: valid strings, inside a GLib test
    unsafe {
        glib::ffi::g_test_assert_expected_messages_internal(std::ptr::null(), file.as_ptr(), at.line() as i32, c"".as_ptr())
    };
}

/// The strings of a NULL-terminated vector handed over (freed with
/// g_strfreev; NULL: None)
///
/// # Safety
/// v is NULL or a vector of g_malloc'd UTF-8 strings the caller owns
pub unsafe fn owned_strv(v: *mut *mut c_char) -> Option<Vec<String>> {
    if v.is_null() {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let p = unsafe { *v.add(i) };
        if p.is_null() {
            break;
        }
        out.push(unsafe { CStr::from_ptr(p) }.to_str().expect("UTF-8").to_string());
        i += 1;
    }
    unsafe { glib::ffi::g_strfreev(v) };
    Some(out)
}

/// A named pipe made at path
pub fn make_pipe(path: impl AsRef<std::path::Path>) {
    let path = cstr(path.as_ref().to_str().expect("UTF-8"));
    // SAFETY: a C string
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
}

/// The pipe at path has a reader (a write end opens, closed at once)
pub fn pipe_opened(path: impl AsRef<std::path::Path>) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(path).is_ok()
}

/// `g_file_set_contents(path, text)` (a new file put in place, as the C
/// tests wrote their files), asserted
pub fn set_contents(path: impl AsRef<std::path::Path>, text: &str) {
    glib::file_set_contents(path.as_ref(), text.as_bytes()).expect("g_file_set_contents");
}

/// The modification time of a file or folder of a test, in seconds since 1970
pub fn set_mtime(path: impl AsRef<std::path::Path>, secs: u64) {
    let time = std::time::UNIX_EPOCH + Duration::from_secs(secs);
    // (a folder opens for reading only)
    let folder = path.as_ref().is_dir();
    std::fs::File::options().read(folder).append(!folder).open(path).and_then(|f| f.set_modified(time)).unwrap();
}
