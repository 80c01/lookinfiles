//! Reading the GLib arrays and string vectors the modules return.

use glib::ffi::{GArray, GPtrArray};
use std::ffi::{c_char, CStr};

/// The items of a GArray of T
///
/// # Safety
/// a is a live GArray of T, kept while the slice is used
pub unsafe fn items<'a, T>(a: *const GArray) -> &'a [T] {
    let a = unsafe { &*a };
    if a.len == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(a.data as *const T, a.len as usize) }
}

/// The length of a GPtrArray
///
/// # Safety
/// a is a live GPtrArray
pub unsafe fn ptr_len(a: *const GPtrArray) -> usize {
    unsafe { (*a).len as usize }
}

/// Item i of a GPtrArray of T (panics past its end)
///
/// # Safety
/// a is a live GPtrArray of T*, kept while the reference is used
pub unsafe fn ptr_item<'a, T>(a: *const GPtrArray, i: usize) -> &'a T {
    unsafe {
        assert!(i < ptr_len(a), "item {i} of a GPtrArray of {}", ptr_len(a));
        &*(*(*a).pdata.add(i) as *const T)
    }
}

/// Item i of a GPtrArray of strings
///
/// # Safety
/// a is a live GPtrArray of C strings, kept while the text is used
pub unsafe fn ptr_str<'a>(a: *const GPtrArray, i: usize) -> &'a str {
    unsafe {
        assert!(i < ptr_len(a), "item {i} of a GPtrArray of {}", ptr_len(a));
        CStr::from_ptr(*(*a).pdata.add(i) as *const c_char).to_str().expect("UTF-8")
    }
}

/// The strings of a NULL-terminated vector, freed with g_strfreev
///
/// # Safety
/// v is a GStrv handed over
pub unsafe fn strv(v: *mut *mut c_char) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut p = v;
        while !(*p).is_null() {
            out.push(CStr::from_ptr(*p).to_str().expect("UTF-8").to_string());
            p = p.add(1);
        }
        glib::ffi::g_strfreev(v);
    }
    out
}
