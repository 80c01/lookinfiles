//! The histograms of the Disk Usage tab (src/diskuse/disk_usage_charts.h),
//! one of the views under its breakdown: the files of the folder shown and
//! of everything below it by size (empty, under 1k... 10G and more) and by
//! age (less than a day... over 3 years), each a histogram of their number
//! and of their room (histogram.h), from the groups the scan keeps for
//! every folder. A click on a group (Enter on the one with the focus) asks
//! for a Deep Search of its files below the folder.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::disk_scan::{DiskNode, DiskTally};
use crate::core::disk_scan::disk_node_path;
use crate::core::disk_stats::{disk_age_criteria, disk_age_label, disk_age_name, disk_format_group, disk_size_criteria,
                              disk_size_label, disk_size_name};
use crate::gettext::tr;
use crate::widgets::histogram::{histogram_new, histogram_pair_new, histogram_set, histogram_set_activate, HistogramBin};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

const CHARTS_KEY: &CStr = c"lookin-disk-usage-charts";
/// DISK_SIZE_COUNT, DISK_AGE_COUNT
const SIZE_COUNT: c_uint = 10;
const AGE_COUNT: c_uint = 6;

/// DeepSearchRequest of app_types.h
#[repr(C)]
pub struct DeepSearchRequest {
    pub folder: *const c_char,
    pub extensions: *const c_char,
    pub min_size: *const c_char,
    pub max_size: *const c_char,
    pub after: *const c_char,
    pub before: *const c_char,
    pub exclude: *const c_char,
}

impl Default for DeepSearchRequest {
    fn default() -> Self {
        DeepSearchRequest { folder: null(), extensions: null(), min_size: null(), max_size: null(), after: null(),
                            before: null(), exclude: null() }
    }
}

/// DiskUsageSearch: search(data, request), a group chosen
pub type DiskUsageSearch = Option<unsafe extern "C" fn(data: *mut c_void, request: *mut DeepSearchRequest)>;

struct Charts {
    search: DiskUsageSearch,
    data: *mut c_void,
    /// shown (borrowed), NULL when the groups cannot be chosen
    node: *const DiskNode,
    /// before the folder is read, or when it has no file
    note: *mut Widget,
    sizes: *mut Widget,
    ages: *mut Widget,
    /// the box of the two
    charts: *mut Widget,
}

unsafe fn titled(bx: *mut Widget, title: *const c_char, chart: *mut Widget) -> *mut Widget {
    let label = gtk::gtk_label_new(title);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"du-section".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);
    gtk::gtk_widget_set_vexpand(chart, 1);
    gtk::gtk_box_append(bx.cast(), chart);
    chart
}

/// The tooltip of a group of files that can be listed in the Deep Search
/// tab: tip and the hint of the click (a new string)
///
/// # Safety
/// `tip` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_charts_search_tip(tip: *const c_char) -> *mut c_char {
    let hint = tr("List These Files in Deep Search (Click / Enter)");
    glib::g_strdup_printf(c"%s\n%s".as_ptr(), tip, hint.as_ptr())
}

/// One histogram of n groups of node; with searchable, the tooltip of a
/// group holding files tells the click
unsafe fn fill(chart: *mut Widget, node: &DiskNode, tallies: &[DiskTally], name: fn(c_int) -> *const c_char,
               label: fn(c_int) -> *const c_char, searchable: bool) {
    let mut tips: Vec<*mut c_char> = Vec::with_capacity(tallies.len());
    let mut bins: Vec<HistogramBin> = Vec::with_capacity(tallies.len());
    for (i, t) in tallies.iter().enumerate() {
        let mut tip = disk_format_group(name(i as c_int), t, node.n_files, node.size);
        if searchable && t.count > 0 {
            let with = disk_usage_charts_search_tip(tip);
            glib::g_free(tip.cast());
            tip = with;
        }
        tips.push(tip);
        bins.push(HistogramBin { label: label(i as c_int), tip, count: t.count, size: t.size });
    }
    histogram_set(chart, bins.as_ptr(), tallies.len() as c_uint);
    for tip in tips {
        glib::g_free(tip.cast());
    }
}

fn size_name(g: c_int) -> *const c_char {
    disk_size_name(g)
}

fn size_label(g: c_int) -> *const c_char {
    disk_size_label(g)
}

fn age_name(a: c_int) -> *const c_char {
    disk_age_name(a)
}

fn age_label(a: c_int) -> *const c_char {
    disk_age_label(a)
}

