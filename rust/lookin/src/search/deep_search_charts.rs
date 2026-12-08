//! The charts of the Deep Search tab (src/search/deep_search_charts.h),
//! under its results: the files found by size (the groups of the Disk
//! Usage tab: empty, under 1k... 10G and more) and by day of last change
//! (days, months or years, the finest that fits; the oldest years merged in
//! one), each a histogram of their number and of their room (histogram.h),
//! filled while the search runs. A click on a bar (or Enter on it) shows
//! only its files in the list, a second one shows them all again, as does
//! the Show All button; a size and a date chosen together both apply.
//! Folders are not counted. The two charts are side by side in a wide
//! panel, else one over the other.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::date_bins::{date_bins_day_span, date_bins_days, date_bins_key, date_bins_label, date_bins_name,
                             date_bins_next, date_bins_span, date_bins_unit};
use crate::core::disk_scan::{disk_size_bounds, disk_size_of, DiskTally};
use crate::core::disk_stats::{disk_format_group, disk_size_label, disk_size_name};
use crate::gettext::tr_static;
use crate::glib::{cstr, printf_s, strdup};
use crate::search::deep_search::DeepHit;
use crate::theme::icons::{icon_button_new, icon_button_set_content};
use crate::widgets::histogram::{histogram_new, histogram_pair_new, histogram_pair_set_changed, histogram_set,
                                histogram_set_activate, histogram_set_selected, HistogramBin};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

const CHARTS_KEY: &CStr = c"lookin-deep-search-charts";
const DATE_GROUPS_MAX: u32 = 24; // bars of the dates at most
const DISK_SIZE_COUNT: usize = 10;

/// DeepSearchRange of deep_search_list.h
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeepSearchRange {
    pub min_size: i64,
    pub max_size: i64,
    pub first_day: c_int,
    pub last_day: c_int,
}

/// HistogramBin of histogram.h, built here
#[repr(C)]
struct Bin {
    label: *const c_char,
    tip: *const c_char,
    count: u64,
    size: u64,
}

type ChangedFn = unsafe extern "C" fn(data: *mut c_void, range: *const DeepSearchRange);
type LayoutFn = unsafe extern "C" fn(data: *mut c_void, side_by_side: Gboolean);

/// A bar of the dates
#[derive(Clone, Copy)]
struct DateGroup {
    key: c_int,       // date_bins key
    first_day: c_int, // 0: no bottom (the oldest years merged)
    last_day: c_int,
    tally: DiskTally,
}

struct Charts {
    pair: *mut Widget, // the two charts, side by side or one over the other
    sizes_chart: *mut Widget,
    dates_chart: *mut Widget,
    show_all: *mut Widget,
    changed: Option<ChangedFn>,
    data: *mut c_void,

    sizes: [DiskTally; DISK_SIZE_COUNT],
    days: HashMap<c_int, DiskTally>, // day (YYYYMMDD) -> tally
    n_files: u64,
    size: u64,
    first_day: c_int, // oldest and newest day counted, 0: none
    last_day: c_int,
    dirty: bool, // counted since the last refresh
    day_start: i64, // the last day met, its times [day_start, day_end)
    day_end: i64,
    day: c_int,

    groups: Vec<DateGroup>, // the bars of the dates shown
    unit: c_int,            // DateBinUnit

    size_chosen: c_int, // DiskSize, -1: none
    date_chosen: bool,
    date_unit: c_int, // the bar chosen: its unit and key
    date_key: c_int,
}

unsafe fn of_charts(charts: *mut Widget) -> *mut Charts {
    if charts.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(charts.cast(), CHARTS_KEY.as_ptr()) as *mut Charts
    }
}

/// The range of the bars chosen into range; FALSE when none is
unsafe fn chosen_range(c: &Charts, range: &mut DeepSearchRange) -> bool {
    *range = DeepSearchRange { min_size: -1, max_size: -1, first_day: 0, last_day: 0 };
    if c.size_chosen >= 0 {
        disk_size_bounds(c.size_chosen, &mut range.min_size, &mut range.max_size);
    }
    if c.date_chosen {
        for g in c.groups.iter().filter(|g| g.key == c.date_key) {
            range.first_day = g.first_day;
            range.last_day = g.last_day;
        }
    }
    c.size_chosen >= 0 || c.date_chosen
}

