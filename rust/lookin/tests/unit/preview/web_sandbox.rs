//! web_sandbox: what a stand-in of bwrap answers.

use crate::support::{setenv, tmp_dir, unsetenv, Suite};
use lookin::preview::web_sandbox::refusal;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "web_sandbox",
    display: false,
    cases: &[("allowed", allowed), ("refused", refused), ("not_tried", not_tried)],
    init: Some(init),
    ..Suite::BASE
};

const NO_SANDBOX: &str = "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS";

fn init() {
    unsetenv(NO_SANDBOX);
}

/// A bwrap that runs the shell lines body
fn stand_in(dir: &Path, body: &str) -> PathBuf {
    let file = dir.join("bwrap");
    std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

fn allowed() {
    let dir = tmp_dir("test-web-sandbox-XXXXXX");
    // The options, then the program run in the sandbox
    let bwrap = stand_in(&dir, "for last; do :; done; [ \"$1\" = --die-with-parent ] && [ \"$last\" = true ]");
    assert_eq!(refusal(&bwrap), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn refused() {
    let dir = tmp_dir("test-web-sandbox-XXXXXX");
    let bwrap = stand_in(&dir, "echo 'bwrap: No permissions' >&2; exit 1");
    assert_eq!(refusal(&bwrap).as_deref(), Some("bwrap: No permissions"));
    // Nothing said: how it ended
    let bwrap = stand_in(&dir, "exit 3");
    assert!(refusal(&bwrap).unwrap().ends_with("bwrap: exit status: 3"));
    // WebKit told to do without its sandbox: not tried
    setenv(NO_SANDBOX, "1");
    assert_eq!(refusal(&bwrap), None);
    unsetenv(NO_SANDBOX);
    let _ = std::fs::remove_dir_all(&dir);
}

fn not_tried() {
    assert_eq!(refusal(Path::new("/not/there/bwrap")), None);
}
