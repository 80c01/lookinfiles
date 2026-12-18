//! git_commit_box: the button's label and sensitivity (staged count, empty
//! message, no root, Amend), the placeholder, a commit made with Ctrl+Enter
//! (the callback with the short hash, the message emptied, HEAD's subject),
//! nothing staged said, Amend offering HEAD's message, Esc leaving, an error
//! shown, NULL calls. Needs a display and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{borrowed, cstr, owned, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::AppData;
use lookin::git::git_commit_box::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "git_commit_box", display: true, cases: &[("box", box_case)], ..Suite::BASE };

thread_local! {
    static COMMITTED_ID: RefCell<Option<String>> = const { RefCell::new(None) };
    static LEAVES: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_committed(short_id: *const c_char, data: *mut c_void) {
    assert_eq!(data as usize, 5);
    // SAFETY: the short hash, a C string
    let id = unsafe { CStr::from_ptr(short_id) }.to_str().unwrap().to_string();
    COMMITTED_ID.set(Some(id));
}

unsafe extern "C" fn on_leave(data: *mut c_void) {
    assert_eq!(data as usize, 5);
    LEAVES.set(LEAVES.get() + 1);
}

fn key(view: *mut GtkWidget, keyval: u32, mods: u32) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: a live widget; its controllers list is dropped after
    unsafe {
        let list = g::gtk_widget_observe_controllers(view);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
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
        }
        glib::gobject_ffi::g_object_unref(list.cast());
    }
    handled != 0
}

fn label(b: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a button
    unsafe { borrowed(g::gtk_button_get_label(b.cast())) }
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn set_text(buf: *mut g::GtkTextBuffer, text: &str) {
    let t = cstr(text);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_set_text(buf, t.as_ptr(), -1) };
}

fn box_case() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "one\n", "First subject\n\nBody");
    let root_c = cstr(root.to_str().unwrap());
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process; GTK initialized
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let b = git_commit_box_new(app, Some(on_committed), Some(on_leave), 5 as *mut c_void);
        let w: *mut GtkWidget = git_commit_box_widget(b).cast();
        assert_eq!(borrowed(g::gtk_widget_get_name(w)), Some("git-commit-box"));
        let win = display::window(w);
        let view = gv::nth(w, g::gtk_text_view_get_type(), 0);
        let buf = g::gtk_text_view_get_buffer(view.cast());
        let button = gv::nth(w, g::gtk_button_get_type(), 0);
        let amend = gv::nth(w, g::gtk_check_button_get_type(), 0);
        let placeholder = gv::nth(w, g::gtk_label_get_type(), 0);
        assert_eq!(borrowed(g::gtk_label_get_text(placeholder.cast())), Some("Message (Ctrl+Enter to commit)"));
        // No root: all insensitive
        assert!(!sensitive(w));
        assert!(!sensitive(button));
        assert_eq!(label(button), Some("_Commit"));
        assert!(g::gtk_widget_get_visible(placeholder) != 0);
        git_commit_box_set_root(b, root_c.as_ptr());
        assert!(sensitive(w));
        assert!(!sensitive(button)); // nothing staged, no message
        git_commit_box_set_staged(b, 1);
        assert_eq!(label(button), Some("_Commit 1 File"));
        git_commit_box_set_staged(b, 3);
        assert_eq!(label(button), Some("_Commit 3 Files"));
        assert!(!sensitive(button)); // no message
        set_text(buf, "  \n");
        assert!(!sensitive(button)); // blank
        assert!(g::gtk_widget_get_visible(placeholder) == 0);
        set_text(buf, "Second");
        assert!(sensitive(button));
        // Nothing staged: Ctrl+Enter says so
        git_commit_box_set_staged(b, 0);
        assert!(!sensitive(button));
        assert!(key(view, gdk::GDK_KEY_Return as u32, gdk::GDK_CONTROL_MASK));
        assert!(gv::has_label(w, "Nothing is staged to commit: stage files with s"));
        let status = gv::nth(w, g::gtk_label_get_type(), 1);
        assert!(g::gtk_widget_has_css_class(status, c"git-commit-error".as_ptr()) != 0);
        // A commit
        gv::write(&root, "b.txt", "two\n");
        gv::git(&root, &["add", "b.txt"]);
        git_commit_box_set_staged(b, 1);
        assert!(!key(view, gdk::GDK_KEY_a as u32, 0));
        assert!(!key(view, gdk::GDK_KEY_Return as u32, 0));
        assert!(key(view, gdk::GDK_KEY_KP_Enter as u32, gdk::GDK_CONTROL_MASK));
        assert!(gv::wait_label(w, "Committed "));
        let id = COMMITTED_ID.with_borrow(Clone::clone);
        assert!(id.is_some());
        assert!(id.unwrap().len() >= 7);
        assert_eq!(gv::git_out(&root, &["log", "-1", "--format=%s"]).as_deref(), Some("Second\n"));
        assert!(g::gtk_widget_has_css_class(status, c"git-commit-done".as_ptr()) != 0);
        assert!(g::gtk_widget_has_css_class(status, c"git-commit-error".as_ptr()) == 0);
        assert_eq!(g::gtk_text_buffer_get_char_count(buf), 0);
        // Amend on an empty message: HEAD's message offered
        git_commit_box_set_staged(b, 0);
        g::gtk_check_button_set_active(amend.cast(), 1);
        assert_eq!(label(button), Some("_Amend Last Commit"));
        let end = Instant::now() + Duration::from_secs(5);
        while g::gtk_text_buffer_get_char_count(buf) == 0 && Instant::now() < end {
            gv::spin(5);
        }
        let (mut s, mut e) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
        let text = owned(g::gtk_text_buffer_get_text(buf, &s, &e, 0)).unwrap();
        assert!(text.starts_with("Second"));
        assert!(sensitive(button)); // amending needs nothing staged
        g::gtk_check_button_set_active(amend.cast(), 0);
        assert!(!sensitive(button));
        // Esc leaves; other modifiers do not
        assert!(key(view, gdk::GDK_KEY_Escape as u32, 0));
        assert_eq!(LEAVES.get(), 1);
        assert!(!key(view, gdk::GDK_KEY_Escape as u32, gdk::GDK_SHIFT_MASK));
        assert_eq!(LEAVES.get(), 1);
        // Errors
        git_commit_box_show_error(b, c"it failed".as_ptr());
        assert!(g::gtk_widget_get_visible(status) != 0);
        assert_eq!(borrowed(g::gtk_label_get_text(status.cast())), Some("it failed"));
        git_commit_box_show_error(b, null());
        assert!(g::gtk_widget_get_visible(status) == 0);
        git_commit_box_show_error(b, c"".as_ptr());
        assert!(g::gtk_widget_get_visible(status) == 0);
        // Another root empties the message and unchecks Amend
        set_text(buf, "draft");
        g::gtk_check_button_set_active(amend.cast(), 1);
        git_commit_box_set_root(b, null());
        assert_eq!(g::gtk_text_buffer_get_char_count(buf), 0);
        assert!(g::gtk_check_button_get_active(amend.cast()) == 0);
        assert!(!sensitive(w));
        git_commit_box_focus(b);
        git_commit_box_set_root(null_mut(), root_c.as_ptr());
        git_commit_box_set_staged(null_mut(), 1);
        git_commit_box_focus(null_mut());
        git_commit_box_show_error(null_mut(), c"x".as_ptr());
        assert!(git_commit_box_widget(null_mut()).is_null());
        g::gtk_window_destroy(win.cast());
    }
    gv::spin(50);
    COMMITTED_ID.set(None);
    gv::done();
}
