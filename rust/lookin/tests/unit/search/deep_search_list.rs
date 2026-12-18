//! Unit tests of deep_search_list (rust/lookin/src/search/deep_search_list.rs):
//! the results of the Deep Search tab in a sorted column view: the name and
//! the folder below the one searched, the content columns only with a
//! content; a range of sizes and days shows only the files in it; sorting
//! by a column; Enter shows a result in the explorer, Ctrl+Enter opens it,
//! Space and preview_selected() preview it (asked), a selection previews it
//! (not asked); the right-click menu; a reset empties the list.
//! Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::search::deep_search::{deep_hit_free, DeepHit};
use lookin::search::deep_search_charts::DeepSearchRange;
use lookin::search::deep_search_list::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_list",
    display: true,
    cases: &[("rows", rows), ("range", range), ("sort_and_keys", sort_and_keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe fn calls<'a>(data: *mut c_void) -> &'a mut String {
    &mut *(data as *mut String)
}

unsafe extern "C" fn on_reveal(data: *mut c_void, path: *const c_char) {
    calls(data).push_str(&format!("[reveal {}]", borrowed(path).unwrap()));
}

unsafe extern "C" fn on_open(data: *mut c_void, path: *const c_char, line: c_int, column: c_int) {
    calls(data).push_str(&format!("[open {} {line} {column}]", borrowed(path).unwrap()));
}

unsafe extern "C" fn on_preview(data: *mut c_void, path: *const c_char, line: c_int, asked: glib::gboolean) {
    calls(data).push_str(&format!("[preview {} {line} {asked}]", borrowed(path).unwrap()));
}

struct World {
    app: *mut AppData,
    win: W,
    list: W,
    view: W,
    calls: Box<String>,
}

fn world_new() -> World {
    let mut calls = Box::new(String::new());
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave; the calls box outlives the list
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        let h = Handlers { reveal: Some(on_reveal), open: Some(on_open), preview: Some(on_preview),
                           data: (&mut *calls as *mut String).cast() };
        let list = deep_search_list_new(app, &h);
        let view = deep_search_list_view(list);
        let win = window(list);
        g::gtk_window_set_default_size(win.cast(), 1000, 500);
        (*app).window = win.cast();
        World { app, win, list, view, calls }
    }
}

fn world_free(w: World) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(30);
    // SAFETY: the app, no longer used
    unsafe { drop(Box::from_raw(w.app)) };
}

fn hit(path: &str, size: u64, mtime: i64, matches: c_uint, text: Option<&str>, line: c_int) -> *mut DeepHit {
    let p = cstr(path);
    let t = text.map(cstr);
    // SAFETY: a zeroed DeepHit is what g_new0() gave; freed by deep_hit_free
    unsafe {
        let h = glib::g_malloc0(std::mem::size_of::<DeepHit>()) as *mut DeepHit;
        (*h).path = glib::g_strdup(p.as_ptr());
        (*h).size = size;
        (*h).mtime = mtime;
        (*h).matches = matches;
        (*h).text = glib::g_strdup(t.as_ref().map_or(null(), |t| t.as_ptr()));
        (*h).line = line;
        (*h).column = 4;
        (*h).length = 2;
        h
    }
}

fn local_time(y: c_int, m: c_int, d: c_int) -> i64 {
    // SAFETY: a new date, released here
    unsafe {
        let t = glib::g_date_time_new_local(y, m, d, 12, 0, 0.0);
        let u = glib::g_date_time_to_unix(t);
        glib::g_date_time_unref(t);
        u
    }
}

fn fill(w: &World, content: bool) {
    // SAFETY: the world's list; a new array it takes
    unsafe {
        deep_search_list_reset(w.list, c"/r".as_ptr(), content as c_int);
        let hits = glib::g_ptr_array_new_with_free_func(Some(deep_hit_free));
        glib::g_ptr_array_add(hits, hit("/r/b.txt", 5000, local_time(2024, 3, 2), 3, Some("  int beta"), 7).cast());
        glib::g_ptr_array_add(hits, hit("/r/sub/a.c", 10, local_time(2024, 3, 1), 1, Some("alpha"), 0).cast());
        glib::g_ptr_array_add(hits, hit("/r/sub/deep/c.md", 200000, local_time(2023, 1, 1), 0, None, -1).cast());
        let dir = hit("/r/sub", 0, local_time(2024, 3, 1), 0, None, -1);
        (*dir).is_dir = 1;
        glib::g_ptr_array_add(hits, dir.cast());
        deep_search_list_add(w.list, hits); // taken
    }
    spin(50);
}

