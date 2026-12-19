//! The histograms of the Disk Usage tab (diskuse/disk_usage_charts.rs),
//! one of the views under its breakdown: the files of the folder shown and
//! of everything below it by size (empty, under 1k... 10G and more) and by
//! age (less than a day... over 3 years), each a histogram of their number
//! and of their room (histogram.rs), from the groups the scan keeps for
//! every folder. A click on a group (Enter on the one with the focus) asks
//! for a Deep Search of its files below the folder.

use crate::core::disk_scan::disk_node_path;
use crate::core::disk_scan::{DiskNode, DiskTally};
use crate::core::disk_stats::{disk_age_criteria, disk_age_label, disk_age_name, disk_group_tip, disk_size_criteria,
                              disk_size_label, disk_size_name};
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::histogram::{histogram_chart, histogram_off_activate, histogram_on_activate, histogram_pair,
                                histogram_show, HistogramGroup};
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

const CHARTS_KEY: &str = "lookin-disk-usage-charts";
/// DISK_SIZE_COUNT, DISK_AGE_COUNT
const SIZE_COUNT: c_uint = 10;
const AGE_COUNT: c_uint = 6;

/// DeepSearchRequest of app_types.rs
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

/// A group chosen: the Deep Search of the request (its strings live during
/// the call)
pub type DiskUsageSearchFn = Rc<dyn Fn(&mut DeepSearchRequest)>;

/// search and data of the C-shaped callers as a DiskUsageSearchFn
///
/// # Safety
/// `search` takes `data`, alive as long as the function.
pub unsafe fn disk_usage_search_fn(search: DiskUsageSearch, data: *mut c_void) -> Option<DiskUsageSearchFn> {
    // SAFETY: the caller's handler takes data
    search.map(|f| Rc::new(move |r: &mut DeepSearchRequest| unsafe { f(data, r) }) as DiskUsageSearchFn)
}

struct Charts {
    search: Option<DiskUsageSearchFn>,
    /// shown (borrowed until the next show), NULL when the groups cannot
    /// be chosen
    node: Cell<*const DiskNode>,
    /// before the folder is read, or when it has no file
    note: gtk4::Label,
    sizes: gtk4::Widget,
    ages: gtk4::Widget,
    /// the box of the two
    charts: gtk4::Widget,
}

fn titled(bx: &gtk4::Box, title: &str, chart: &gtk4::Widget) {
    let label = gtk4::Label::new(Some(title));
    label.set_xalign(0.0);
    label.add_css_class("du-section");
    bx.append(&label);
    chart.set_vexpand(true);
    bx.append(chart);
}

/// The tooltip of a group of files that can be listed in the Deep Search
/// tab: tip and the hint of the click
pub fn disk_usage_charts_search_tip(tip: &CStr) -> CString {
    let hint = tr("List These Files in Deep Search (Click / Enter)");
    let mut t = tip.to_bytes().to_vec();
    t.push(b'\n');
    t.extend_from_slice(hint.as_bytes());
    crate::glib::cstring(&t)
}

/// The static C string of a group name or label
fn texts(p: *const c_char) -> &'static CStr {
    // SAFETY: the names and labels of disk_stats are static C strings
    unsafe { CStr::from_ptr(p) }
}

/// One histogram of the groups of node; with searchable, the tooltip of a
/// group holding files tells the click
fn fill(chart: &gtk4::Widget, node: &DiskNode, tallies: &[DiskTally], name: extern "C" fn(c_int) -> *const c_char,
        label: extern "C" fn(c_int) -> *const c_char, searchable: bool) {
    let groups = tallies.iter().enumerate().map(|(i, t)| {
        let mut tip = crate::glib::cstring(&disk_group_tip(texts(name(i as c_int)), t, node.n_files, node.size));
        if searchable && t.count > 0 {
            tip = disk_usage_charts_search_tip(&tip);
        }
        HistogramGroup { label: Some(texts(label(i as c_int)).to_owned()), tip: Some(tip), count: t.count, size: t.size }
    });
    histogram_show(chart, groups.collect());
}

