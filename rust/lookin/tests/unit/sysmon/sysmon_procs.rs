//! sysmon_procs: the columns, the rows of a reading sorted by CPU
//! (descending, ties by memory then PID), kept by PID from one reading to
//! the next (the selection follows its row), a PID listed twice shown once,
//! the processes gone; the filter by words and by values (a row kept for a
//! few readings once its values no longer match, or while it is selected),
//! the counts; the page size. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use glib::ffi::{g_free, g_malloc0, g_ptr_array_add, g_ptr_array_new_with_free_func, g_ptr_array_unref, g_strdup, g_usleep, gpointer, GPtrArray};
use glib::gobject_ffi::{g_type_check_instance_is_a, g_type_name_from_instance, GTypeInstance};
use gtk4::ffi as g;
use lookin::core::app_types::AppData;
use lookin::core::sysstat::SysProc;
use lookin::sysmon::sysmon_procs::{
    sysmon_procs_counts, sysmon_procs_filtered, sysmon_procs_new, sysmon_procs_set_filter, sysmon_procs_set_page_size, sysmon_procs_update,
    sysmon_procs_view,
};
use std::ffi::{c_char, c_uint};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "sysmon_procs",
    display: true,
    cases: &[("rows", rows_case), ("filter", filter), ("pinned", pinned), ("page_size", page_size), ("ties", ties)],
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

/// Add a process to list; returns it
fn add(list: *mut GPtrArray, pid: i32, name: &str, user: &str, cpu: f64, pages: u64, threads: u32) -> *mut SysProc {
    let (n, u) = (cstr(name), cstr(user));
    // SAFETY: a zeroed SysProc (g_new0), owned by the list
    unsafe {
        let p = g_malloc0(std::mem::size_of::<SysProc>()) as *mut SysProc;
        (*p).pid = pid;
        (*p).name = g_strdup(n.as_ptr());
        (*p).user = g_strdup(u.as_ptr());
        (*p).cpu_percent = cpu;
        (*p).rss_pages = pages;
        (*p).threads = threads;
        (*p).state = b'S' as c_char;
        g_ptr_array_add(list, p.cast());
        p
    }
}

unsafe extern "C" fn free_proc(data: gpointer) {
    let p = data as *mut SysProc;
    // SAFETY: a SysProc of add()
    unsafe {
        g_free((*p).name.cast());
        g_free((*p).user.cast());
        g_free(p.cast());
    }
}

fn list_new() -> *mut GPtrArray {
    // SAFETY: a new array freeing its SysProcs
    unsafe { g_ptr_array_new_with_free_func(Some(free_proc)) }
}

fn is_label(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g_type_check_instance_is_a(w as *mut GTypeInstance, g::gtk_label_get_type()) != 0 }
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

/// The rows on screen, "name/pid/cpu" joined by spaces
fn collect(w: *mut g::GtkWidget, s: &mut String) {
    // SAFETY: a live widget; its type name is static
    let type_name = unsafe { borrowed(g_type_name_from_instance(w as *mut GTypeInstance)) };
    // SAFETY: a live widget
    if type_name == Some("GtkColumnViewRowWidget") && unsafe { g::gtk_widget_get_child_visible(w) } != 0 {
        let mut row = String::new();
        let mut col = 0;
        for cell in children(w) {
            // SAFETY: a live cell
            let mut label = unsafe { g::gtk_widget_get_first_child(cell) };
            while !label.is_null() && !is_label(label) {
                // SAFETY: a live widget
                label = unsafe { g::gtk_widget_get_first_child(label) };
            }
            if label.is_null() {
                continue;
            }
            if col == 0 || col == 1 || col == 3 {
                if !row.is_empty() {
                    row.push('/');
                }
                row.push_str(&label_text(label));
            }
            col += 1;
        }
        if !row.is_empty() && !row.starts_with("Process/") {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(&row);
        }
        return;
    }
    for c in children(w) {
        collect(c, s);
    }
}

fn view(procs: *mut g::GtkWidget) -> *mut g::GtkWidget {
    // SAFETY: NULL or a live process list
    unsafe { sysmon_procs_view(procs) }
}

fn rows(procs: *mut g::GtkWidget) -> String {
    spin(80);
    let mut s = String::new();
    collect(view(procs), &mut s);
    s
}

fn counts(procs: *mut g::GtkWidget) -> (c_uint, c_uint) {
    let (mut s, mut t) = (0, 0);
    // SAFETY: NULL or a live process list; outputs of ours
    unsafe { sysmon_procs_counts(procs, &mut s, &mut t) };
    (s, t)
}

fn shown(procs: *mut g::GtkWidget) -> c_uint {
    let mut n = 0;
    // SAFETY: a live process list; NULL total allowed
    unsafe { sysmon_procs_counts(procs, &mut n, null_mut()) };
    n
}

