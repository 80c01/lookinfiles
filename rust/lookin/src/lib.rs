//! The modules of LookinFiles ported to Rust (docs/rust.md). Each keeps the C
//! interface of its header in src/ (same names, same types), so the C modules
//! that call it and its unit test in tests/ are unchanged.

pub mod glib;

/// Called by the program so that the library is linked: its functions are
/// reached from the C modules only.
pub fn link() {}
