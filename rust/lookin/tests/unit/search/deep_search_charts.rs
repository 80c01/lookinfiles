//! Unit tests of deep_search_charts (rust/lookin/src/search/deep_search_charts.rs):
//! the charts built (hint, Show All hidden, two charts); a bar of the sizes
//! chosen with the keyboard gives its bounds to the changed handler, the
//! same bar again none; a bar of the dates its days (days, months, years;
//! the oldest years merged in the first bar, which has no bottom); both
//! together; Show All; a reset (the handler not called); folders not
//! counted. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{iterate, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::search::deep_search::{deep_hit_free, DeepHit};
use lookin::search::deep_search_charts::*;
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_charts",
    display: true,
    cases: &[("sizes", sizes), ("dates", dates), ("merged_years", merged_years), ("null", null)],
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

#[derive(Default)]
struct Seen {
    calls: i32,
    none: bool,
    range: Option<DeepSearchRange>,
}

impl Seen {
    fn range(&self) -> DeepSearchRange {
        self.range.expect("a range seen")
    }
}

unsafe extern "C" fn on_changed(data: *mut c_void, range: *const DeepSearchRange) {
    let s = &mut *(data as *mut Seen);
    s.calls += 1;
    s.none = range.is_null();
    if !range.is_null() {
        s.range = Some(*range);
    }
}

fn collect(w: W, t: glib::GType, out: &mut Vec<W>) {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), t) != 0 {
            out.push(w);
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, t, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn key(chart: W, keyval: c_int) -> bool {
    let mut handled: glib::gboolean = 0;
    // SAFETY: a live widget; the list and items released here
    unsafe {
        let list = g::gtk_widget_observe_controllers(chart);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint,
                                               0 as c_uint, &mut handled);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    handled != 0
}

/// Bar n of chart activated (Home, Right n times, Enter); false when the chart has no bar
fn activate(chart: W, n: i32) -> bool {
    if !key(chart, gdk::GDK_KEY_Home) {
        return false;
    }
    for _ in 0..n {
        key(chart, gdk::GDK_KEY_Right);
    }
    key(chart, gdk::GDK_KEY_Return)
}

fn hit(size: u64, mtime: i64, dir: bool) -> *mut DeepHit {
    // SAFETY: a zeroed DeepHit is what g_new0() gave; freed by deep_hit_free
    unsafe {
        let h = glib::g_malloc0(std::mem::size_of::<DeepHit>()) as *mut DeepHit;
        (*h).path = glib::g_strdup(c"/x".as_ptr());
        (*h).size = size;
        (*h).mtime = mtime;
        (*h).is_dir = dir as c_int;
        h
    }
}

fn hits(list: &[*mut DeepHit]) -> *mut glib::GPtrArray {
    // SAFETY: a new array owning the hits
    unsafe {
        let a = glib::g_ptr_array_new_with_free_func(Some(deep_hit_free));
        for &h in list {
            glib::g_ptr_array_add(a, h.cast());
        }
        a
    }
}

struct World {
    win: W,
    charts: W,
    sizes: W,
    dates: W,
    show_all: W,
    seen: Box<Seen>,
}

fn world_new() -> World {
    let mut seen = Box::<Seen>::default();
    // SAFETY: the seen box outlives the charts (in the world)
    let charts = unsafe { deep_search_charts_new(Some(on_changed), (&mut *seen as *mut Seen).cast()) };
    // SAFETY: a widget without a parent
    let win = unsafe { window(charts) };
    // SAFETY: a live window
    unsafe { g::gtk_window_set_default_size(win.cast(), 900, 400) };
    let mut areas = Vec::new();
    // SAFETY: a GType getter
    collect(charts, unsafe { g::gtk_drawing_area_get_type() }, &mut areas);
    assert_eq!(areas.len(), 2);
    let mut buttons = Vec::new();
    // SAFETY: a GType getter
    collect(charts, unsafe { g::gtk_button_get_type() }, &mut buttons);
    assert_eq!(buttons.len(), 1);
    World { win, charts, sizes: areas[0], dates: areas[1], show_all: buttons[0], seen }
}

fn world_free(w: World) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(20);
    drop(w.seen);
}