/// The files of a group of the folder shown, in the Deep Search tab
unsafe fn search_group(c: &Charts, size: bool, group: c_uint) {
    let node = c.node;
    let Some(search) = c.search else { return };
    if node.is_null() {
        return;
    }
    let n = &*node;
    if size {
        if group >= SIZE_COUNT || n.sizes[group as usize].count == 0 {
            return;
        }
    } else if group >= AGE_COUNT || n.ages[group as usize].count == 0 {
        return;
    }
    let folder = disk_node_path(node);
    let (mut a, mut b): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    let mut r = DeepSearchRequest { folder, ..Default::default() };
    if size {
        disk_size_criteria(group as c_int, &mut a, &mut b);
        r.min_size = a;
        r.max_size = b;
    } else {
        disk_age_criteria(group as c_int, &mut a, &mut b);
        r.after = a;
        r.before = b;
    }
    search(c.data, &mut r);
    glib::g_free(a.cast());
    glib::g_free(b.cast());
    glib::g_free(folder.cast());
}

unsafe extern "C" fn on_size_bar(data: *mut c_void, bin: c_uint) {
    search_group(&*(data as *const Charts), true, bin);
}

unsafe extern "C" fn on_age_bar(data: *mut c_void, bin: c_uint) {
    search_group(&*(data as *const Charts), false, bin);
}

unsafe extern "C" fn charts_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Charts));
}

/// # Safety
/// `search` takes `data`.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_charts_new(search: DiskUsageSearch, data: *mut c_void) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    gtk::gtk_widget_add_css_class(bx, c"du-charts".as_ptr());
    gtk::gtk_widget_set_hexpand(bx, 1);
    gtk::gtk_widget_set_vexpand(bx, 1);
    let note = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(note.cast(), 0.0);
    gtk::gtk_label_set_wrap(note.cast(), 1);
    gtk::gtk_widget_add_css_class(note, c"du-muted".as_ptr());
    gtk::gtk_box_append(bx.cast(), note);
    let left = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    let right = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    let by_size = tr("By Size");
    let sizes = titled(left, by_size.as_ptr(), histogram_new());
    let by_age = tr("By Last Change");
    let ages = titled(right, by_age.as_ptr(), histogram_new());
    gtk::gtk_widget_add_css_class(sizes, c"du-histogram".as_ptr());
    gtk::gtk_widget_add_css_class(ages, c"du-histogram".as_ptr());
    // Side by side in a wide panel, else one over the other
    let charts = histogram_pair_new(left, right);
    gtk::gtk_widget_set_vexpand(charts, 1);
    gtk::gtk_box_append(bx.cast(), charts);
    let c = Box::into_raw(Box::new(Charts { search, data, node: null(), note, sizes, ages, charts }));
    gobject::g_object_set_data_full(bx.cast(), CHARTS_KEY.as_ptr(), c.cast(), Some(charts_free));
    disk_usage_charts_show(bx, null(), 0);
    bx
}

/// Show the files of node (borrowed until the next call); NULL: a note that
/// the charts come once the folder is read
///
/// # Safety
/// `charts` is NULL or a widget, `node` NULL or a node alive until the next call.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_charts_show(charts: *mut Widget, node: *const DiskNode, searchable: Gboolean) {
    let c = if charts.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(charts.cast(), CHARTS_KEY.as_ptr()) as *mut Charts
    };
    if c.is_null() {
        return;
    }
    let c = &mut *c;
    let searchable = searchable != 0 && c.search.is_some() && !node.is_null();
    c.node = if searchable { node } else { null() };
    let data = (c as *mut Charts).cast();
    histogram_set_activate(c.sizes, if searchable { Some(on_size_bar) } else { None }, data);
    histogram_set_activate(c.ages, if searchable { Some(on_age_bar) } else { None }, data);
    let files = !node.is_null() && (*node).n_files > 0;
    gtk::gtk_widget_set_visible(c.charts, files as Gboolean);
    gtk::gtk_widget_set_visible(c.note, (!files) as Gboolean);
    if !files {
        let text = if node.is_null() { tr("The charts come once the folder is read") } else { tr("(no file)") };
        gtk::gtk_label_set_text(c.note.cast(), text.as_ptr());
        return;
    }
    let n = &*node;
    fill(c.sizes, n, &n.sizes, size_name, size_label, searchable);
    fill(c.ages, n, &n.ages, age_name, age_label, searchable);
}