unsafe fn notify(c: &mut Charts) {
    let mut range = DeepSearchRange { min_size: -1, max_size: -1, first_day: 0, last_day: 0 };
    let any = chosen_range(c, &mut range);
    gtk::gtk_widget_set_visible(c.show_all, any.into());
    if let Some(changed) = c.changed {
        changed(c.data, if any { &range } else { std::ptr::null() });
    }
}

unsafe fn show_sizes(c: &mut Charts) {
    let mut tips = [null_mut::<c_char>(); DISK_SIZE_COUNT];
    let mut bins: Vec<Bin> = Vec::with_capacity(DISK_SIZE_COUNT);
    for g in 0..DISK_SIZE_COUNT {
        tips[g] = disk_format_group(disk_size_name(g as c_int), &c.sizes[g], c.n_files, c.size);
        bins.push(Bin { label: disk_size_label(g as c_int), tip: tips[g], count: c.sizes[g].count,
                        size: c.sizes[g].size });
    }
    let any = c.n_files > 0;
    histogram_set(c.sizes_chart, if any { bins.as_ptr() as *const HistogramBin } else { std::ptr::null() },
                  if any { DISK_SIZE_COUNT as c_uint } else { 0 });
    for t in tips {
        glib::g_free(t.cast());
    }
    histogram_set_selected(c.sizes_chart, c.size_chosen);
}

/// The bars of the dates from what was counted
unsafe fn build_groups(c: &mut Charts) {
    c.groups.clear();
    if c.n_files == 0 {
        return;
    }
    c.unit = date_bins_unit(c.first_day, c.last_day, DATE_GROUPS_MAX);
    let mut start = date_bins_key(c.first_day, c.unit);
    let end = date_bins_key(c.last_day, c.unit);
    let merged = date_bins_span(start, end, c.unit) > DATE_GROUPS_MAX; // years only
    if merged {
        start = end - (DATE_GROUPS_MAX as c_int - 1);
    }
    let mut key = start;
    while key <= end {
        let mut g = DateGroup { key, first_day: 0, last_day: 0, tally: DiskTally::default() };
        date_bins_days(key, c.unit, &mut g.first_day, &mut g.last_day);
        if merged && key == start {
            g.first_day = 0;
        }
        c.groups.push(g);
        key = date_bins_next(key, c.unit);
    }
    for (&day, v) in c.days.iter() {
        let key = date_bins_key(day, c.unit);
        let i = if key <= start { 0 } else { date_bins_span(start, key, c.unit).wrapping_sub(1) } as usize;
        if i >= c.groups.len() {
            continue;
        }
        let g = &mut c.groups[i];
        g.tally.count += v.count;
        g.tally.size += v.size;
    }
}

unsafe fn show_dates(c: &mut Charts) {
    build_groups(c);
    let n = c.groups.len();
    let mut bins: Vec<Bin> = Vec::with_capacity(n.max(1));
    let mut texts: Vec<*mut c_char> = Vec::with_capacity(2 * n);
    let mut chosen: c_int = -1;
    for (i, g) in c.groups.iter().enumerate() {
        let mut label = date_bins_label(g.key, c.unit);
        let mut name = date_bins_name(g.key, c.unit);
        if g.first_day == 0 {
            // The oldest years merged in the first bar
            let mut up_to = b"\xe2\x89\xa4".to_vec();
            up_to.extend_from_slice(cstr(label).unwrap_or_default());
            glib::g_free(label.cast());
            label = strdup(&up_to);
            // TRANSLATORS: a bar of the dates: the files of this year and of the years before
            let full = printf_s(CStr::from_ptr(tr_static("%s and before")), cstr(name).unwrap_or_default());
            glib::g_free(name.cast());
            name = strdup(&full);
        }
        let tip = disk_format_group(name, &g.tally, c.n_files, c.size);
        texts.push(label);
        texts.push(tip);
        glib::g_free(name.cast());
        bins.push(Bin { label, tip, count: g.tally.count, size: g.tally.size });
        if c.date_chosen && c.date_unit == c.unit && g.key == c.date_key {
            chosen = i as c_int;
        }
    }
    histogram_set(c.dates_chart, bins.as_ptr() as *const HistogramBin, n as c_uint);
    for t in texts {
        glib::g_free(t.cast());
    }
    histogram_set_selected(c.dates_chart, chosen);
    if c.date_chosen && chosen < 0 {
        // The bars changed under the one chosen (another unit): it goes
        c.date_chosen = false;
        notify(c);
    }
}

