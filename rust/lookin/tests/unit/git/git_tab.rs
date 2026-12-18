//! git_tab: the tab added to the notebook, shown in a repository and hidden
//! outside one and in the Bookmarks view, the History in front first, the
//! view buttons and the v key, the Changes count on its button,
//! git_tab_show_history() (a file: the History filtered; outside: a notice),
//! the cleanup. Needs a display and git.

use crate::support::display::{self, no_display};
use crate::support::git_view as gv;
use crate::support::{borrowed, cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::{app_events_free, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::git::git_tab::*;
use std::ffi::c_int;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "git_tab", display: true, cases: &[("tab", tab)], ..Suite::BASE };

// src/core/app_types.h
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;

fn page_key(page: *mut GtkWidget, keyval: u32, mods: u32) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: a live widget; its controllers list is dropped after
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(page);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctrls) {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i);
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
        }
        glib::gobject_ffi::g_object_unref(ctrls.cast());
    }
    handled != 0
}

fn visible_child(stack: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a stack; its child names live while the case checks them
    unsafe { borrowed(g::gtk_stack_get_visible_child_name(stack.cast())) }
}

fn label(b: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a button
    unsafe { borrowed(g::gtk_button_get_label(b.cast())) }
}

fn path_c(p: &std::path::Path) -> std::ffi::CString {
    cstr(p.to_str().unwrap())
}

fn tab() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "src/a.c", "one\n", "First");
    gv::write(&root, "src/a.c", "two\n");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    let (root_c, none_c) = (path_c(&root), path_c(&none));
    // SAFETY: an AppData of the case (zeroed, as `AppData app = {0}`), kept
    // until the end of the process; GTK initialized
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        assert!(git_tab_page(app).is_null());
        git_tab_init(app); // no notebook: nothing
        assert!(git_tab_page(app).is_null());
        (*app).notebook = g::gtk_notebook_new().cast();
        (*app).base_dir = glib::ffi::g_strdup(root_c.as_ptr());
        let win = display::window((*app).notebook.cast());
        (*app).window = win.cast();
        git_tab_init(app);
        let page: *mut GtkWidget = git_tab_page(app).cast();
        assert!(!page.is_null());
        let notebook: *mut g::GtkNotebook = (*app).notebook.cast();
        assert_eq!(g::gtk_notebook_get_n_pages(notebook), 1);
        assert!(g::gtk_widget_get_visible(page) != 0);
        let stack = gv::nth(page, g::gtk_stack_get_type(), 0);
        assert_eq!(visible_child(stack), Some("history"));
        assert!(gv::has_label(g::gtk_notebook_get_tab_label(notebook, page), "Git"));

        // The Changes count, once the view read them
        let changes = gv::nth(page, g::gtk_toggle_button_get_type(), 0);
        g::gtk_toggle_button_set_active(changes.cast(), 1);
        assert_eq!(visible_child(stack), Some("changes"));
        let end = Instant::now() + Duration::from_secs(5);
        while label(changes) != Some("Changes (1)") && Instant::now() < end {
            gv::spin(5);
        }
        assert_eq!(label(changes), Some("Changes (1)"));

        // v: the next view, round the end
        g::gtk_widget_grab_focus(changes);
        assert!(page_key(page, gtk4::gdk::ffi::GDK_KEY_v as u32, 0));
        assert_eq!(visible_child(stack), Some("history"));
        assert!(!page_key(page, gtk4::gdk::ffi::GDK_KEY_v as u32, gtk4::gdk::ffi::GDK_CONTROL_MASK));
        g::gtk_toggle_button_set_active(gv::nth(page, g::gtk_toggle_button_get_type(), 4).cast(), 1);
        g::gtk_widget_grab_focus(changes);
        assert!(page_key(page, gtk4::gdk::ffi::GDK_KEY_v as u32, 0));
        assert_eq!(visible_child(stack), Some("changes"));

        // The History of a file
        let file = path_c(&root.join("src").join("a.c"));
        git_tab_show_history(app, file.as_ptr());
        assert_eq!(visible_child(stack), Some("history"));
        assert!(gv::has_label(page, "|History of|src/a.c|"));
        git_tab_show_history(app, none_c.as_ptr());
        let mut undo = 0;
        assert_eq!(borrowed(app_notice_get(app, &mut undo, null_mut())), Some("Not in the repository of the current folder"));
        git_tab_show_history(app, null());

        // Outside a repository, in the Bookmarks view: hidden
        git_tab_update(app, none_c.as_ptr());
        assert!(g::gtk_widget_get_visible(page) == 0);
        git_tab_update(app, root_c.as_ptr());
        assert!(g::gtk_widget_get_visible(page) != 0);
        (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        git_tab_reload(app);
        assert!(g::gtk_widget_get_visible(page) == 0);
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
        git_tab_reload(app);
        assert!(g::gtk_widget_get_visible(page) != 0);
        git_tab_update(null_mut(), root_c.as_ptr());
        git_tab_reload(null_mut());
        git_tab_show_history(null_mut(), root_c.as_ptr());
        assert!(git_tab_page(null_mut()).is_null());
        git_tab_cleanup(app);
        assert!((*app).git.is_null());
        assert!(git_tab_page(app).is_null());
        git_tab_cleanup(app);
        git_tab_update(app, root_c.as_ptr()); // after the cleanup: nothing
        g::gtk_window_destroy(win.cast());
        gv::spin(50);
        app_events_free(app);
        glib::ffi::g_free((*app).base_dir.cast());
    }
    gv::done();
}