fn update(procs: *mut g::GtkWidget, list: *mut GPtrArray) {
    // SAFETY: NULL or a live process list; NULL or a list of SysProc, unreffed
    unsafe {
        sysmon_procs_update(procs, list);
        if !list.is_null() {
            g_ptr_array_unref(list);
        }
    }
}

fn set_filter(procs: *mut g::GtkWidget, text: Option<&str>) {
    let t = text.map(cstr);
    // SAFETY: NULL or a live process list; NULL or a C string
    unsafe { sysmon_procs_set_filter(procs, t.as_ref().map_or(null(), |t| t.as_ptr())) };
}

fn filtered(procs: *mut g::GtkWidget) -> bool {
    // SAFETY: NULL or a live process list
    unsafe { sysmon_procs_filtered(procs) != 0 }
}

fn page_size_set(procs: *mut g::GtkWidget, size: u64) {
    // SAFETY: NULL or a live process list
    unsafe { sysmon_procs_set_page_size(procs, size) };
}

/// A process list in a window of the test
fn new_procs() -> (*mut g::GtkWidget, *mut g::GtkWidget) {
    // SAFETY: a zeroed AppData (g_new0, kept: the list may point at it); a
    // window holding the list
    unsafe {
        let app = g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let procs = sysmon_procs_new(app);
        let win = window(procs);
        (procs, win)
    }
}

fn selection(procs: *mut g::GtkWidget) -> *mut g::GtkSingleSelection {
    // SAFETY: the list's column view; its model is a GtkSingleSelection
    unsafe { g::gtk_column_view_get_model(view(procs).cast()).cast() }
}

fn destroy(win: *mut g::GtkWidget) {
    // SAFETY: the case's window
    unsafe { g::gtk_window_destroy(win.cast()) };
    spin(30);
}

fn rows_case() {
    if no_display() {
        return;
    }
    let (procs, win) = new_procs();
    // SAFETY: the case's window and list
    unsafe {
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        let v = view(procs);
        assert!(g_type_check_instance_is_a(v as *mut GTypeInstance, g::gtk_column_view_get_type()) != 0);
        assert!(gtk4::gio::ffi::g_list_model_get_n_items(g::gtk_column_view_get_columns(v.cast())) >= 6);
    }
    page_size_set(procs, 1000);
    page_size_set(procs, 0); // refused
    let list = list_new();
    add(list, 10, "bash", "alice", 5.0, 3, 1);
    add(list, 20, "make", "bob", 50.0, 1, 4);
    add(list, 30, "cc", "bob", 5.0, 9, 2);
    add(list, 20, "make", "bob", 50.0, 1, 4); // listed twice
    update(procs, list);
    // By CPU descending, then memory
    assert_eq!(rows(procs), "make/20/50.0 cc/30/5.0 bash/10/5.0");
    assert_eq!(counts(procs), (3, 3));
    // Select cc; the next reading moves it first and drops bash
    let sel = selection(procs);
    // SAFETY: the list's selection
    let item = unsafe {
        g::gtk_single_selection_set_selected(sel, 1);
        g::gtk_single_selection_get_selected_item(sel)
    };
    let list = list_new();
    add(list, 20, "make", "bob", 1.0, 1, 4);
    add(list, 30, "cc", "bob", 80.0, 9, 2);
    add(list, 40, "ld", "root", 3.0, 2, 1);
    update(procs, list);
    assert_eq!(rows(procs), "cc/30/80.0 ld/40/3.0 make/20/1.0");
    // SAFETY: the list's selection
    unsafe {
        assert!(g::gtk_single_selection_get_selected_item(sel) == item);
        assert_eq!(g::gtk_single_selection_get_selected(sel), 0);
    }
    // Memory in bytes of the page size
    let mut t = 0;
    // SAFETY: a live list; NULL shown allowed
    unsafe { sysmon_procs_counts(procs, null_mut(), &mut t) };
    assert_eq!(t, 3);
    // An empty reading empties it; NULL changes nothing
    update(procs, null_mut());
    update(procs, list_new());
    assert_eq!(shown(procs), 0);
    destroy(win);
}