unsafe extern "C" fn on_size_bar(data: *mut c_void, bin: c_uint) {
    let c = &mut *(data as *mut Charts);
    c.size_chosen = if c.size_chosen == bin as c_int { -1 } else { bin as c_int };
    histogram_set_selected(c.sizes_chart, c.size_chosen);
    notify(c);
}

unsafe extern "C" fn on_date_bar(data: *mut c_void, bin: c_uint) {
    let c = &mut *(data as *mut Charts);
    if bin as usize >= c.groups.len() {
        return;
    }
    let key = c.groups[bin as usize].key;
    let same = c.date_chosen && c.date_unit == c.unit && c.date_key == key;
    c.date_chosen = !same;
    c.date_unit = c.unit;
    c.date_key = key;
    histogram_set_selected(c.dates_chart, if same { -1 } else { bin as c_int });
    notify(c);
}

unsafe extern "C" fn on_show_all(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let c = &mut *(data as *mut Charts);
    c.size_chosen = -1;
    c.date_chosen = false;
    histogram_set_selected(c.sizes_chart, -1);
    histogram_set_selected(c.dates_chart, -1);
    notify(c);
}

unsafe fn column(title: *const c_char, chart: *mut Widget) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    let label = gtk::gtk_label_new(title);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"ds-chart-title".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_widget_set_vexpand(chart, 1);
    gtk::gtk_box_append(bx.cast(), chart);
    gtk::gtk_widget_set_hexpand(bx, 1);
    bx
}

unsafe extern "C" fn charts_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Charts));
}

type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

