//! git_stats_view: the history read on a worker thread when the view is on
//! screen (the summary, the sections, the authors with their share and
//! months, the last line of the authors past twenty, the three charts
//! drawing), an empty repository, a folder that is no repository, nothing
//! read while hidden, a reload, NULL calls. Needs a display and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_types::AppData;
use lookin::git::git_stats_view::*;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite { name: "git_stats_view", display: true, cases: &[("view", view)], ..Suite::BASE };

fn set_root(v: *mut GitStatsView, root: &std::path::Path, reload: bool) {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: v is NULL or the view; a C string
    unsafe { git_stats_view_set_root(v, r.as_ptr(), reload.into()) };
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
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process (the view may still refer to it)
    let app = unsafe { glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) } as *mut AppData;
    // SAFETY: GTK initialized; the view lives with its widget
    let v = unsafe { git_stats_view_new(app) };
    let w: *mut GtkWidget = unsafe { git_stats_view_widget(v) }.cast();
    // SAFETY: live widgets
    let win = unsafe {
        g::gtk_widget_set_size_request(w, 700, 500);
        display::window(w)
    };
    assert!(gv::has_label(w, "|The Last Twelve Months|"));
    assert!(gv::has_label(w, "|By Day of the Week and Hour (Author's Time)|"));
    assert!(gv::has_label(w, "|By Month|"));
    assert!(gv::has_label(w, "|Authors|"));
    assert!(gv::has_label(w, "|Languages|"));

    set_root(v, &root, false);
    assert!(gv::wait_label(w, "2 commits by 1 author, from "));
    assert!(gv::has_label(w, "|Ann Lee|2|100 %|"));
    assert!(gv::wait_label(w, " at HEAD")); // the languages too

    // Many authors: twenty listed, then a line for the rest
    for i in 0..22 {
        let who = format!("--author=Author {i:02} <a{i}@example.com>");
        gv::git(&root, &["commit", "-q", "--allow-empty", &who, "-m", "Empty"]);
    }
    set_root(v, &root, false);
    gv::spin(200);
    assert!(!gv::has_label(w, "24 commits"));
    set_root(v, &root, true);
    assert!(gv::wait_label(w, "24 commits by 23 authors, from "));
    assert!(gv::has_label(w, "|and 3 more authors|"));
    assert!(gv::has_label(w, "|Ann Lee|2|8 %|"));

    for i in 0..3 {
        // SAFETY: GTK's type
        let chart = gv::nth(w, unsafe { g::gtk_drawing_area_get_type() }, i);
        assert!(!chart.is_null());
        // SAFETY: a mapped chart
        let mut s = unsafe { display::render(chart) };
        assert!(display::painted(&mut s) > 0);
    }

    set_root(v, &empty, false);
    assert!(gv::wait_label(w, "No commits in this repository."));
    gv::spin(100);
    assert!(!gv::has_label(w, "0 commits by"));
    assert!(!gv::has_label(w, "Ann Lee"));
    set_root(v, &none, false);
    assert!(gv::wait_label(w, "The history of this repository cannot be read."));

    // Hidden: nothing read until shown
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_visible(w, 0) };
    set_root(v, &root, false);
    gv::spin(300);
    assert!(!gv::has_label(w, "24 commits"));
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_visible(w, 1) };
    assert!(gv::wait_label(w, "24 commits by 23 authors"));

    // SAFETY: the view, then NULL calls
    unsafe {
        git_stats_view_cancel(v);
        set_root(null_mut(), &root, true);
        git_stats_view_cancel(null_mut());
        assert!(git_stats_view_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
    }
    gv::spin(50);
    gv::done();
}