fn filter() {
    if no_display() {
        return;
    }
    let (procs, win) = new_procs();
    // every row on screen, whatever the fonts
    // SAFETY: the case's window
    unsafe { g::gtk_window_set_default_size(win.cast(), 800, 600) };
    let list = list_new();
    add(list, 10, "bash", "alice", 5.0, 3, 1);
    add(list, 20, "make", "bob", 50.0, 1, 4);
    add(list, 30, "Bash", "root", 20.0, 9, 2);
    update(procs, list);
    assert!(!filtered(procs));
    set_filter(procs, Some("BASH"));
    assert!(filtered(procs));
    assert_eq!(shown(procs), 2);
    set_filter(procs, Some("bash root"));
    assert_eq!(shown(procs), 1);
    set_filter(procs, Some("20"));
    assert_eq!(rows(procs), "make/20/50.0");
    set_filter(procs, Some("cpu>10"));
    assert_eq!(rows(procs), "make/20/50.0 Bash/30/20.0");
    // Bash drops under 10: kept for a few readings, then hidden
    for i in 0..4 {
        let list = list_new();
        add(list, 10, "bash", "alice", 5.0, 3, 1);
        add(list, 20, "make", "bob", 50.0, 1, 4);
        add(list, 30, "Bash", "root", 2.0, 9, 2);
        update(procs, list);
        assert_eq!(shown(procs), if i < 2 { 2 } else { 1 });
    }
    assert_eq!(counts(procs).1, 3);
    // A rename makes a row match
    let list = list_new();
    add(list, 10, "bash", "alice", 5.0, 3, 1);
    add(list, 20, "make", "bob", 50.0, 1, 4);
    add(list, 30, "Bash", "root", 2.0, 9, 2);
    update(procs, list);
    set_filter(procs, Some("ninja"));
    assert_eq!(shown(procs), 0);
    let list = list_new();
    add(list, 20, "ninja", "bob", 50.0, 1, 4);
    update(procs, list);
    assert_eq!(shown(procs), 1);
    // Blank or NULL: every process
    set_filter(procs, Some("  "));
    assert!(!filtered(procs));
    set_filter(procs, None);
    assert_eq!(shown(procs), 1);
    // NULL refused
    assert!(view(null_mut()).is_null());
    assert!(!filtered(null_mut()));
    let (s, t) = counts(null_mut());
    assert_eq!(s + t, 0);
    set_filter(null_mut(), Some("x"));
    update(null_mut(), null_mut());
    page_size_set(null_mut(), 1);
    destroy(win);
}

/// The selected row stays shown once its values no longer match
fn pinned() {
    if no_display() {
        return;
    }
    let (procs, win) = new_procs();
    let sel = selection(procs);
    let list = list_new();
    add(list, 10, "bash", "alice", 50.0, 3, 1);
    add(list, 20, "make", "bob", 40.0, 1, 4);
    update(procs, list);
    set_filter(procs, Some("cpu>10"));
    // SAFETY: the list's selection
    unsafe { g::gtk_single_selection_set_selected(sel, 1) }; // make
    for _ in 0..5 {
        let list = list_new();
        add(list, 10, "bash", "alice", 50.0, 3, 1);
        add(list, 20, "make", "bob", 1.0, 1, 4);
        update(procs, list);
        assert_eq!(shown(procs), 2);
    }
    // Unselected: it goes at the next reading
    // SAFETY: the list's selection
    unsafe { g::gtk_single_selection_set_selected(sel, g::GTK_INVALID_LIST_POSITION) };
    let list = list_new();
    add(list, 10, "bash", "alice", 50.0, 3, 1);
    add(list, 20, "make", "bob", 1.0, 1, 4);
    update(procs, list);
    assert_eq!(shown(procs), 1);
    destroy(win);
}

fn page_size() {
    if no_display() {
        return;
    }
    let (procs, win) = new_procs();
    page_size_set(procs, 1000);
    let list = list_new();
    add(list, 10, "big", "alice", 1.0, 3000, 1);
    update(procs, list);
    set_filter(procs, Some("mem>2M"));
    assert_eq!(shown(procs), 1);
    set_filter(procs, Some("mem>4M"));
    assert_eq!(shown(procs), 0);
    destroy(win);
}

fn has_label(w: *mut g::GtkWidget, text: &str) -> bool {
    // SAFETY: a live widget
    if is_label(w) && unsafe { g::gtk_widget_get_child_visible(w) } != 0 && label_text(w) == text {
        return true;
    }
    children(w).into_iter().any(|c| has_label(c, text))
}

/// Equal CPU: ordered by memory, then by PID (descending, as the CPU);
/// a lower-case 't' is stopped
fn ties() {
    if no_display() {
        return;
    }
    let (procs, win) = new_procs();
    // every row on screen, whatever the fonts
    // SAFETY: the case's window
    unsafe { g::gtk_window_set_default_size(win.cast(), 800, 600) };
    let list = list_new();
    add(list, 30, "a", "alice", 5.0, 10000, 1);
    add(list, 10, "b", "alice", 5.0, 20000, 1);
    add(list, 20, "c", "alice", 5.0, 20000, 1);
    let d = add(list, 40, "d", "alice", 9.0, 5000, 1);
    // SAFETY: a SysProc of the list
    unsafe { (*d).state = b't' as c_char };
    page_size_set(procs, 1);
    update(procs, list);
    let r = rows(procs);
    eprintln!("ties: {r}");
    assert!(r.starts_with("d/40/9.0 c/20/5.0 b/10/5.0"));
    assert_eq!(rows(procs), r);
    if has_label(view(procs), "Sleeping") {
        assert!(has_label(view(procs), "Stopped"));
    }
    // A page of 1 byte (set before the reading): the memory is the page count
    set_filter(procs, Some("mem>15K"));
    assert_eq!(shown(procs), 2);
    destroy(win);
}
