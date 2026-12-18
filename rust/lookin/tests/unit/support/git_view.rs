//! For the suites of the views of the Git tab (display suites): small
//! repositories made with the git program in a temporary folder (fixed
//! identity and dates; the case skipped without git), the main loop run
//! until a condition holds, the widgets and labels of a view looked up
//! (the old tests/git_view_test.h).

use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use std::cell::{Cell, RefCell};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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

/// The main loop run for ms
pub fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !super::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType, n: &mut i32) -> *mut GtkWidget {
    // SAFETY: w is a live widget
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) != 0 {
            if *n == 0 {
                return w;
            }
            *n -= 1;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = find(c, t, n);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    std::ptr::null_mut()
}

/// The n-th widget of type t under w (depth first, w included), or NULL
pub fn nth(w: *mut GtkWidget, t: glib::ffi::GType, n: i32) -> *mut GtkWidget {
    let mut n = n;
    find(w, t, &mut n)
}

fn labels_in(w: *mut GtkWidget, s: &mut String) {
    // SAFETY: w is a live widget
    unsafe {
        if g::gtk_widget_get_visible(w) == 0 {
            return;
        }
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0 {
            s.push_str(&CStr::from_ptr(g::gtk_label_get_text(w.cast())).to_string_lossy());
            s.push('|');
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            labels_in(c, s);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

/// The text of every visible label under w, each followed by "|", after a
/// first "|"
pub fn labels(w: *mut GtkWidget) -> String {
    let mut s = String::from("|");
    labels_in(w, &mut s);
    s
}

/// The main loop run until the labels under w hold text (5 s at most):
/// whether they do
pub fn wait_label(w: *mut GtkWidget, text: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let all = labels(w);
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

pub fn has_label(w: *mut GtkWidget, text: &str) -> bool {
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
