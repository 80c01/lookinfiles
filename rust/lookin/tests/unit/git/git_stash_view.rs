//! git_stash_view: the stashes and tags read on a worker thread when the view
//! is on screen (two groups, their counts, annotated and lightweight tags),
//! the content of the entry selected, folding (Enter, Left, Right; a read
//! folds the groups again, as the C does), Ctrl+C copying the name with a
//! notice, no stash and no tag, a folder that is no repository, NULL calls.
//! Needs a display and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{borrowed, cstr, owned, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::git::git_stash_view::*;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "git_stash_view", display: true, cases: &[("view", view)], ..Suite::BASE };

fn key(list: *mut GtkWidget, keyval: u32, mods: u32) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    let mut k = 0;
    // SAFETY: a live widget; its controllers list is dropped after
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(list);
        for i in 0..gio::g_list_model_get_n_items(ctrls) {
            let c = gio::g_list_model_get_item(ctrls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                // after focus_route's
                if k == 1 {
                    glib::gobject_ffi::g_signal_emit_by_name(
                        c.cast(),
                        c"key-pressed".as_ptr(),
                        keyval,
                        0u32,
                        mods,
                        &mut handled as *mut glib::ffi::gboolean,
                    );
                }
                k += 1;
            }
            glib::gobject_ffi::g_object_unref(c.cast());
        }
        glib::gobject_ffi::g_object_unref(ctrls.cast());
    }
    handled != 0
}

fn set_root(v: *mut GitStashView, root: &std::path::Path) {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: v NULL or the view; a C string
    unsafe { git_stash_view_set_root(v, r.as_ptr()) };
}

fn n_items(sel: *mut g::GtkSingleSelection) -> u32 {
    // SAFETY: a live selection model
    unsafe { gio::g_list_model_get_n_items(sel.cast()) }
}

fn selected(sel: *mut g::GtkSingleSelection) -> u32 {
    // SAFETY: a live selection model
    unsafe { g::gtk_single_selection_get_selected(sel) }
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "one\n", "First");
    gv::git(&root, &["tag", "v1"]);
    gv::git(&root, &["tag", "-a", "v2", "-m", "Release two"]);
    gv::write(&root, "a.txt", "two\n");
    gv::git(&root, &["stash", "push", "-q", "-m", "Work kept"]);
    let bare = gv::repo("bare");
    gv::commit(&bare, "b.txt", "b\n", "Only");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process; GTK initialized
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let v = git_stash_view_new(app);
        let w: *mut GtkWidget = git_stash_view_widget(v).cast();
        g::gtk_widget_set_size_request(w, 700, 600);
        let win = display::window(w);
        (*app).window = win.cast();
        let list = gv::nth(w, g::gtk_list_view_get_type(), 0);
        let sel: *mut g::GtkSingleSelection = g::gtk_list_view_get_model(list.cast()).cast();
        set_root(v, &root);
        assert!(gv::wait_label(w, "|Stashes (1)|"));
        assert!(gv::has_label(w, "|Tags (2)|"));
        assert!(gv::has_label(w, "|stash@{0}|On main: Work kept|"));
        assert_eq!(n_items(sel), 5);
        // The first entry selected, its content shown
        assert_eq!(selected(sel), 1);
        assert!(gv::wait_label(w, "stash@{0}  •  On main: Work kept  ("));
        let buf = g::gtk_text_view_get_buffer(gv::nth(w, g::gtk_text_view_get_type(), 0).cast());
        let end = Instant::now() + Duration::from_secs(5);
        while g::gtk_text_buffer_get_char_count(buf) == 0 && Instant::now() < end {
            gv::spin(5);
        }
        assert!(g::gtk_text_buffer_get_char_count(buf) > 0);
        // Ctrl+C copies the name
        assert!(key(list, gdk::GDK_KEY_c as u32, gdk::GDK_CONTROL_MASK));
        let mut undo = 0;
        assert_eq!(borrowed(app_notice_get(app, &mut undo, null_mut())), Some("Copied “stash@{0}”"));
        assert!(!key(list, gdk::GDK_KEY_x as u32, 0));
        // Left on an entry: its group; Left again folds it, Right unfolds
        assert!(key(list, gdk::GDK_KEY_Left as u32, 0));
        assert_eq!(selected(sel), 0);
        {
            let (mut a, mut b) = (std::mem::zeroed(), std::mem::zeroed());
            g::gtk_text_buffer_get_bounds(buf, &mut a, &mut b);
            let text = owned(g::gtk_text_buffer_get_text(buf, &a, &b, 0));
            assert_eq!(text.as_deref(), Some("Enter or a click folds or unfolds the group."));
        }
        assert!(key(list, gdk::GDK_KEY_Left as u32, 0));
        assert_eq!(n_items(sel), 4);
        assert!(key(list, gdk::GDK_KEY_Right as u32, 0));
        assert_eq!(n_items(sel), 5);
        glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 0u32); // Enter folds
        assert_eq!(n_items(sel), 4);
        // Read again: the groups' rows replaced, whose removal GTK notifies
        // as folding: the unfolded Tags group comes back folded (as in the C)
        g::gtk_single_selection_set_selected(sel, 3);
        set_root(v, &root);
        gv::spin(300);
        assert_eq!(n_items(sel), 2);
        assert_eq!(selected(sel), 0);
        set_root(v, &bare);
        assert!(gv::wait_label(w, "No stash and no tag in this repository"));
        set_root(v, &none);
        assert!(gv::wait_label(w, "The stashes and tags of this repository cannot be read."));
        git_stash_view_cancel(v);
        set_root(null_mut(), &root);
        git_stash_view_cancel(null_mut());
        assert!(git_stash_view_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
        gv::spin(50);
        app_events_free(app);
    }
    gv::done();
}
