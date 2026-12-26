//! For the suites of the views of the Git tab (display suites): small
//! repositories made with the git program in a temporary folder (fixed
//! identity and dates; the case skipped without git), the main loop run
//! until a condition holds, the widgets and labels of a view looked up
//! (the old tests/git_view_test.h).

use super::gui;
use gtk4::prelude::*;
use gtk4::Widget;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub use super::app::spin;

thread_local! {
    static TMP: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static CLOCK: Cell<i64> = const { Cell::new(1700000000) };
}

/// The temporary folder of the repositories (made by the first repo())
pub fn tmp() -> PathBuf {
    TMP.with_borrow_mut(|t| t.get_or_insert_with(|| super::tmp_dir("git-view-XXXXXX")).clone())
}

/// true (and the case skipped) without git
pub fn no_git() -> bool {
    let none = glib::find_program_in_path("git").is_none();
    if none {
        super::skip("no git program");
    }
    none
}

/// git with args in dir: its output, or None
pub fn git_out(dir: &Path, args: &[&str]) -> Option<String> {
    let clock = CLOCK.get() + 86400;
    CLOCK.set(clock);
    let date = format!("{clock} +0000");
    let out = Command::new("git")
        .args(["-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Ann Lee")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann Lee")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// git with args in dir, its output dropped (GV_GIT)
pub fn git(dir: &Path, args: &[&str]) {
    let _ = git_out(dir, args);
}

/// Write text to rel in root (folders made)
pub fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

/// A new repository name in the temporary folder, with its identity set;
/// its path
pub fn repo(name: &str) -> PathBuf {
    let root = tmp().join(name);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.name", "Ann Lee"]);
    git(&root, &["config", "user.email", "ann@example.com"]);
    root
}

/// Write rel and commit it with message
pub fn commit(root: &Path, rel: &str, text: &str, message: &str) {
    write(root, rel, text);
    git(root, &["add", "--", rel]);
    git(root, &["commit", "-q", "-m", message]);
}

/// The text of every visible label under w, each followed by "|", after a
/// first "|"
pub fn labels(w: impl AsRef<Widget>) -> String {
    fn add(w: &Widget, s: &mut String) {
        if !w.get_visible() {
            return;
        }
        if let Some(label) = w.downcast_ref::<gtk4::Label>() {
            s.push_str(&label.text());
            s.push('|');
        }
        gui::children(w).iter().for_each(|c| add(c, s));
    }
    let mut s = String::from("|");
    add(w.as_ref(), &mut s);
    s
}

/// The main loop run until the labels under w hold text (5 s at most):
/// whether they do
pub fn wait_label(w: impl AsRef<Widget>, text: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let all = labels(&w);
        let found = all.contains(text);
        if !found && Instant::now() >= end && std::env::var_os("GV_SHOW").is_some() {
            eprintln!("labels: {all}");
        }
        if found {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        if !super::iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

pub fn has_label(w: impl AsRef<Widget>, text: &str) -> bool {
    let all = labels(w);
    let found = all.contains(text);
    if !found && std::env::var_os("GV_SHOW").is_some() {
        eprintln!("labels: {all}");
    }
    found
}

/// The temporary folder removed
pub fn done() {
    if let Some(t) = TMP.take() {
        let _ = std::fs::remove_dir_all(t);
    }
}
