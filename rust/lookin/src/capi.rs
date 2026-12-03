//! The C modules not ported yet that ported modules call, through their
//! header (a module ported later replaces its bindings here with a `use`)

/// src/preview/preview_doc.h
pub mod preview_doc {
    use std::ffi::{c_char, c_int, c_void};

    /// PreviewDoc (opaque)
    pub type PreviewDoc = c_void;

    // PreviewStyle
    pub const STYLE_DIM: c_int = 2;
    pub const STYLE_BOLD: c_int = 4;
    pub const STYLE_ERROR: c_int = 20;
    pub const STYLE_WARNING: c_int = 21;
    pub const STYLE_INFO: c_int = 22;

    extern "C" {
        pub fn preview_doc_offset(doc: *mut PreviewDoc) -> c_int;
        pub fn preview_doc_append_len(doc: *mut PreviewDoc, text: *const c_char, len: isize);
        pub fn preview_doc_add_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int);
        pub fn preview_cell_is_number(cell: *const c_char) -> crate::glib::Gboolean;
    }

    /// Appends bytes (valid UTF-8 or not: the document checks)
    ///
    /// # Safety
    /// `doc` is a PreviewDoc.
    pub unsafe fn append(doc: *mut PreviewDoc, text: &[u8]) {
        preview_doc_append_len(doc, text.as_ptr().cast(), text.len() as isize);
    }
}

/// src/core/vfs.h and src/core/vfs_watch.h
pub mod vfs {
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_void};

    extern "C" {
        pub fn vfs_is_remote(path: *const c_char) -> Gboolean;
        pub fn vfs_write(path: *const c_char, contents: *mut c_void, mode: u32, error: *mut *mut c_void) -> Gboolean;
        pub fn vfs_watch_stamp(path: *const c_char, exists: *mut Gboolean, size: *mut i64, mtime: *mut i64) -> Gboolean;
    }
}

/// src/tasks/task_def.h
pub mod task_def {
    use crate::glib::Gboolean;
    use std::ffi::c_char;

    /// TaskDef
    #[repr(C)]
    pub struct TaskDef {
        pub label: *mut c_char,
        pub detail: *mut c_char,
        pub argv: *mut *mut c_char,
        pub dir: *mut c_char,
        pub env: *mut *mut c_char,
        pub matcher: *mut c_char,
        pub shell: Gboolean,
        pub tex_root: *mut c_char,
    }

    extern "C" {
        pub fn task_def_new(label: *const c_char, argv: *const *const c_char, dir: *const c_char) -> *mut TaskDef;
        pub fn task_def_free(def: *mut TaskDef);
    }
}
