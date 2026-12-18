//! git_history: the commits read on a worker thread when the view is on
//! screen (the count, the newest selected with its header and diff), the
//! next page read at the end of the list, the filter, a path filter with
//! its chip, All Branches (the a key), Ctrl+C copying the hash, an empty
//! repository, a folder that is no repository, NULL calls. Needs a display
//! and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{borrowed, cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::git::git_history::*;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite { name: "git_history", display: true, cases: &[("view", view)], ..Suite::BASE };

/// A key to the key controllers of w in their order, until one handles it
fn key(w: *mut GtkWidget, keyval: u32, mods: u32) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: a live widget; its controllers list is dropped after
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(w);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(ctrls) && handled == 0 {
            let c = gio::g_list_model_get_item(ctrls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                glib::gobject_ffi::g_signal_emit_by_name(
                    c.cast(),
                    c"key-pressed".as_ptr(),
                    keyval,
                    0u32,
                    mods,
                    &mut handled as *mut glib::ffi::gboolean,
                );
            }
            glib::gobject_ffi::g_object_unref(c.cast());
            i += 1;
        }
        glib::gobject_ffi::g_object_unref(ctrls.cast());
    }
    handled != 0
}

fn filter(w: *mut GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: the view's search entry
    unsafe {
        let entry = gv::nth(w, g::gtk_search_entry_get_type(), 0);
        g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        glib::gobject_ffi::g_signal_emit_by_name(entry.cast(), c"search-changed".as_ptr());
    }
}

fn set_root(h: *mut GitHistory, root: Option<&std::path::Path>, reload: bool) {
    let r = root.map(|r| cstr(r.to_str().unwrap()));
    // SAFETY: h NULL or the view; NULL or a C string
    unsafe { git_history_set_root(h, r.as_ref().map_or(null(), |r| r.as_ptr()), reload.into()) };
}

fn set_path(h: *mut GitHistory, path: &str) {
    let p = cstr(path);
    // SAFETY: h NULL or the view; a C string
    unsafe { git_history_set_path(h, p.as_ptr()) };
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "one\n", "Add a");
    gv::commit(&root, "b.txt", "two\n", "Add b");
    gv::git(&root, &["tag", "v1"]);
    gv::git(&root, &["checkout", "-q", "-b", "side"]);
    gv::commit(&root, "c.txt", "three\n", "On the side");
    gv::git(&root, &["checkout", "-q", "main"]);
    for _ in 0..120 {
        gv::git(&root, &["commit", "-q", "--allow-empty", "-m", "Filler"]);
    }
    let empty = gv::repo("empty");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process; GTK initialized
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let h = git_history_new(app);
        let w: *mut GtkWidget = git_history_widget(h).cast();
        g::gtk_widget_set_size_request(w, 900, 600);
        let win = display::window(w);
        (*app).window = win.cast();
        let cv = gv::nth(w, g::gtk_column_view_get_type(), 0);
        let sel: *mut g::GtkSingleSelection = g::gtk_column_view_get_model(cv.cast()).cast();
        assert!(gv::has_label(w, "Select a commit to view diff"));
        set_root(h, Some(&root), false);
        assert!(gv::wait_label(w, "|The last 100 commits|"));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 0);
        assert!(gv::wait_label(w, "] Filler  •  Ann Lee  ("));
        // The last commit listed selected: the next page
        g::gtk_single_selection_set_selected(sel, 99);
        assert!(gv::wait_label(w, "|122 commits|"));
        assert_eq!(gio::g_list_model_get_n_items(sel.cast()), 122);
        // Ctrl+C copies the hash of the commit selected
        g::gtk_single_selection_set_selected(sel, 121);
        assert!(key(cv, gdk::GDK_KEY_c as u32, gdk::GDK_CONTROL_MASK));
        let mut undo = 0;
        assert!(borrowed(app_notice_get(app, &mut undo, null_mut())).unwrap().starts_with("Copied “"));
        assert!(gv::wait_label(w, "] Add a  •  Ann Lee"));
        // All Branches with a (not in the filter)
        g::gtk_widget_grab_focus(cv);
        assert!(key(w, gdk::GDK_KEY_a as u32, 0));
        let all = gv::nth(w, g::gtk_toggle_button_get_type(), 0);
        assert!(g::gtk_toggle_button_get_active(all.cast()) != 0);
        assert!(gv::wait_label(w, "|The last 100 commits|"));
        g::gtk_single_selection_set_selected(sel, 99); // read again: the next page, with the side branch
        assert!(gv::wait_label(w, "|123 commits|"));
        assert!(!key(w, gdk::GDK_KEY_a as u32, gdk::GDK_SHIFT_MASK));
        filter(w, "add");
        assert!(gv::wait_label(w, "|2 matching commits|"));
        filter(w, "nothing-matches-this");
        assert!(gv::wait_label(w, "|No commit matches|"));
        assert!(gv::has_label(w, "No commit matches the filter."));
        filter(w, "");
        assert!(gv::wait_label(w, "|The last 100 commits|"));
        set_path(h, "b.txt");
        assert!(gv::wait_label(w, "|1 matching commit|"));
        assert!(gv::has_label(w, "|History of|b.txt|"));
        glib::gobject_ffi::g_signal_emit_by_name(gv::nth(w, g::gtk_button_get_type(), 0).cast(), c"clicked".as_ptr()); // the chip's cross
        assert!(gv::wait_label(w, "|The last 100 commits|"));
        assert!(!gv::has_label(w, "|History of|"));
        set_path(h, "missing.txt");
        assert!(gv::wait_label(w, "No commit changed this file."));
        set_path(h, "");
        assert!(gv::wait_label(w, "|The last 100 commits|"));
        set_root(h, Some(&empty), false);
        assert!(gv::wait_label(w, "No commits in this repository."));
        set_root(h, Some(&none), false);
        assert!(gv::wait_label(w, "The history of this repository cannot be read."));
        // Hidden: read when shown
        g::gtk_widget_set_visible(w, 0);
        set_root(h, Some(&root), false);
        g::gtk_widget_set_visible(w, 1);
        assert!(gv::wait_label(w, "|The last 100 commits|"));
        set_root(h, None, false);
        git_history_cancel(h);
        set_root(null_mut(), Some(&root), true);
        set_path(null_mut(), "x");
        git_history_cancel(null_mut());
        assert!(git_history_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
        gv::spin(50);
        app_events_free(app);
    }
    gv::done();
}
