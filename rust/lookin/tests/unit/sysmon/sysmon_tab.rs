//! sysmon_tab: the tab opened after the help and search pages, shown and
//! focused, the preview panel shown with it; the cards filled after the
//! first reading; closed by sysmon_tab_close_shown() only when shown, by its
//! close button and by a middle click on its label; a workspace switch
//! putting it aside and back, a workspace removed dropping it. Needs a
//! display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, iterate, setenv, Suite};
use glib::ffi::g_usleep;
use glib::gobject_ffi::{g_object_unref, g_signal_emit_by_name, g_type_check_instance_is_a, GTypeInstance};
use gtk4::ffi as g;
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::core::sysstat_host::sysstat_host_available;
use lookin::sysmon::sysmon_tab::{
    sysmon_tab_close_shown, sysmon_tab_is_open, sysmon_tab_show, sysmon_tab_workspace_hidden, sysmon_tab_workspace_removed,
    sysmon_tab_workspace_shown,
};
use std::ffi::CStr;
use std::ptr::{addr_of_mut, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "sysmon_tab",
    display: true,
    cases: &[("open", open), ("close", close), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            // SAFETY: a plain sleep
            unsafe { g_usleep(1000) };
        }
    }
}

struct World {
    app: *mut AppData,
    win: *mut g::GtkWidget,
}

fn nb(app: *mut AppData) -> *mut g::GtkNotebook {
    // SAFETY: the world's AppData
    unsafe { (*app).notebook.ptr().cast() }
}

fn page(app: *mut AppData) -> *mut g::GtkWidget {
    // SAFETY: the world's AppData
    unsafe { (*app).sysmon_page.ptr() }
}

/// Workspace k of the AppData
fn ws(app: *mut AppData, k: usize) -> *mut VirtualLayout {
    // SAFETY: the world's AppData; k < MAX_VIRTUAL_LAYOUTS
    unsafe { (addr_of_mut!((*app).workspaces) as *mut VirtualLayout).add(k) }
}

fn ws_page(app: *mut AppData, k: usize) -> *mut g::GtkWidget {
    // SAFETY: a workspace of the world's AppData
    unsafe { (*ws(app, k)).sysmon_page.ptr() }
}

fn world_new() -> World {
    // SAFETY: a zeroed AppData (g_new0) and the widgets of its window
    unsafe {
        let app = crate::support::app::app_new();
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        let n = nb(app);
        g::gtk_notebook_append_page(n, g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        (*app).help_page.set_ptr(g::gtk_label_new(c"help".as_ptr()));
        g::gtk_notebook_append_page(n, (*app).help_page.ptr(), g::gtk_label_new(c"Help".as_ptr()));
        g::gtk_notebook_append_page(n, g::gtk_label_new(c"other".as_ptr()), g::gtk_label_new(c"Other".as_ptr()));
        (*app).num_workspaces.set(2);
        (*app).current_ws.set(0);
        let win = window((*app).viewer_box.ptr());
        g::gtk_window_set_default_size(win.cast(), 1100, 800);
        (*app).window.set_ptr(win.cast());
        World { app, win }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's AppData and window
    unsafe {
        for k in 0..2 {
            sysmon_tab_workspace_removed(w.app, ws(w.app, k));
        }
        g::gtk_window_destroy(w.win.cast());
    }
    spin(50);
}

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { g_type_check_instance_is_a(w as *mut GTypeInstance, t) != 0 }
}

fn label_text(w: *mut g::GtkWidget) -> String {
    // SAFETY: a live label; its text copied
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("").to_string()
}

fn children(w: *mut g::GtkWidget) -> Vec<*mut g::GtkWidget> {
    let mut v = Vec::new();
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            v.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    v
}

fn has_text(w: *mut g::GtkWidget, text: &str) -> bool {
    // SAFETY: GType of GtkLabel
    if is_a(w, unsafe { g::gtk_label_get_type() }) && label_text(w).contains(text) {
        return true;
    }
    children(w).into_iter().any(|c| has_text(c, text))
}

fn find_class(w: *mut g::GtkWidget, cls: &CStr) -> *mut g::GtkWidget {
    // SAFETY: a live widget; a C string
    if unsafe { g::gtk_widget_has_css_class(w, cls.as_ptr()) } != 0 {
        return w;
    }
    children(w).into_iter().map(|c| find_class(c, cls)).find(|f| !f.is_null()).unwrap_or(null_mut())
}

fn tooltip<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live widget; its tooltip read at once
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }
}

fn find_tooltip(w: *mut g::GtkWidget, tip: &str) -> *mut g::GtkWidget {
    if tooltip(w) == Some(tip) {
        return w;
    }
    children(w).into_iter().map(|c| find_tooltip(c, tip)).find(|f| !f.is_null()).unwrap_or(null_mut())
}

fn is_open(app: *mut AppData) -> bool {
    // SAFETY: NULL or the world's AppData
    unsafe { sysmon_tab_is_open(app) != 0 }
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: NULL or the world's AppData
    unsafe { sysmon_tab_close_shown(app) != 0 }
}

fn show(app: *mut AppData) {
    // SAFETY: NULL or the world's AppData
    unsafe { sysmon_tab_show(app) };
}

