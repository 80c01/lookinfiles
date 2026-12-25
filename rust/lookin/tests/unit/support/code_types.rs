//! The C structures of src/code/*.h whose Rust fields are crate-private,
//! mirrored to read what the modules return (same layout, #[repr(C)]), and
//! the constants of the headers the suites name.

use lookin::code::code_symbol::SymbolKind;
use std::ffi::c_uint;

pub const CODE_SYM_N_KINDS: usize = 12;
/// CODE_SYM_KINDS_ALL
pub const CODE_SYM_KINDS_ALL: c_uint = 0;

/// CODE_SYM_KIND_BIT(kind)
pub const fn kind_bit(kind: SymbolKind) -> c_uint {
    1 << kind as u32
}

pub use lookin::code::code_symbol::CodeSymbol;
