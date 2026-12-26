//! The unit tests of the modules (docs/testing.md): one binary, its own
//! runner (no libtest), GLib's test framework inside.
//!
//! A suite is a file `tests/unit/<dir>/<module>.rs` (the `<dir>` of its
//! module under `src/`) defining `pub const SUITE: Suite`: its name (the
//! first part of its test paths, `/<name>/<case>`), whether it needs a
//! display, and its cases. build.rs finds the files: nothing to register.
//!
//! Run without arguments (`cargo test`, `make test`), the binary runs every
//! suite, in parallel, each in a process of its own started from the root of
//! the repository (paths such as `tests/fixtures/...` work as they are);
//! the suites that need a display run under `xvfb-run` when there is none.
//! Arguments are suite names to run only those (`make test T="a b"`).
//!
//! In its process a suite runs as a GLib test program did: `g_test_init()`
//! (warnings and criticals fatal), one GLib test per case, in order, on the
//! main thread (GTK), so `g_test_skip()`, `g_test_expect_message()` and
//! `g_test_trap_subprocess()` work as in C. A failing assertion (a panic)
//! ends the process: its suite fails.

// ..Suite::BASE is written whether or not the other fields are all there; a
// case sets the fields it is about after the default ones
#![allow(clippy::needless_update, clippy::field_reassign_with_default)]

mod support;

include!(concat!(env!("OUT_DIR"), "/unit_suites.rs"));

fn main() -> std::process::ExitCode {
    support::runner::main(SUITES)
}
