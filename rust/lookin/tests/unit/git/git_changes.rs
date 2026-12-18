//! git_changes: the changes read on a worker thread when the view is on
//! screen (groups, status letters, folders, lines added and removed, the
//! count told), the patch of the file selected, s / u staging and unstaging
//! (the written callback and the events), nothing to do said, a group gone
//! and back folded (as the C does), Enter folding a group and asking for a
//! preview, Left going to the group, a clean work tree, the count alone
//! while hidden, NULL calls. Needs a display and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{borrowed, cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::AppData;
use lookin::git::git_changes::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "git_changes", display: true, cases: &[("view", view)], ..Suite::BASE };

// AppEventType (src/core/app_events.h)
const APP_EVENT_GIT_STATUS_CHANGED: c_int = 7;
const APP_EVENT_PREVIEW_PATH: c_int = 18;

thread_local! {
    static COUNTED: Cell<u32> = const { Cell::new(12345) };
    static WRITTEN: Cell<i32> = const { Cell::new(0) };
    static STATUS_CHANGED: Cell<i32> = const { Cell::new(0) };
    static PREVIEW: RefCell<Option<String>> = const { RefCell::new(None) };
}

unsafe extern "C" fn on_counted(n: c_uint, data: *mut c_void) {
    assert_eq!(data as usize, 9);
    COUNTED.set(n);
}

unsafe extern "C" fn on_written(data: *mut c_void) {
    assert_eq!(data as usize, 8);
    WRITTEN.set(WRITTEN.get() + 1);
}

unsafe extern "C" fn on_status(_app: *mut AppData) {
    STATUS_CHANGED.set(STATUS_CHANGED.get() + 1);
}

unsafe extern "C" fn on_preview(app: *mut AppData) {
    // SAFETY: the suite's AppData
    let p = unsafe { borrowed((*app).preview_request_path) }.map(str::to_string);
    PREVIEW.set(p);
}

fn key(list: *mut GtkWidget, keyval: u32, mods: u32) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    let mut k = 0;
    // SAFETY: a live widget; its controllers list is dropped after
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(list);
        for i in 0..gio::g_list_model_get_n_items(ctrls) {
            let c = gio::g_list_model_get_item(ctrls, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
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

fn wait_written(n: i32) {
    let end = Instant::now() + Duration::from_secs(5);
    while WRITTEN.get() < n && Instant::now() < end {
        gv::spin(5);
    }
    assert_eq!(WRITTEN.get(), n);
}

fn set_root(c: *mut GitChanges, root: &std::path::Path) {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: c NULL or the view; a C string
    unsafe { git_changes_set_root(c, r.as_ptr()) };
}

fn n_items(sel: *mut g::GtkSingleSelection) -> u32 {
    // SAFETY: a live selection model
    unsafe { gio::g_list_model_get_n_items(sel.cast()) }
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "src/a.c", "one\ntwo\n", "First");
    gv::write(&root, "src/a.c", "one\nTWO\nthree\n");
    gv::write(&root, "new.txt", "n\n");
    let clean = gv::repo("clean");
    gv::commit(&clean, "x.txt", "x\n", "Only");
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process; GTK initialized
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, Some(on_preview));
        let c = git_changes_new(app, Some(on_counted), 9 as *mut c_void);
        git_changes_set_written(c, Some(on_written), 8 as *mut c_void);
        let w: *mut GtkWidget = git_changes_widget(c).cast();
        g::gtk_widget_set_size_request(w, 700, 700);
        let win = display::window(w);
        (*app).window = win.cast();
        let list = gv::nth(w, g::gtk_list_view_get_type(), 0);
        let sel: *mut g::GtkSingleSelection = g::gtk_list_view_get_model(list.cast()).cast();
        set_root(c, &root);
        assert!(gv::wait_label(w, "|Changes (1)|"));
        assert!(gv::has_label(w, "|Untracked (1)|"));
        assert!(gv::has_label(w, "|M|a.c|src|+2|−1|"));
        assert_eq!(COUNTED.get(), 2);
        assert_eq!(g::gtk_single_selection_get_selected(sel), 1); // the first file
        assert!(gv::wait_label(w, "src/a.c  •  Changes"));
        // s stages the file
        assert!(key(list, gdk::GDK_KEY_s as u32, 0));
        wait_written(1);
        assert_eq!(STATUS_CHANGED.get(), 1);
        assert!(gv::wait_label(w, "|Staged (1)|"));
        assert_eq!(gv::git_out(&root, &["status", "--porcelain"]).as_deref(), Some("M  src/a.c\n?? new.txt\n"));
        // Staged again: said
        g::gtk_single_selection_set_selected(sel, 1);
        assert!(key(list, gdk::GDK_KEY_s as u32, 0));
        assert!(gv::has_label(w, "Already staged"));
        // u unstages it
        assert!(key(list, gdk::GDK_KEY_u as u32, 0));
        wait_written(2);
        assert!(gv::wait_label(w, "|Changes (1)|"));
        // The Changes group, gone while staged, comes back folded (as the C
        // does: the removed row's fold is kept); Enter on it unfolds it
        assert_eq!(n_items(sel), 3);
        glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 0u32);
        assert_eq!(n_items(sel), 4);
        // Enter on a file: its preview asked
        glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 3u32);
        let preview = PREVIEW.with_borrow(Clone::clone);
        assert!(preview.is_some());
        assert!(preview.unwrap().ends_with("new.txt"));
        assert!((*app).preview_request_path.is_null());
        // Left on a file: its group selected
        g::gtk_single_selection_set_selected(sel, 3);
        assert!(key(list, gdk::GDK_KEY_Left as u32, 0));
        assert_eq!(g::gtk_single_selection_get_selected(sel), 2);
        // Enter on a group: folded
        glib::gobject_ffi::g_signal_emit_by_name(list.cast(), c"activate".as_ptr(), 0u32);
        assert_eq!(n_items(sel), 3);
        assert!(!key(list, gdk::GDK_KEY_x as u32, 0));
        set_root(c, &clean);
        assert!(gv::wait_label(w, "Nothing to commit: the work tree is clean"));
        assert_eq!(COUNTED.get(), 0);
        // Hidden: the count only
        g::gtk_widget_set_visible(w, 0);
        set_root(c, &root);
        let end = Instant::now() + Duration::from_secs(5);
        while COUNTED.get() != 2 && Instant::now() < end {
            gv::spin(5);
        }
        assert_eq!(COUNTED.get(), 2);
        g::gtk_widget_set_visible(w, 1);
        assert!(gv::wait_label(w, "|Changes (1)|"));
        git_changes_cancel(c);
        set_root(null_mut(), &root);
        git_changes_set_written(null_mut(), Some(on_written), null_mut());
        git_changes_cancel(null_mut());
        assert!(git_changes_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
        gv::spin(50);
        app_events_free(app);
    }
    gv::done();
}
