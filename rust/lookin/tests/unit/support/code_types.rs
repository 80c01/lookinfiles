//! The C structures of src/code/*.h whose Rust fields are crate-private,
//! mirrored to read what the modules return (same layout, #[repr(C)]), and
//! the constants of the headers the suites name.

use lookin::code::code_tags::CodeTagsIndex;
use std::ffi::{c_char, c_int, c_uint};

// CodeLang (src/code/code_symbol.h)
pub const CODE_LANG_NONE: c_int = 0;
pub const CODE_LANG_C: c_int = 1;
pub const CODE_LANG_CPP: c_int = 2;
pub const CODE_LANG_JAVA: c_int = 3;
pub const CODE_LANG_CSHARP: c_int = 4;
pub const CODE_LANG_PYTHON: c_int = 5;
pub const CODE_LANG_SHELL: c_int = 6;
pub const CODE_LANG_JS: c_int = 7;
pub const CODE_LANG_GO: c_int = 8;
pub const CODE_LANG_RUST: c_int = 9;
pub const CODE_LANG_LUA: c_int = 10;
pub const CODE_LANG_RUBY: c_int = 11;
pub const CODE_LANG_MAKE: c_int = 12;
pub const CODE_LANG_LATEX: c_int = 26;

// CodeSymbolKind (src/code/code_symbol.h)
pub const CODE_SYM_FUNCTION: c_int = 0;
pub const CODE_SYM_METHOD: c_int = 1;
pub const CODE_SYM_MACRO: c_int = 2;
pub const CODE_SYM_TYPE: c_int = 3;
pub const CODE_SYM_CLASS: c_int = 4;
pub const CODE_SYM_VARIABLE: c_int = 5;
pub const CODE_SYM_CONSTANT: c_int = 6;
pub const CODE_SYM_FIELD: c_int = 7;
pub const CODE_SYM_MODULE: c_int = 8;
pub const CODE_SYM_TARGET: c_int = 9;
pub const CODE_SYM_LABEL: c_int = 10;
pub const CODE_SYM_REFERENCE: c_int = 11;
pub const CODE_SYM_N_KINDS: usize = 12;
/// CODE_SYM_KINDS_ALL
pub const CODE_SYM_KINDS_ALL: c_uint = 0;

/// CODE_SYM_KIND_BIT(kind)
pub const fn kind_bit(kind: c_int) -> c_uint {
    1 << kind
}

/// CodeSymbol (src/code/code_symbol.h)
#[repr(C)]
pub struct CodeSymbol {
    pub name: *mut c_char,
    pub kind: c_int,
    pub declaration: c_int,
    pub line: c_int,
    pub column: c_int,
    pub text: *mut c_char,
    pub signature: *mut c_char,
}

/// CodeMatch (src/code/code_index.h)
#[repr(C)]
pub struct CodeMatch {
    pub path: *mut c_char,
    pub symbol: *mut CodeSymbol,
}

/// CodeQuery (src/code/code_index.h)
#[repr(C)]
pub struct CodeQuery {
    pub name: *const c_char,
    pub lang: c_int,
    pub declaration: c_int,
    pub origin_path: *const c_char,
    pub texts: *mut glib::ffi::GHashTable,
    pub tags: *mut CodeTagsIndex,
}

/// CodeTagsHit (src/code/code_tags.h)
#[repr(C)]
pub struct CodeTagsHit {
    pub path: *mut c_char,
    pub symbol: *mut CodeSymbol,
}
