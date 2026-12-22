//! welcome_tab: the Welcome tab goes right after the Git tab (or the first
//! page), shows the viewer box, holds the focus; its texts (title,
//! sections, the keys of the global mode) follow the mode when the page is
//! mapped again; the Close button, a middle click on the tab and
//! close_shown close it; workspaces hidden, shown and removed. Needs a
//! display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::gio::ffi as gio;
use lookin::chrome::welcome_tab::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use std::cell::Cell;
use std::ffi::c_int;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "welcome_tab",
    display: true,
    cases: &[("show", show), ("close", close), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CHROME_EVENTS: Cell<u32> = const { Cell::new(0) };
    static LAYOUT_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME_EVENTS.set(CHROME_EVENTS.get() + 1);
}

fn on_layout(_app: App) {
    LAYOUT_EVENTS.set(LAYOUT_EVENTS.get() + 1);
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(100);
    while Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn named_page(name: &str) -> *mut GtkWidget {
    let n = cstr(name);
    // SAFETY: GTK initialized, a C string
    unsafe {
        let p = g::gtk_label_new(n.as_ptr());
        g::gtk_widget_set_name(p, n.as_ptr());
        p
    }
}

fn world_new() -> World {
    // The page is measured once below its minimum height on its first show
    // (a GTK warning the C gave too, in the differential test as well):
    // warnings not fatal here, criticals still are (set in C's main()
    // after g_test_init(), which init() comes before)
    // SAFETY: no precondition
    unsafe { gffi::g_log_set_always_fatal(gffi::G_LOG_FATAL_MASK as gffi::GLogLevelFlags | gffi::G_LOG_LEVEL_CRITICAL) };
    // SAFETY: a zeroed AppData (as g_new0); GTK initialized
    unsafe {
        let app = crate::support::app::app_new();
        CHROME_EVENTS.set(0);
        LAYOUT_EVENTS.set(0);
        app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, Some(on_layout));
        let a = &mut *app;
        a.num_workspaces.set(2);
        a.notebook.set_ptr(g::gtk_notebook_new());
        g::gtk_notebook_append_page(a.notebook.ptr().cast(), named_page("preview"), null_mut());
        g::gtk_notebook_append_page(a.notebook.ptr().cast(), named_page("other"), null_mut());
        a.viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_box_append(a.viewer_box.ptr().cast(), a.notebook.ptr());
        g::gtk_widget_set_visible(a.viewer_box.ptr(), 0);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        let entry = g::gtk_entry_new();
        g::gtk_box_append(bx.cast(), entry);
        g::gtk_box_append(bx.cast(), a.viewer_box.ptr());
        // Wide enough for the page's wrapped texts
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 1100, 900);
        g::gtk_window_set_child(win.cast(), bx);
        g::gtk_window_present(win.cast());
        a.window.set_ptr(win.cast());
        settle();
        World { app, win }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's AppData and window, not used after
    unsafe {
        let a = &mut *w.app;
        for k in 0..a.num_workspaces.get() as usize {
            let ws = &mut a.workspaces[k];
            ws.welcome_page.clear();
        }
        g::gtk_window_destroy(w.win.cast());
        settle();
        app_events_free(app_static(w.app));
    }
}

