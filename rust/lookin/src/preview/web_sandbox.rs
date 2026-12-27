//! Whether WebKitGTK can start its sandbox (preview/web_sandbox.rs). It runs
//! its processes under bwrap, which needs the user namespaces: some systems
//! and most containers refuse them, and WebKit then ends the whole program.
//! Tried here first, with the options WebKit gives.

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::{Command, Stdio};

/// The program WebKit is built to run, on every distribution
pub const BWRAP: &str = "/usr/bin/bwrap";

/// WebKit does not run bwrap itself here: in a Flatpak (its portal starts
/// the processes), or told not to
fn not_used() -> bool {
    Path::new("/.flatpak-info").exists() || std::env::var_os("WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS").is_some()
}

/// Why bwrap cannot make a sandbox (what it says); None when it can, or
/// when there is none to try
pub fn refusal(bwrap: &Path) -> Option<String> {
    if not_used() {
        return None;
    }
    let out = Command::new(bwrap)
        .args(["--die-with-parent", "--unshare-pid", "--unshare-uts", "--ro-bind", "/", "/"])
        .args(["--dev", "/dev", "--proc", "/proc", "true"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        return None;
    }
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Some(if said.is_empty() { format!("{}: {}", bwrap.display(), out.status) } else { said })
}