/// changed(data, range): the bars chosen changed; range NULL: none
#[no_mangle]
pub unsafe extern "C" fn deep_search_charts_new(changed: Option<ChangedFn>, data: *mut c_void) -> *mut Widget {
    let c = Box::into_raw(Box::new(Charts {
        pair: null_mut(),
        sizes_chart: null_mut(),
        dates_chart: null_mut(),
        show_all: null_mut(),
        changed,
        data,
        sizes: [DiskTally::default(); DISK_SIZE_COUNT],
        days: HashMap::new(),
        n_files: 0,
        size: 0,
        first_day: 0,
        last_day: 0,
        dirty: false,
        day_start: 0,
        day_end: 0,
        day: 0,
        groups: Vec::new(),
        unit: 0,
        size_chosen: -1,
        date_chosen: false,
        date_unit: 0,
        date_key: 0,
    }));
    let cr = &mut *c;

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_add_css_class(bx, c"ds-charts".as_ptr());
    let head = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    let hint = gtk::gtk_label_new(tr_static("Click a bar to list only its files"));
    gtk::gtk_label_set_xalign(hint.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(hint.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(hint, 1);
    gtk::gtk_widget_add_css_class(hint, c"ds-chart-hint".as_ptr());
    gtk::gtk_box_append(head.cast(), hint);
    cr.show_all = icon_button_new(c"edit-clear".as_ptr(), tr_static("List Every Result Again"));
    icon_button_set_content(cr.show_all, c"edit-clear".as_ptr(), tr_static("Show All"));
    gtk::gtk_widget_set_visible(cr.show_all, 0);
    gobject::g_signal_connect_data(cr.show_all.cast(), c"clicked".as_ptr(),
                                   Some(std::mem::transmute::<ButtonHandler, unsafe extern "C" fn()>(on_show_all)),
                                   c.cast(), None, 0);
    gtk::gtk_box_append(head.cast(), cr.show_all);
    gtk::gtk_box_append(bx.cast(), head);

    cr.sizes_chart = histogram_new();
    histogram_set_activate(cr.sizes_chart, Some(on_size_bar), c.cast());
    let sizes = column(tr_static("By Size"), cr.sizes_chart);
    cr.dates_chart = histogram_new();
    histogram_set_activate(cr.dates_chart, Some(on_date_bar), c.cast());
    let dates = column(tr_static("By Last Change"), cr.dates_chart);
    // Side by side in a wide panel, else one over the other
    cr.pair = histogram_pair_new(sizes, dates);
    gtk::gtk_widget_set_vexpand(cr.pair, 1); // the height the pane gives
    gtk::gtk_widget_set_vexpand(sizes, 1);
    gtk::gtk_widget_set_vexpand(dates, 1);
    gtk::gtk_box_append(bx.cast(), cr.pair);
    gobject::g_object_set_data_full(bx.cast(), CHARTS_KEY.as_ptr(), c.cast(), Some(charts_free));
    bx
}

/// No file counted, no bar chosen (changed is not called)
#[no_mangle]
pub unsafe extern "C" fn deep_search_charts_reset(charts: *mut Widget) {
    let c = of_charts(charts);
    if c.is_null() {
        return;
    }
    let c = &mut *c;
    c.sizes = [DiskTally::default(); DISK_SIZE_COUNT];
    c.days.clear();
    c.n_files = 0;
    c.size = 0;
    c.first_day = 0;
    c.last_day = 0;
    c.size_chosen = -1;
    c.date_chosen = false;
    gtk::gtk_widget_set_visible(c.show_all, 0);
    c.dirty = true;
    deep_search_charts_refresh(charts);
}

/// Count hits (DeepHit*, borrowed)
#[no_mangle]
pub unsafe extern "C" fn deep_search_charts_add(charts: *mut Widget, hits: *const glib::GPtrArray) {
    let c = of_charts(charts);
    if c.is_null() || hits.is_null() {
        return;
    }
    let c = &mut *c;
    for i in 0..(*hits).len as usize {
        let h = &*(*(*hits).pdata.add(i) as *const DeepHit);
        if h.is_dir != 0 {
            continue;
        }
        let s = &mut c.sizes[disk_size_of(h.size) as usize];
        s.count += 1;
        s.size += h.size;
        if h.mtime < c.day_start || h.mtime >= c.day_end {
            c.day = date_bins_day_span(h.mtime, &mut c.day_start, &mut c.day_end);
        }
        let day = c.day;
        let d = c.days.entry(day).or_default();
        d.count += 1;
        d.size += h.size;
        if c.first_day == 0 || day < c.first_day {
            c.first_day = day;
        }
        if day > c.last_day {
            c.last_day = day;
        }
        c.n_files += 1;
        c.size += h.size;
        c.dirty = true;
    }
}

/// Redraw with what was counted since the last time
#[no_mangle]
pub unsafe extern "C" fn deep_search_charts_refresh(charts: *mut Widget) {
    let c = of_charts(charts);
    if c.is_null() || !(*c).dirty {
        return;
    }
    let c = &mut *c;
    c.dirty = false;
    show_sizes(c);
    show_dates(c);
}

/// changed(data, side_by_side): the two charts went side by side or one
/// over the other (the panel width crossed the threshold), so that what
/// holds them may give them their height again
#[no_mangle]
pub unsafe extern "C" fn deep_search_charts_on_layout(charts: *mut Widget, changed: Option<LayoutFn>, data: *mut c_void) {
    let c = of_charts(charts);
    if !c.is_null() {
        histogram_pair_set_changed((*c).pair, std::mem::transmute::<Option<LayoutFn>, _>(changed), data);
    }
}