fn open() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let n = nb(app);
    // SAFETY: widgets of the world
    unsafe {
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        assert!(!is_open(app));
        assert!(!close_shown(app)); // nothing to close
        show(app);
        spin(50);
        assert!(is_open(app));
        assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
        assert!(!page(app).is_null());
        // After the help page, before the others
        assert_eq!(g::gtk_notebook_page_num(n, page(app)), 2);
        assert_eq!(g::gtk_notebook_get_current_page(n), 2);
        assert!(g::gtk_widget_has_css_class(page(app), c"sysmon".as_ptr()) != 0);
        assert!(has_text(page(app), "System Monitor"));
        // Shown again: the same page
        let p = page(app);
        g::gtk_notebook_set_current_page(n, 0);
        show(app);
        assert!(page(app) == p);
        assert_eq!(g::gtk_notebook_get_n_pages(n), 4);
        assert_eq!(g::gtk_notebook_get_current_page(n), 2);
        // The cards after the first reading
        let end = Instant::now() + Duration::from_secs(6);
        while !has_text(page(app), "cores") && Instant::now() < end {
            spin(50);
        }
        let title = find_class(page(app), c"sysmon-card-title");
        assert_eq!(label_text(title), "CPU");
        let card = g::gtk_widget_get_parent(g::gtk_widget_get_parent(g::gtk_widget_get_parent(title)));
        let next = g::gtk_widget_get_next_sibling(card); // the memory card's flow box child
        assert_eq!(label_text(find_class(next, c"sysmon-card-title")), "Memory");
        assert!(has_text(page(app), " cores, busiest at ") || has_text(page(app), " core, busiest at "));
        // The swap bar: its colour class depends on the machine's swap use
        let swap = find_tooltip(page(app), "Swap in use");
        assert!(is_a(swap, g::gtk_level_bar_get_type()));
        let value = find_class(page(app), c"sysmon-card-value");
        assert!(!value.is_null());
        assert!(label_text(value).ends_with('%'));
    }
    world_free(&w);
}

fn middle_click(label: *mut g::GtkWidget) {
    // SAFETY: a live widget; its controllers listed then released
    unsafe {
        let list = g::gtk_widget_observe_controllers(label);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i) as *mut g::GtkEventController;
            if g_type_check_instance_is_a(c as *mut GTypeInstance, g::gtk_gesture_click_get_type()) != 0
                && g::gtk_gesture_single_get_button(c.cast()) == gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as u32
            {
                g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1i32, 2.0f64, 2.0f64);
            }
            g_object_unref(c.cast());
        }
        g_object_unref(list.cast());
    }
}

fn close() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let n = nb(app);
    // SAFETY: widgets of the world
    unsafe {
        // Not shown: close_shown leaves it
        show(app);
        g::gtk_notebook_set_current_page(n, 0);
        assert!(!close_shown(app));
        assert!(is_open(app));
        // Shown: closed
        g::gtk_notebook_set_current_page(n, 2);
        assert!(close_shown(app));
        assert!(!is_open(app));
        assert!(page(app).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(n), 3);
        // The close button: the header's last child
        show(app);
        let header = g::gtk_widget_get_first_child(page(app));
        assert!(g::gtk_widget_has_css_class(header, c"sysmon-header".as_ptr()) != 0);
        let button = g::gtk_widget_get_last_child(header);
        assert_eq!(tooltip(button), Some("Close System Monitor"));
        g_signal_emit_by_name(button.cast(), c"clicked".as_ptr());
        spin(30);
        assert!(!is_open(app));
        // A middle click on the tab's label
        show(app);
        middle_click(g::gtk_notebook_get_tab_label(n, page(app)));
        spin(30);
        assert!(!is_open(app));
        show(null_mut());
        assert!(!is_open(null_mut()));
        assert!(!close_shown(null_mut()));
    }
    world_free(&w);
}

fn workspaces() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let n = nb(app);
    // SAFETY: widgets and workspaces of the world
    unsafe {
        show(app);
        let p = page(app);
        // Workspace 0 left: the tab put aside
        sysmon_tab_workspace_hidden(app, ws(app, 0));
        assert!(!is_open(app));
        assert!(ws_page(app, 0) == p);
        assert_eq!(g::gtk_notebook_get_n_pages(n), 3);
        // Workspace 1 shown: no tab; its own one opened, then put aside
        sysmon_tab_workspace_shown(app, ws(app, 1));
        assert!(!is_open(app));
        show(app);
        let other = page(app);
        assert!(other != p);
        sysmon_tab_workspace_hidden(app, ws(app, 1));
        assert!(ws_page(app, 1) == other);
        // Workspace 0 back: its tab back, in its place
        sysmon_tab_workspace_shown(app, ws(app, 0));
        assert!(page(app) == p);
        assert!(ws_page(app, 0).is_null());
        assert_eq!(g::gtk_notebook_page_num(n, p), 2);
        // Workspace 1 removed: its tab goes
        sysmon_tab_workspace_removed(app, ws(app, 1));
        assert!(ws_page(app, 1).is_null());
        assert!(is_open(app));
    }
    world_free(&w);
}