/// The texts of the view's labels, in order, between "|"
fn texts(w: W, out: &mut String) {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0 && g::gtk_widget_get_mapped(w) != 0 {
            out.push_str(borrowed(g::gtk_label_get_text(w.cast())).unwrap());
            out.push('|');
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            texts(c, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn selection(w: &World) -> *mut g::GtkSingleSelection {
    // SAFETY: the world's column view
    unsafe { g::gtk_column_view_get_model(w.view.cast()).cast() }
}

fn select(w: &World, i: c_uint) {
    // SAFETY: the view's selection
    unsafe { g::gtk_single_selection_set_selected(selection(w), i) };
}

fn key(w: &World, keyval: c_int, mods: c_uint) -> bool {
    let mut handled: glib::gboolean = 0;
    // SAFETY: the world's view; the list and items released here
    unsafe {
        let list = g::gtk_widget_observe_controllers(w.view);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(list) && handled == 0 {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c.cast()) == g::GTK_PHASE_CAPTURE
            {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, mods,
                                               &mut handled);
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

fn count(list: W) -> c_uint {
    // SAFETY: NULL or the list
    unsafe { deep_search_list_count(list) }
}

fn shown(w: &World) -> c_uint {
    // SAFETY: the list
    unsafe { deep_search_list_shown(w.list) }
}

fn column(w: &World, i: c_uint) -> *mut g::GtkColumnViewColumn {
    // SAFETY: the view's columns; the ref given back to the caller
    unsafe { gio::g_list_model_get_item(g::gtk_column_view_get_columns(w.view.cast()).cast(), i).cast() }
}

fn column_visible(w: &World, i: c_uint) -> bool {
    let c = column(w, i);
    // SAFETY: a column, released here
    unsafe {
        let v = g::gtk_column_view_column_get_visible(c) != 0;
        gobject::g_object_unref(c.cast());
        v
    }
}

fn rows() {
    if no_display() {
        return;
    }
    let w = world_new();
    assert_eq!(count(null_mut()), 0);
    // SAFETY: NULL is accepted
    assert!(unsafe { deep_search_list_view(null_mut()) }.is_null());
    fill(&w, false);
    assert_eq!(count(w.list), 4);
    assert_eq!(shown(&w), 4);
    // Name and folder below the root; no content columns
    // SAFETY: the view's columns
    assert_eq!(unsafe { gio::g_list_model_get_n_items(g::gtk_column_view_get_columns(w.view.cast()).cast()) }, 6);
    for i in 0..6 {
        assert_eq!(column_visible(&w, i), i < 4);
    }
    let mut t = String::new();
    texts(w.view, &mut t);
    assert!(t.contains("a.c|sub|"));
    assert!(t.contains("c.md|sub/deep|"));
    assert!(t.contains("b.txt|.|"));
    // With a content: its columns, the first matching line
    fill(&w, true);
    for i in 0..6 {
        assert!(column_visible(&w, i));
    }
    let mut t = String::new();
    texts(w.view, &mut t);
    assert!(t.contains("int beta|"));
    // Reset: empty
    // SAFETY: the list
    unsafe { deep_search_list_reset(w.list, c"/r".as_ptr(), 0) };
    assert_eq!(count(w.list), 0);
    // SAFETY: the view's selection
    assert_eq!(unsafe { gio::g_list_model_get_n_items(selection(&w).cast()) }, 0);
    world_free(w);
}

fn set_range(w: &World, r: Option<DeepSearchRange>) {
    // SAFETY: the list; the range copied
    unsafe { deep_search_list_set_range(w.list, r.as_ref().map_or(null(), |r| r)) };
}

fn range() {
    if no_display() {
        return;
    }
    let w = world_new();
    fill(&w, false);
    set_range(&w, Some(DeepSearchRange { min_size: 1000, max_size: 300000, first_day: 0, last_day: 0 }));
    spin(20);
    assert_eq!(shown(&w), 2);
    assert_eq!(count(w.list), 4);
    let days = DeepSearchRange { min_size: -1, max_size: -1, first_day: 20240301, last_day: 20240301 };
    set_range(&w, Some(days));
    spin(20);
    assert_eq!(shown(&w), 1); // a.c, not the folder
    set_range(&w, Some(DeepSearchRange { min_size: -1, max_size: 5000, first_day: 0, last_day: 20240301 }));
    spin(20);
    assert_eq!(shown(&w), 1); // a.c: 10 bytes on 2024-03-01; c.md too big
    set_range(&w, None);
    spin(20);
    assert_eq!(shown(&w), 4);
    // A reset drops the range
    set_range(&w, Some(days));
    fill(&w, false);
    assert_eq!(shown(&w), 4);
    world_free(w);
}

/// What preview_selected() reports
fn selected_path(w: &mut World) -> String {
    w.calls.clear();
    // SAFETY: the list
    unsafe { deep_search_list_preview_selected(w.list) };
    (*w.calls).clone()
}

/// The first row's preview once a new sort has landed (later under load,
/// make check): select it again until it is the expected one, up to 5 s
fn first_after_sort(w: &mut World, want: &str) -> String {
    let end = Instant::now() + Duration::from_secs(5);
    let mut got = selected_path(w);
    while got != want && Instant::now() < end {
        select(w, 1);
        spin(20);
        select(w, 0);
        spin(20);
        got = selected_path(w);
    }
    got
}

fn sort_by(w: &World, i: c_uint, order: g::GtkSortType) {
    let c = column(w, i);
    // SAFETY: the view and its column, released here
    unsafe {
        g::gtk_column_view_sort_by_column(w.view.cast(), c, order);
        gobject::g_object_unref(c.cast());
    }
}

fn sort_and_keys() {
    if no_display() {
        return;
    }
    let mut w = world_new();
    fill(&w, true);
    // By size, descending: c.md first
    sort_by(&w, 2, g::GTK_SORT_DESCENDING);
    spin(20);
    select(&w, 0);
    spin(20);
    assert_eq!(first_after_sort(&mut w, "[preview /r/sub/deep/c.md -1 1]"), "[preview /r/sub/deep/c.md -1 1]");
    // By name: a.c first
    sort_by(&w, 0, g::GTK_SORT_ASCENDING);
    spin(20);
    select(&w, 1);
    spin(20);
    select(&w, 0);
    spin(20);
    assert_eq!(first_after_sort(&mut w, "[preview /r/sub/a.c 0 1]"), "[preview /r/sub/a.c 0 1]");
    // A selection previews (not asked)
    w.calls.clear();
    select(&w, 1);
    spin(20);
    assert_eq!(*w.calls, "[preview /r/b.txt 7 0]");
    // Keys
    w.calls.clear();
    assert!(key(&w, gdk::GDK_KEY_space, 0));
    assert!(key(&w, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert!(!key(&w, gdk::GDK_KEY_Return, 0)); // the activation
    assert!(!key(&w, gdk::GDK_KEY_space, gdk::GDK_SHIFT_MASK));
    assert_eq!(*w.calls, "[preview /r/b.txt 7 1][open /r/b.txt 7 4]");
    w.calls.clear();
    // SAFETY: the view
    unsafe { gobject::g_signal_emit_by_name(w.view.cast(), c"activate".as_ptr(), 1 as c_uint) };
    assert_eq!(*w.calls, "[reveal /r/b.txt]");
    // By name, a folder last ("sub"): Ctrl+Enter shows it; c.md, no
    // matching line: opened at the start
    select(&w, 3);
    spin(20);
    w.calls.clear();
    assert!(key(&w, gdk::GDK_KEY_KP_Enter, gdk::GDK_CONTROL_MASK));
    assert_eq!(*w.calls, "[reveal /r/sub]");
    select(&w, 2);
    spin(20);
    w.calls.clear();
    assert!(key(&w, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert_eq!(*w.calls, "[open /r/sub/deep/c.md 0 0]");
    world_free(w);
}
