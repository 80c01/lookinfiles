//! git_stats_view: the history read on a worker thread when the view is on
//! screen (the summary, the sections, the authors with their share and
//! months, the last line of the authors past twenty, the three charts
//! drawing), an empty repository, a folder that is no repository, nothing
//! read while hidden, a reload. Needs a display and git.

use crate::support::gui::{nth, render, window};
use gtk4::prelude::*;
use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::Suite;
use lookin::git::git_stats_view::*;

pub const SUITE: Suite = Suite { name: "git_stats_view", display: true, cases: &[("view", view)], ..Suite::BASE };

fn set_root(v: &GitStatsView, root: &std::path::Path, reload: bool) {
    git_stats_view_set_root(&v, Some(root.to_str().unwrap().as_bytes()), reload);
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.c", "int a;\n", "One");
    gv::commit(&root, "a.c", "int b;\n", "Two");
    let empty = gv::repo("empty");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    let v = git_stats_view_new();
    let w = &git_stats_view_widget(&v);
    let win = {
        w.set_size_request(700, 500);
        window(w)
    };
    assert!(gv::has_label(w, "|The Last Twelve Months|"));
    assert!(gv::has_label(w, "|By Day of the Week and Hour (Author's Time)|"));
    assert!(gv::has_label(w, "|By Month|"));
    assert!(gv::has_label(w, "|Authors|"));
    assert!(gv::has_label(w, "|Languages|"));

    set_root(&v, &root, false);
    assert!(gv::wait_label(w, "2 commits by 1 author, from "));
    assert!(gv::has_label(w, "|Ann Lee|2|100 %|"));
    assert!(gv::wait_label(w, " at HEAD")); // the languages too

    // Many authors: twenty listed, then a line for the rest
    for i in 0..22 {
        let who = format!("--author=Author {i:02} <a{i}@example.com>");
        gv::git(&root, &["commit", "-q", "--allow-empty", &who, "-m", "Empty"]);
    }
    set_root(&v, &root, false);
    gv::spin(200);
    assert!(!gv::has_label(w, "24 commits"));
    set_root(&v, &root, true);
    assert!(gv::wait_label(w, "24 commits by 23 authors, from "));
    assert!(gv::has_label(w, "|and 3 more authors|"));
    assert!(gv::has_label(w, "|Ann Lee|2|8 %|"));

    for i in 0..3 {
        let chart = nth::<gtk4::DrawingArea>(w, i);
        let mut s = render(chart);
        assert!(crate::support::display::painted(&mut s) > 0);
    }

    set_root(&v, &empty, false);
    assert!(gv::wait_label(w, "No commits in this repository."));
    gv::spin(100);
    assert!(!gv::has_label(w, "0 commits by"));
    assert!(!gv::has_label(w, "Ann Lee"));
    set_root(&v, &none, false);
    assert!(gv::wait_label(w, "The history of this repository cannot be read."));

    // Hidden: nothing read until shown
    w.set_visible(false);
    set_root(&v, &root, false);
    gv::spin(300);
    assert!(!gv::has_label(w, "24 commits"));
    w.set_visible(true);
    assert!(gv::wait_label(w, "24 commits by 23 authors"));

    git_stats_view_cancel(&v);
    win.destroy();
    gv::spin(50);
    gv::done();
}
