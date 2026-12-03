//! The C modules not ported yet that ported modules call, through their
//! header (a module ported later replaces its bindings here with a `use`)

/// src/preview/preview_doc.h
pub mod preview_doc {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    /// PreviewDoc (opaque)
    pub type PreviewDoc = c_void;
    /// PREVIEW_FOLD_MARK_OPEN, PREVIEW_FOLD_MARK_CLOSED
    pub const FOLD_MARK_OPEN: &str = "\u{25be}";
    pub const FOLD_MARK_CLOSED: &str = "\u{25b8}";
    /// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN
    pub const FOLD_AUTO: c_int = 0;
    pub const FOLD_OPEN: c_int = c_int::MAX;

    /// PreviewTable (opaque)
    pub type PreviewTable = c_void;

    /// PreviewFold
    #[repr(C)]
    pub struct PreviewFold {
        pub level: c_int,
        pub toggled: *mut crate::glib::GHashTable,
    }

    // PreviewStyle
    pub const STYLE_PLAIN: c_int = 0;
    pub const STYLE_TITLE: c_int = 1;
    pub const STYLE_DIM: c_int = 2;
    pub const STYLE_BOLD: c_int = 4;
    pub const STYLE_KEY: c_int = 11;
    pub const STYLE_COMMENT: c_int = 15;
    pub const STYLE_ADDED: c_int = 16;
    pub const STYLE_REMOVED: c_int = 17;
    pub const STYLE_HUNK: c_int = 18;
    pub const STYLE_FILE: c_int = 19;
    pub const STYLE_ERROR: c_int = 20;
    pub const STYLE_WARNING: c_int = 21;
    pub const STYLE_INFO: c_int = 22;
    pub const STYLE_SUCCESS: c_int = 23;
    pub const STYLE_OUTLINE1: c_int = 42;

    extern "C" {
        pub fn preview_doc_offset(doc: *mut PreviewDoc) -> c_int;
        pub fn preview_doc_append_len(doc: *mut PreviewDoc, text: *const c_char, len: isize);
        pub fn preview_doc_add_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int);
        pub fn preview_cell_is_number(cell: *const c_char) -> crate::glib::Gboolean;
        pub fn preview_doc_field(doc: *mut PreviewDoc, label: *const c_char, value: *const c_char);
        pub fn preview_doc_note(doc: *mut PreviewDoc, text: *const c_char);
        pub fn preview_doc_add_table(doc: *mut PreviewDoc, table: *const PreviewTable);
        pub fn preview_table_new(n_cols: c_uint) -> *mut PreviewTable;
        pub fn preview_table_free(table: *mut PreviewTable);
        pub fn preview_table_set_header(table: *mut PreviewTable, cells: *const *const c_char);
        pub fn preview_table_add_row(table: *mut PreviewTable, cells: *const *const c_char, n_cells: c_uint);
        pub fn preview_table_set_max_cell_width(table: *mut PreviewTable, width: c_uint);
        pub fn preview_doc_add_fold(doc: *mut PreviewDoc, start: c_int, end: c_int, id: *const c_char, folded: crate::glib::Gboolean);
        pub fn preview_doc_add_path(doc: *mut PreviewDoc, start: c_int, path: *const c_char);
        pub fn preview_doc_append(doc: *mut PreviewDoc, style: c_int, text: *const c_char);
        pub fn preview_text_width(text: *const c_char) -> c_uint;
        pub fn preview_fold_is_folded(fold: *const PreviewFold, id: *const c_char, depth: c_int, level: c_int) -> crate::glib::Gboolean;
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

/// src/core/disk_volumes.h
pub mod disk_volumes {
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_int, c_void};

    // DiskVolumeKind
    pub const SYSTEM: c_int = 0;
    pub const FIXED: c_int = 1;
    pub const REMOVABLE: c_int = 2;
    pub const OPTICAL: c_int = 3;
    pub const NETWORK: c_int = 4;

    /// DiskVolume
    #[repr(C)]
    pub struct DiskVolume {
        pub id: *mut c_char,
        pub name: *mut c_char,
        pub path: *mut c_char,
        pub device: *mut c_char,
        pub kind: c_int,
        pub can_mount: Gboolean,
        pub can_unmount: Gboolean,
        pub can_eject: Gboolean,
        pub mount: *mut c_void,
        pub volume: *mut c_void,
    }

    extern "C" {
        pub fn disk_volume_compare(a: *const DiskVolume, b: *const DiskVolume) -> c_int;
    }
}

/// src/code/code_symbol.h
pub mod code_symbol {
    use std::ffi::c_int;

    // CodeLang
    pub const LANG_C: c_int = 1;
    pub const LANG_CPP: c_int = 2;
    pub const LANG_JAVA: c_int = 3;
    pub const LANG_CSHARP: c_int = 4;
    pub const LANG_PYTHON: c_int = 5;
    pub const LANG_SHELL: c_int = 6;
    pub const LANG_JS: c_int = 7;
    pub const LANG_GO: c_int = 8;
    pub const LANG_RUST: c_int = 9;
    pub const LANG_LUA: c_int = 10;
    pub const LANG_RUBY: c_int = 11;
    pub const LANG_OBJC: c_int = 13;
    pub const LANG_PHP: c_int = 14;
    pub const LANG_PERL: c_int = 15;
    pub const LANG_KOTLIN: c_int = 16;
    pub const LANG_SWIFT: c_int = 17;
    pub const LANG_SCALA: c_int = 18;
    pub const LANG_DART: c_int = 19;
    pub const LANG_HASKELL: c_int = 20;
    pub const LANG_ELIXIR: c_int = 21;
    pub const LANG_ERLANG: c_int = 22;
    pub const LANG_LATEX: c_int = 26;

    extern "C" {
        pub fn code_lang_family(lang: c_int) -> c_int;
    }
}

/// src/workspace/layout_store.h
pub mod layout_store {
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_void};

    /// SavedLayout (opaque here)
    #[repr(C)]
    pub struct SavedLayout {
        _private: [u8; 0],
    }

    extern "C" {
        pub fn saved_layout_free(layout: *mut c_void);
        pub fn saved_layout_read(kf: *mut c_void, group: *const c_char, name: *const c_char) -> *mut SavedLayout;
        pub fn saved_layout_write(kf: *mut c_void, group: *const c_char, layout: *const SavedLayout, named: Gboolean);
    }
}