/// Every label's text under w, one per line
fn texts(s: &mut String, w: *mut GtkWidget) {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0 {
            s.push_str(borrowed(g::gtk_label_get_text(w.cast())).unwrap());
            s.push('\n');
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            texts(s, c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn has_text(app: *mut AppData, text: &str) -> bool {
    let mut s = String::new();
    // SAFETY: the world's AppData
    texts(&mut s, unsafe { (*app).welcome_page.ptr() });
    s.contains(text)
}

fn nb_of(app: *mut AppData) -> *mut GtkNotebook {
    // SAFETY: the world's AppData
    unsafe { (*app).notebook.ptr().cast() }
}

fn show() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = nb_of(app);
    // SAFETY (the calls and reads of the case): the world's AppData and widgets
    unsafe {
        (*app).default_editor_mode.set(EDITOR_MODE_VIM);
        welcome_tab_show(app_static(app));
        settle();
        assert!(!(*app).welcome_page.ptr().is_null());
        assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
        assert_eq!(LAYOUT_EVENTS.get(), 1);
        assert_eq!(CHROME_EVENTS.get(), 2);
        // No Git tab: after the first page
        assert_eq!(g::gtk_notebook_page_num(nb, (*app).welcome_page.ptr()), 1);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 1);
        let focus = g::gtk_window_get_focus(w.win.cast());
        assert!(!focus.is_null() && g::gtk_widget_is_ancestor(focus, (*app).welcome_page.ptr()) != 0);
        assert!(has_text(app, "Welcome to LookinFiles"));
        assert!(has_text(app, "Essential shortcuts (Vim)"));
        assert!(has_text(app, "j / k"));
        assert!(has_text(app, "Vim's keys: hjkl"));
        // Shown again: the same page
        let page = (*app).welcome_page.ptr();
        g::gtk_notebook_set_current_page(nb, 0);
        welcome_tab_show(app_static(app));
        settle();
        assert!((*app).welcome_page.ptr() == page);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 3);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 1);
        // Org-mode: the Emacs keys, once mapped again
        (*app).default_editor_mode.set(EDITOR_MODE_ORGMODE);
        g::gtk_notebook_set_current_page(nb, 0);
        settle();
        g::gtk_notebook_set_current_page(nb, 1);
        settle();
        assert!(has_text(app, "Essential shortcuts (Emacs)"));
        assert!(has_text(app, "C-x C-f"));
        assert!(!has_text(app, "j / k"));
        (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
        g::gtk_notebook_set_current_page(nb, 0);
        settle();
        g::gtk_notebook_set_current_page(nb, 1);
        settle();
        assert!(has_text(app, "Essential shortcuts (Notepad)"));
        assert!(has_text(app, "Ctrl+P"));
        // close_shown: not when another page is current
        g::gtk_notebook_set_current_page(nb, 2);
        settle();
        assert!(welcome_tab_close_shown(app) == 0);
        g::gtk_notebook_set_current_page(nb, 1);
        settle();
        // Nor when the page is current but not mapped (viewer hidden)
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        settle();
        assert!(welcome_tab_close_shown(app) == 0);
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 1);
        settle();
        assert!(welcome_tab_close_shown(app) != 0);
        assert!((*app).welcome_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 2);
        assert!(welcome_tab_close_shown(app) == 0);
    }
    world_free(&w);
}

fn close() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = nb_of(app);
    // SAFETY (the calls and reads of the case): the world's AppData and widgets
    unsafe {
        welcome_tab_show(app_static(app));
        settle();
        // The Close button of the header
        let bar = g::gtk_widget_get_first_child((*app).welcome_page.ptr());
        gobject::g_signal_emit_by_name(g::gtk_widget_get_last_child(bar).cast(), c"clicked".as_ptr());
        settle();
        assert!((*app).welcome_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 2);
        // A middle click on the tab label
        welcome_tab_show(app_static(app));
        settle();
        let label = g::gtk_notebook_get_tab_label(nb, (*app).welcome_page.ptr());
        let ctls = g::gtk_widget_observe_controllers(label);
        for k in 0..gio::g_list_model_get_n_items(ctls) {
            let c = gio::g_list_model_get_item(ctls, k);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 2.0f64, 2.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctls.cast());
        settle();
        assert!((*app).welcome_page.ptr().is_null());
    }
    world_free(&w);
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let nb = nb_of(app);
    // SAFETY (the calls and reads of the case): the world's AppData and widgets
    unsafe {
        welcome_tab_show(app_static(app));
        settle();
        let page = (*app).welcome_page.ptr();
        let ws0 = &mut (&mut (*app).workspaces)[0] as *mut _;
        let ws1 = &mut (&mut (*app).workspaces)[1] as *mut _;
        welcome_tab_workspace_hidden(app, ws0);
        assert!((*app).welcome_page.ptr().is_null());
        assert!((*ws0).welcome_page.ptr() == page);
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 2);
        welcome_tab_workspace_shown(app, ws1);
        assert!((*app).welcome_page.ptr().is_null());
        welcome_tab_workspace_shown(app, ws0);
        assert!((*app).welcome_page.ptr() == page);
        assert!((*ws0).welcome_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_page_num(nb, page), 1);
        // Another workspace removed: the tab stays; the current one: it goes
        (*app).current_ws.set(0);
        welcome_tab_workspace_removed(app, ws1);
        assert!((*app).welcome_page.ptr() == page);
        welcome_tab_workspace_removed(app, ws0);
        assert!((*app).welcome_page.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 2);
        welcome_tab_workspace_hidden(app, null_mut());
        welcome_tab_workspace_shown(null_mut(), ws0);
    }
    world_free(&w);
}
