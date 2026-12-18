//! SavedLayout as C sees it (src/workspace/layout_store.h): the Rust
//! struct keeps its fields to its crate, the suites read and set them
//! through this mirror of the same repr(C) layout.

use lookin::workspace::layout_store::SavedLayout;
use std::ffi::{c_char, c_int};

/// SavedLayout's fields (layout_store.h)
#[repr(C)]
pub struct Layout {
    pub name: *mut c_char,
    pub files_vis: c_int,
    pub preview_vis: c_int,
    pub term_vis: c_int,
    pub editor_dedicated: c_int,
    pub editor_left: c_int,
    pub stacked: c_int,
    pub main_frac: f64,
    pub right_frac: f64,
    pub editor_frac: f64,
    pub terminals: *mut c_char,
    pub editor_splits: *mut c_char,
    pub tool_tabs: *mut c_char,
    pub tagbars: c_int,
    pub editor_tagbar: c_int,
    pub preview_tagbar: c_int,
    pub tagbar_width: c_int,
    pub editor_tagbar_as_is: c_int,
}

/// The fields of a SavedLayout
///
/// # Safety
/// l is a live SavedLayout, not used through another reference meanwhile
pub unsafe fn fields<'a>(l: *mut SavedLayout) -> &'a mut Layout {
    unsafe { &mut *(l as *mut Layout) }
}

/// A string field replaced by a copy of s (the old one freed)
///
/// # Safety
/// field holds NULL or a g_malloc'd string
pub unsafe fn set_str(field: &mut *mut c_char, s: &str) {
    let c = super::cstr(s);
    unsafe {
        glib::ffi::g_free((*field).cast());
        *field = glib::ffi::g_strdup(c.as_ptr());
    }
}