fn add(w: &World, h: *mut glib::GPtrArray) {
    // SAFETY: the charts; the array released here
    unsafe {
        deep_search_charts_add(w.charts, h);
        glib::g_ptr_array_unref(h);
        deep_search_charts_refresh(w.charts);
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

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn click(w: W) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn sizes() {
    if no_display() {
        return;
    }
    let w = world_new();
    assert!(!visible(w.show_all));
    assert!(!activate(w.sizes, 0)); // nothing counted: no bar
    add(&w, hits(&[hit(0, local_time(2024, 3, 1), false), hit(500, local_time(2024, 3, 2), false),
                   hit(5000, local_time(2024, 3, 3), false)]));
    // Bar 2: 1k to under 10k
    assert!(activate(w.sizes, 2));
    assert_eq!(w.seen.calls, 1);
    assert!(!w.seen.none);
    assert_eq!(w.seen.range().min_size, 1024);
    assert_eq!(w.seen.range().max_size, 10 * 1024 - 1);
    assert_eq!(w.seen.range().first_day, 0);
    assert_eq!(w.seen.range().last_day, 0);
    assert!(visible(w.show_all));
    // The same bar again: none
    assert!(activate(w.sizes, 2));
    assert_eq!(w.seen.calls, 2);
    assert!(w.seen.none);
    assert!(!visible(w.show_all));
    // Bar 0 (empty files), then Show All
    assert!(activate(w.sizes, 0));
    assert_eq!(w.seen.range().min_size, 0);
    assert_eq!(w.seen.range().max_size, 0);
    click(w.show_all);
    assert!(w.seen.none);
    assert!(!visible(w.show_all));
    // A reset: the handler not called
    assert!(activate(w.sizes, 1));
    let calls = w.seen.calls;
    // SAFETY: the charts
    unsafe { deep_search_charts_reset(w.charts) };
    assert_eq!(w.seen.calls, calls);
    assert!(!visible(w.show_all));
    assert!(!activate(w.sizes, 0));
    // Counted again: the bar chosen before the reset is not chosen
    add(&w, hits(&[hit(500, local_time(2024, 3, 2), false)]));
    assert!(activate(w.sizes, 1));
    assert!(!w.seen.none);
    assert_eq!(w.seen.range().min_size, 1);
    world_free(w);
}

fn dates() {
    if no_display() {
        return;
    }
    let w = world_new();
    // Days of one month: a bar a day, from the first to the last
    add(&w, hits(&[hit(10, local_time(2024, 3, 1), false), hit(10, local_time(2024, 3, 5), false),
                   hit(10, local_time(2020, 1, 1), true) /* a folder: not counted */]));
    assert!(activate(w.dates, 4));
    assert_eq!(w.seen.range().first_day, 20240305);
    assert_eq!(w.seen.range().last_day, 20240305);
    assert_eq!(w.seen.range().min_size, -1);
    assert_eq!(w.seen.range().max_size, -1);
    // A size chosen too: both
    assert!(activate(w.sizes, 1));
    assert_eq!(w.seen.range().first_day, 20240305);
    assert_eq!(w.seen.range().min_size, 1);
    // More days: months; the day chosen goes (another unit)
    let calls = w.seen.calls;
    add(&w, hits(&[hit(10, local_time(2024, 11, 20), false)]));
    assert_eq!(w.seen.calls, calls + 1);
    assert_eq!(w.seen.range().first_day, 0);
    assert_eq!(w.seen.range().min_size, 1);
    assert!(activate(w.dates, 0));
    assert_eq!(w.seen.range().first_day, 20240301);
    assert_eq!(w.seen.range().last_day, 20240331);
    // Only a month chosen, then years: nothing chosen any more
    click(w.show_all);
    assert!(activate(w.dates, 0));
    assert!(!w.seen.none);
    add(&w, hits(&[hit(10, local_time(1990, 5, 5), false)]));
    assert!(w.seen.none);
    assert!(!visible(w.show_all));
    world_free(w);
}

fn merged_years() {
    if no_display() {
        return;
    }
    let w = world_new();
    add(&w, hits(&[hit(10, local_time(1980, 6, 1), false), hit(10, local_time(2024, 6, 1), false)]));
    // 45 years: 24 bars, the first with the years before it
    assert!(activate(w.dates, 0));
    assert_eq!(w.seen.range().first_day, 0);
    assert_eq!(w.seen.range().last_day, 20011231);
    assert!(activate(w.dates, 30)); // past the end: the last bar
    assert_eq!(w.seen.range().first_day, 20240101);
    assert_eq!(w.seen.range().last_day, 20241231);
    world_free(w);
}

fn null() {
    if no_display() {
        return;
    }
    // SAFETY: NULL charts are accepted; a new charts widget sunk and released here
    unsafe {
        deep_search_charts_reset(null_mut());
        deep_search_charts_add(null_mut(), std::ptr::null());
        deep_search_charts_refresh(null_mut());
        deep_search_charts_on_layout(null_mut(), None, null_mut());
        let charts = gobject::g_object_ref_sink(deep_search_charts_new(None, null_mut()).cast()) as W;
        deep_search_charts_add(charts, std::ptr::null());
        deep_search_charts_refresh(charts);
        gobject::g_object_unref(charts.cast());
    }
}
