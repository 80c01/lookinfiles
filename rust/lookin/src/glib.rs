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
