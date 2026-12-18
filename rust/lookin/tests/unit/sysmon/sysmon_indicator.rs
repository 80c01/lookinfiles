//! sysmon_indicator: the pill built (classes, tooltip, "–" before a
//! reading, shown where /proc is), a reading after the 2 s tick (frozen:
//! none), a click opening the System Monitor tab and a second one closing
//! it, sync lighting the pill while the tab is open. Needs a display:
//! skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, iterate, setenv, skip, unsetenv, Suite};
use glib::ffi::{g_free, g_malloc0, g_usleep};
use glib::gobject_ffi::{g_object_ref_sink, g_object_unref, g_signal_emit_by_name};
use gtk4::ffi as g;
use lookin::core::app_types::AppData;
use lookin::core::sysstat_host::sysstat_host_available;
use lookin::sysmon::sysmon_indicator::{sysmon_indicator_new, sysmon_indicator_sync};
use lookin::sysmon::sysmon_tab::sysmon_tab_is_open;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "sysmon_indicator",
    display: true,
    cases: &[("built", built), ("reading", reading), ("click", click)],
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

fn value_label(ind: *mut g::GtkWidget) -> *mut g::GtkWidget {
    // SAFETY: the indicator, a button holding a box
    unsafe {
        let b = g::gtk_button_get_child(ind.cast());
        g::gtk_widget_get_last_child(b)
    }
}

fn label_text(l: *mut g::GtkWidget) -> String {
    // SAFETY: a live label; its text copied
    unsafe { borrowed(g::gtk_label_get_text(l.cast())) }.unwrap_or("").to_string()
}

fn has_class(w: *mut g::GtkWidget, class: &std::ffi::CStr) -> bool {
    // SAFETY: a live widget; a C string
    unsafe { g::gtk_widget_has_css_class(w, class.as_ptr()) != 0 }
}

fn tooltip(w: *mut g::GtkWidget) -> String {
    // SAFETY: a live widget; its tooltip copied
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.unwrap_or("").to_string()
}

fn new_app() -> *mut AppData {
    // SAFETY: a zeroed AppData (g_new0), freed by the case
    unsafe { g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData }
}

fn emit_clicked(w: *mut g::GtkWidget) {
    // SAFETY: a live button; "clicked" takes no argument
    unsafe { g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn built() {
    if no_display() {
        return;
    }
    setenv("LOOKIN_SYSMON_FROZEN", "1");
    let app = new_app();
    // SAFETY: the zeroed AppData; the indicator sunk, unreffed at the end
    let ind = unsafe { sysmon_indicator_new(app) };
    // SAFETY: a floating widget of ours
    unsafe { g_object_ref_sink(ind.cast()) };
    assert!(has_class(ind, c"status-pill"));
    assert!(has_class(ind, c"sysmon-indicator"));
    // SAFETY: a live widget
    unsafe {
        assert!(g::gtk_widget_get_focusable(ind) == 0);
        assert_eq!(g::gtk_widget_get_visible(ind) != 0, sysstat_host_available());
    }
    let value = value_label(ind);
    assert_eq!(label_text(value), "–");
    assert!(has_class(value, c"sysmon-indicator-value"));
    // SAFETY: a live label
    assert_eq!(unsafe { g::gtk_label_get_width_chars(value.cast()) }, 4);
    assert_eq!(tooltip(ind), "System Monitor: CPU, memory, disks, network and processes");
    // Frozen: nothing read
    spin(2200);
    assert_eq!(label_text(value), "–");
    // SAFETY: NULL indicator allowed; the AppData; then ours freed
    unsafe {
        sysmon_indicator_sync(null_mut(), app);
        g_object_unref(ind.cast());
        g_free(app.cast());
    }
}

fn reading() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        skip("no /proc");
        return;
    }
    unsetenv("LOOKIN_SYSMON_FROZEN");
    let app = new_app();
    // SAFETY: the zeroed AppData; the indicator sunk, unreffed at the end
    let ind = unsafe { sysmon_indicator_new(app) };
    // SAFETY: a floating widget of ours
    unsafe { g_object_ref_sink(ind.cast()) };
    let value = value_label(ind);
    assert_eq!(label_text(value), "–");
    // The first reading, 2 s after it is made (later on a loaded machine)
    let end = Instant::now() + Duration::from_secs(6);
    while !label_text(value).ends_with('%') && Instant::now() < end {
        spin(50);
    }
    assert!(label_text(value).ends_with('%'));
    let tip = tooltip(ind);
    assert!(tip.starts_with("CPU "));
    assert!(tip.ends_with("\nClick: System Monitor"));
    assert!(tip.contains(" CPUs) · "));
    // SAFETY: ours: its timer goes with it
    unsafe { g_object_unref(ind.cast()) };
    spin(2100);
    // SAFETY: the AppData of ours
    unsafe { g_free(app.cast()) };
}

fn notebook(app: *mut AppData) -> *mut g::GtkNotebook {
    // SAFETY: the case's AppData
    unsafe { (*app).notebook.cast() }
}

fn tab_open(app: *mut AppData) -> bool {
    // SAFETY: the case's AppData
    unsafe { sysmon_tab_is_open(app) != 0 }
}

fn click() {
    if no_display() {
        return;
    }
    setenv("LOOKIN_SYSMON_FROZEN", "1");
    let app = new_app();
    // SAFETY: widgets of the case's window; the zeroed AppData (kept: the
    // window's widgets may point at it)
    unsafe {
        let outer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let ind = sysmon_indicator_new(app);
        g::gtk_box_append(outer.cast(), ind);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_widget_set_vexpand((*app).notebook, 1);
        g::gtk_notebook_append_page(notebook(app), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_box_append(outer.cast(), (*app).notebook);
        let win = window(outer);
        (*app).window = win.cast();
        sysmon_indicator_sync(ind, app);
        assert!(!has_class(ind, c"pill-active"));
        emit_clicked(ind);
        spin(100);
        assert!(tab_open(app));
        assert_eq!(g::gtk_notebook_get_n_pages(notebook(app)), 2);
        sysmon_indicator_sync(ind, app);
        assert!(has_class(ind, c"pill-active"));
        // Shown: a click closes it
        emit_clicked(ind);
        spin(100);
        assert!(!tab_open(app));
        sysmon_indicator_sync(ind, app);
        assert!(!has_class(ind, c"pill-active"));
        // Open but not shown: a click shows it
        emit_clicked(ind);
        spin(100);
        g::gtk_notebook_set_current_page(notebook(app), 0);
        spin(50);
        emit_clicked(ind);
        spin(100);
        assert!(tab_open(app));
        assert_eq!(g::gtk_notebook_get_current_page(notebook(app)), 1);
        g::gtk_window_destroy(win.cast());
        spin(50);
    }
}
