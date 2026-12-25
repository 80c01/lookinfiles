//! path_copy: whether a path has a git relative form, each form copied to
//! the clipboard with its notice, nothing copied for no app, no path, an
//! empty one or a file outside any repository. Needs a display: skipped
//! without one.

use crate::support::app::{app_new, new_window};
use crate::support::display::no_display;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::Window;
use lookin::core::app_events::notice_get;
use lookin::core::app_types::App;
use lookin::core::path_copy::{self, PATH_COPY_ABSOLUTE, PATH_COPY_NAME, PATH_COPY_RELATIVE};

pub const SUITE: Suite =
    Suite { name: "path_copy", display: true, cases: &[("copy", copy)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
}

fn clipboard_text(win: &Window) -> Option<String> {
    win.clipboard().content()?.value(glib::Type::STRING).ok()?.get().ok()
}

#[track_caller]
fn check(app: App, win: &Window, text: Option<&str>, serial: u32) {
    assert_eq!(clipboard_text(win).as_deref(), text);
    let want = text.map(|t| format!("Copied “{t}”").into_bytes());
    assert_eq!(notice_get(app), (want, false, serial));
}

fn has_relative(path: Option<&str>) -> bool {
    path_copy::has_relative(path.unwrap_or_default().as_bytes())
}

fn copy_path(app: App, path: Option<&str>, kind: i32) {
    path_copy::copy_path(app, path.unwrap_or_default().as_bytes(), kind);
}

fn copy() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("path-copy-XXXXXX");
    let git = dir.join("repo").join(".git");
    let sub = dir.join("repo").join("src");
    let file = sub.join("main.c");
    let out = dir.join("out.txt");
    std::fs::create_dir_all(&git).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(&file, "x").unwrap();
    std::fs::write(&out, "x").unwrap();
    let (file, sub, out) = (file.to_str().unwrap(), sub.to_str().unwrap(), out.to_str().unwrap());

    assert!(has_relative(Some(file)));
    assert!(has_relative(Some(sub)));
    assert!(!has_relative(Some(out)));
    assert!(!has_relative(None));
    assert!(!has_relative(Some("rel/main.c")));

    let app = app_new();
    let win = &new_window(app);
    check(app, win, None, 0);
    copy_path(app, Some(file), PATH_COPY_NAME);
    check(app, win, Some("main.c"), 1);
    copy_path(app, Some(file), PATH_COPY_RELATIVE);
    check(app, win, Some("src/main.c"), 2);
    copy_path(app, Some(file), PATH_COPY_ABSOLUTE);
    check(app, win, Some(file), 3);
    // Nothing: outside a repository, no path, an empty one
    copy_path(app, Some(out), PATH_COPY_RELATIVE);
    copy_path(app, None, PATH_COPY_NAME);
    copy_path(app, Some(""), PATH_COPY_NAME);
    check(app, win, Some(file), 3);
    // The root of the repository: "."
    let repo = dir.join("repo");
    copy_path(app, repo.to_str(), PATH_COPY_RELATIVE);
    check(app, win, Some("."), 4);
    copy_path(app, repo.to_str(), PATH_COPY_NAME);
    check(app, win, Some("repo"), 5);

    win.destroy();
    std::fs::remove_dir_all(&dir).unwrap();
}
