//! git_code_view: the files of HEAD counted on a worker thread when the
//! section is on screen (summary, table header and rows, the bar and its
//! tooltips), an empty repository, a folder that is no repository, nothing
//! read while hidden, a reload after a commit, NULL calls. Needs a display
//! and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::git::git_code_view::*;
use std::ffi::c_int;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_code_view",
    display: true,
    cases: &[("view", view), ("many", many)],
    ..Suite::BASE
};

fn bar_tip(bar: *mut GtkWidget, x: i32, keyboard: bool) -> bool {
    // SAFETY: a live widget; the tooltip object is dropped after the signal
    unsafe {
        let tooltip = glib::gobject_ffi::g_object_new(g::gtk_tooltip_get_type(), null());
        let mut shown: glib::ffi::gboolean = 0;
        glib::gobject_ffi::g_signal_emit_by_name(
            bar.cast(),
            c"query-tooltip".as_ptr(),
            x as c_int,
            6 as c_int,
            keyboard as glib::ffi::gboolean,
            tooltip,
            &mut shown as *mut glib::ffi::gboolean,
        );
        glib::gobject_ffi::g_object_unref(tooltip);
        shown != 0
    }
}

fn set_root(v: *mut GitCodeView, root: Option<&std::path::Path>, reload: bool) {
    let r = root.map(|r| cstr(r.to_str().unwrap()));
    // SAFETY: v NULL or the view; NULL or a C string
    unsafe { git_code_view_set_root(v, r.as_ref().map_or(null(), |r| r.as_ptr()), reload.into()) };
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
    // SAFETY: GTK initialized; the view lives with its widget
    unsafe {
        let v = git_code_view_new();
        let w: *mut GtkWidget = git_code_view_widget(v).cast();
        g::gtk_widget_set_size_request(w, 500, -1);
        let holder = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(holder.cast(), w);
        let win = display::window(holder);
        set_root(v, Some(&root), false);
        assert!(gv::wait_label(w, " at HEAD"));
        assert!(gv::has_label(w, "2 files, 5 lines, "));
        assert!(!gv::has_label(w, "left out"));
        assert!(gv::has_label(w, "|Language|Files|Lines|Non-Blank|Size|Share|"));
        assert!(gv::has_label(w, "|C|1|3|2|"));
        assert!(gv::has_label(w, "|Python|1|2|2|"));
        assert!(gv::has_label(w, "60.0 %"));
        assert!(gv::has_label(w, "40.0 %"));
        let bar = gv::nth(w, g::gtk_drawing_area_get_type(), 0);
        gv::spin(50);
        let width = g::gtk_widget_get_width(bar);
        assert!(width > 100);
        assert!(bar_tip(bar, 1, false));
        assert!(bar_tip(bar, width - 2, false));
        assert!(!bar_tip(bar, 1, true));
        assert!(!bar_tip(bar, width + 5, false));
        assert!(!bar_tip(bar, -3, false));
        // A commit: read again on a reload only
        gv::write(&root, "app.min.js", "var a;\n");
        gv::git(&root, &["add", "app.min.js"]);
        gv::commit(&root, "c.c", "int c;\n", "More C");
        set_root(v, Some(&root), false);
        gv::spin(200);
        assert!(gv::has_label(w, "2 files, 5 lines, "));
        set_root(v, Some(&root), true);
        assert!(gv::wait_label(w, "3 files, 6 lines, "));
        assert!(gv::has_label(w, "1 file left out (binary, generated, vendored or too large)"));
        set_root(v, Some(&empty), false);
        assert!(gv::wait_label(w, "No commits in this repository."));
        set_root(v, Some(&none), false);
        assert!(gv::wait_label(w, "The files of this repository cannot be read."));
        // Hidden: nothing read until shown
        g::gtk_widget_set_visible(w, 0);
        set_root(v, Some(&root), false);
        gv::spin(300);
        assert!(!gv::has_label(w, " at HEAD"));
        g::gtk_widget_set_visible(w, 1);
        assert!(gv::wait_label(w, "3 files, 6 lines, "));
        set_root(v, None, false);
        git_code_view_cancel(v);
        set_root(null_mut(), Some(&root), true);
        git_code_view_cancel(null_mut());
        assert!(git_code_view_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
    }
    gv::spin(50);
    gv::done();
}

/// More languages than the bar shows: the rest in one part
fn many() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("many");
    const EXTS: [&str; 18] =
        ["c", "py", "rs", "js", "go", "java", "rb", "sh", "css", "html", "lua", "php", "kt", "swift", "zig", "ts", "toml", "pl"];
    for (i, ext) in EXTS.iter().enumerate() {
        let f = format!("f{i}.{ext}");
        gv::write(&root, &f, "x\n");
        gv::git(&root, &["add", &f]);
    }
    gv::write(&root, "notes.zzzunknown", "x\n");
    gv::git(&root, &["add", "notes.zzzunknown"]);
    gv::git(&root, &["commit", "-q", "-m", "Many"]);
    // SAFETY: GTK initialized; the view lives with its widget
    unsafe {
        let v = git_code_view_new();
        let w: *mut GtkWidget = git_code_view_widget(v).cast();
        let win = display::window(w);
        set_root(v, Some(&root), false);
        assert!(gv::wait_label(w, " at HEAD"));
        assert!(gv::has_label(w, "other language"));
        assert!(gv::has_label(w, "|Other files|"));
        g::gtk_window_destroy(win.cast());
    }
    gv::spin(50);
    gv::done();
}
