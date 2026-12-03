//! The few GLib functions the ported modules need (the program and the tests
//! link GLib already): memory handed to C is allocated by GLib, so that C
//! frees it with g_free().

use std::ffi::{c_char, c_void};

pub type Gboolean = i32;
pub const TRUE: Gboolean = 1;
pub const FALSE: Gboolean = 0;

extern "C" {
    pub fn g_malloc(n: usize) -> *mut c_void;
    pub fn g_malloc0(n: usize) -> *mut c_void;
    pub fn g_free(p: *mut c_void);
}

/// A copy of `s` for C (NUL-terminated, freed with g_free)
pub fn strdup(s: &[u8]) -> *mut c_char {
    // SAFETY: g_malloc never returns NULL (it aborts), and the copy stays
    // within the s.len() + 1 bytes allocated
    unsafe {
        let p = g_malloc(s.len() + 1) as *mut u8;
        std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
        *p.add(s.len()) = 0;
        p as *mut c_char
    }
}

/// The bytes of a C string (without its NUL), or None for NULL
///
/// # Safety
/// `p` is NULL or a NUL-terminated string that outlives the result.
pub unsafe fn cstr<'a>(p: *const c_char) -> Option<&'a [u8]> {
    if p.is_null() {
        None
    } else {
        Some(std::ffi::CStr::from_ptr(p).to_bytes())
    }
}

/// GDateTime (opaque)
#[repr(C)]
pub struct GDateTime {
    _private: [u8; 0],
}

extern "C" {
    pub fn g_date_time_new_from_unix_local(t: i64) -> *mut GDateTime;
    pub fn g_date_time_new_local(y: i32, m: i32, d: i32, h: i32, min: i32, s: f64) -> *mut GDateTime;
    pub fn g_date_time_add_days(dt: *mut GDateTime, days: i32) -> *mut GDateTime;
    pub fn g_date_time_get_ymd(dt: *mut GDateTime, y: *mut i32, m: *mut i32, d: *mut i32);
    pub fn g_date_time_to_unix(dt: *mut GDateTime) -> i64;
    pub fn g_date_time_unref(dt: *mut GDateTime);
}

/// A GDateTime owned by Rust: unreferenced when dropped
pub struct DateTime(*mut GDateTime);

impl DateTime {
    /// The local time of t (Unix seconds), None out of range
    pub fn from_unix_local(t: i64) -> Option<DateTime> {
        // SAFETY: GLib returns a new reference or NULL
        let p = unsafe { g_date_time_new_from_unix_local(t) };
        (!p.is_null()).then_some(DateTime(p))
    }

    /// Local midnight... or any local time; None when it does not exist
    pub fn new_local(y: i32, m: i32, d: i32, h: i32, min: i32, s: f64) -> Option<DateTime> {
        // SAFETY: as above
        let p = unsafe { g_date_time_new_local(y, m, d, h, min, s) };
        (!p.is_null()).then_some(DateTime(p))
    }

    pub fn add_days(&self, days: i32) -> Option<DateTime> {
        // SAFETY: self.0 is a valid GDateTime
        let p = unsafe { g_date_time_add_days(self.0, days) };
        (!p.is_null()).then_some(DateTime(p))
    }

    pub fn ymd(&self) -> (i32, i32, i32) {
        let (mut y, mut m, mut d) = (0, 0, 0);
        // SAFETY: self.0 is valid, the pointers are to locals
        unsafe { g_date_time_get_ymd(self.0, &mut y, &mut m, &mut d) };
        (y, m, d)
    }

    pub fn to_unix(&self) -> i64 {
        // SAFETY: self.0 is valid
        unsafe { g_date_time_to_unix(self.0) }
    }
}

impl Drop for DateTime {
    fn drop(&mut self) {
        // SAFETY: we own one reference
        unsafe { g_date_time_unref(self.0) }
    }
}

/// A path from GLib's file name encoding (bytes on Unix, UTF-8 on Windows)
pub fn path_from_bytes(b: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        std::path::PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b))
    }
    #[cfg(not(unix))]
    {
        std::path::PathBuf::from(String::from_utf8_lossy(b).into_owned())
    }
}

/// The bytes of a path in GLib's file name encoding
pub fn path_bytes(p: &std::path::Path) -> std::borrow::Cow<'_, [u8]> {
    #[cfg(unix)]
    {
        std::borrow::Cow::Borrowed(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::as_bytes(p.as_os_str()))
    }
    #[cfg(not(unix))]
    {
        std::borrow::Cow::Owned(p.to_string_lossy().into_owned().into_bytes())
    }
}