/// The two strings of the criteria of disk_size_criteria() / disk_age_criteria()
fn criteria(f: unsafe extern "C" fn(c_int, *mut *mut c_char, *mut *mut c_char), group: c_int)
            -> (Option<CString>, Option<CString>) {
    let (mut a, mut b): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    // SAFETY: out locations; the new strings taken here
    unsafe {
        f(group, &mut a, &mut b);
        (crate::glib::take(a).map(|v| crate::glib::cstring(&v)), crate::glib::take(b).map(|v| crate::glib::cstring(&v)))
    }
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

/// The files of a group of the folder shown, in the Deep Search tab
fn search_group(c: &Charts, size: bool, group: c_uint) {
    let node = c.node.get();
    let Some(search) = &c.search else { return };
    if node.is_null() {
        return;
    }
    // SAFETY: the node shown, alive until the next show (its contract)
    let n = unsafe { &*node };
    if size {
        if group >= SIZE_COUNT || n.sizes[group as usize].count == 0 {
            return;
        }
    } else if group >= AGE_COUNT || n.ages[group as usize].count == 0 {
        return;
    }
    // SAFETY: the live node; the new string taken here
    let folder = unsafe { crate::glib::take(disk_node_path(node)) }.map(|v| crate::glib::cstring(&v));
    let mut r = DeepSearchRequest { folder: opt_ptr(&folder), ..Default::default() };
    let (a, b) = criteria(if size { disk_size_criteria } else { disk_age_criteria }, group as c_int);
    if size {
        (r.min_size, r.max_size) = (opt_ptr(&a), opt_ptr(&b));
    } else {
        (r.after, r.before) = (opt_ptr(&a), opt_ptr(&b));
    }
    search(&mut r);
}

/// The histograms; search: a group chosen
pub fn disk_usage_charts_new(search: Option<DiskUsageSearchFn>) -> gtk4::Widget {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    bx.add_css_class("du-charts");
    bx.set_hexpand(true);
    bx.set_vexpand(true);
    let note = gtk4::Label::new(None);
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("du-muted");
    bx.append(&note);
    let left = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let right = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let sizes = histogram_chart();
    titled(&left, &tr_text("By Size"), &sizes);
    let ages = histogram_chart();
    titled(&right, &tr_text("By Last Change"), &ages);
    sizes.add_css_class("du-histogram");
    ages.add_css_class("du-histogram");
    // Side by side in a wide panel, else one over the other
    let charts = histogram_pair(left.upcast_ref(), right.upcast_ref());
    charts.set_vexpand(true);
    bx.append(&charts);
    let c = Rc::new(Charts { search, node: Cell::new(null()), note, sizes, ages, charts });
    set_rust_data(&bx, CHARTS_KEY, c);
    // SAFETY: no node
    unsafe { disk_usage_charts_show(bx.upcast_ref(), null(), false) };
    bx.upcast()
}

/// Show the files of node (borrowed until the next call); NULL: a note that
/// the charts come once the folder is read
///
/// # Safety
/// `node` is NULL or a node alive until the next call.
pub unsafe fn disk_usage_charts_show(charts: &gtk4::Widget, node: *const DiskNode, searchable: bool) {
    let Some(c) = rust_data::<_, Charts>(charts, CHARTS_KEY) else { return };
    let searchable = searchable && c.search.is_some() && !node.is_null();
    c.node.set(if searchable { node } else { null() });
    for (chart, size) in [(&c.sizes, true), (&c.ages, false)] {
        if searchable {
            let weak = Rc::downgrade(&c);
            histogram_on_activate(chart, move |bin| {
                if let Some(c) = weak.upgrade() {
                    search_group(&c, size, bin);
                }
            });
        } else {
            histogram_off_activate(chart);
        }
    }
    // SAFETY: NULL or the live node of the call
    let n = node.as_ref();
    let files = n.is_some_and(|n| n.n_files > 0);
    c.charts.set_visible(files);
    c.note.set_visible(!files);
    let Some(n) = n.filter(|_| files) else {
        c.note.set_text(&if n.is_none() { tr_text("The charts come once the folder is read") } else { tr_text("(no file)") });
        return;
    };
    fill(&c.sizes, n, &n.sizes, disk_size_name, disk_size_label, searchable);
    fill(&c.ages, n, &n.ages, disk_age_name, disk_age_label, searchable);
}
