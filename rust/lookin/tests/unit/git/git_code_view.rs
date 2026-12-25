//! git_code_view: the files of HEAD counted on a worker thread when the
//! section is on screen (summary, table header and rows, the bar and its
//! tooltips), an empty repository, a folder that is no repository, nothing
//! read while hidden, a reload after a commit. Needs a display
//! and git.

use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::gui::{keyboard_tooltip_at, nth, tooltip_at, window};
use crate::support::Suite;
use gtk4::prelude::*;
use lookin::git::git_code_view::*;

pub const SUITE: Suite =
    Suite { name: "git_code_view", display: true, cases: &[("view", view), ("many", many)], ..Suite::BASE };

fn bar_tip(bar: &gtk4::DrawingArea, x: i32) -> bool {
    tooltip_at(bar, x, 6)
}

fn set_root(v: &GitCodeView, root: Option<&std::path::Path>, reload: bool) {
    git_code_view_set_root(v, root.map(|r| r.to_str().unwrap().as_bytes()), reload);
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.c", "int a;\n\nint b;\n", "C");
    gv::commit(&root, "b.py", "x = 1\ny = 2\n", "Python");
    let empty = gv::repo("empty");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    let v = git_code_view_new();
    let w = &git_code_view_widget(&v);
    w.set_size_request(500, -1);
    let holder = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    holder.append(w);
    let win = window(holder);
    set_root(&v, Some(&root), false);
    assert!(gv::wait_label(w, " at HEAD"));
    assert!(gv::has_label(w, "2 files, 5 lines, "));
    assert!(!gv::has_label(w, "left out"));
    assert!(gv::has_label(w, "|Language|Files|Lines|Non-Blank|Size|Share|"));
    assert!(gv::has_label(w, "|C|1|3|2|"));
    assert!(gv::has_label(w, "|Python|1|2|2|"));
    assert!(gv::has_label(w, "60.0 %"));
    assert!(gv::has_label(w, "40.0 %"));
    let bar = &nth::<gtk4::DrawingArea>(w, 0);
    gv::spin(50);
    let width = bar.width();
    assert!(width > 100);
    assert!(bar_tip(bar, 1));
    assert!(bar_tip(bar, width - 2));
    assert!(!keyboard_tooltip_at(bar, 1, 6));
    assert!(!bar_tip(bar, width + 5));
    assert!(!bar_tip(bar, -3));
    // A commit: read again on a reload only
    gv::write(&root, "app.min.js", "var a;\n");
    gv::git(&root, &["add", "app.min.js"]);
    gv::commit(&root, "c.c", "int c;\n", "More C");
    set_root(&v, Some(&root), false);
    gv::spin(200);
    assert!(gv::has_label(w, "2 files, 5 lines, "));
    set_root(&v, Some(&root), true);
    assert!(gv::wait_label(w, "3 files, 6 lines, "));
    assert!(gv::has_label(w, "1 file left out (binary, generated, vendored or too large)"));
    set_root(&v, Some(&empty), false);
    assert!(gv::wait_label(w, "No commits in this repository."));
    set_root(&v, Some(&none), false);
    assert!(gv::wait_label(w, "The files of this repository cannot be read."));
    // Hidden: nothing read until shown
    w.set_visible(false);
    set_root(&v, Some(&root), false);
    gv::spin(300);
    assert!(!gv::has_label(w, " at HEAD"));
    w.set_visible(true);
    assert!(gv::wait_label(w, "3 files, 6 lines, "));
    set_root(&v, None, false);
    git_code_view_cancel(&v);
    win.destroy();
    gv::spin(50);
    gv::done();
}

/// More languages than the bar shows: the rest in one part
fn many() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("many");
    const EXTS: [&str; 18] = [
        "c", "py", "rs", "js", "go", "java", "rb", "sh", "css", "html", "lua", "php", "kt", "swift", "zig", "ts",
        "toml", "pl",
    ];
    for (i, ext) in EXTS.iter().enumerate() {
        let f = format!("f{i}.{ext}");
        gv::write(&root, &f, "x\n");
        gv::git(&root, &["add", &f]);
    }
    gv::write(&root, "notes.zzzunknown", "x\n");
    gv::git(&root, &["add", "notes.zzzunknown"]);
    gv::git(&root, &["commit", "-q", "-m", "Many"]);
    let v = git_code_view_new();
    let w = &git_code_view_widget(&v);
    let win = window(w);
    set_root(&v, Some(&root), false);
    assert!(gv::wait_label(w, " at HEAD"));
    assert!(gv::has_label(w, "other language"));
    assert!(gv::has_label(w, "|Other files|"));
    win.destroy();
    gv::spin(50);
    gv::done();
}
