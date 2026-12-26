//! The histograms of the Disk Usage tab (diskuse/disk_usage_charts.rs),
//! one of the views under its breakdown: the files of the folder shown and
//! of everything below it by size (empty, under 1k... 10G and more) and by
//! age (less than a day... over 3 years), each a histogram of their number
//! and of their room (histogram.rs), from the groups the scan keeps for
//! every folder. A click on a group (Enter on the one with the focus) asks
//! for a Deep Search of its files below the folder.
#![forbid(unsafe_code)]

use crate::core::app_types::DeepSearchRequest;
use crate::core::disk_scan::{DiskFolder, DiskNode, DiskTally};
use crate::core::disk_stats::{
    disk_age_criteria, disk_age_label, disk_age_name, disk_group_tip, disk_size_criteria, disk_size_label,
    disk_size_name,
};
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::widgets::histogram::{
    histogram_chart, histogram_off_activate, histogram_on_activate, histogram_pair, histogram_show, HistogramGroup,
};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::rc::Rc;

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

const CHARTS_KEY: &str = "lookin-disk-usage-charts";

/// A group chosen: the Deep Search of its files
pub type DiskUsageSearchFn = Rc<dyn Fn(DeepSearchRequest)>;

struct Charts {
    search: Option<DiskUsageSearchFn>,
    /// shown, None when the groups cannot be chosen
    folder: RefCell<Option<DiskFolder>>,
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

/// One histogram of the groups of node; with searchable, the tooltip of a
/// group holding files tells the click
fn fill(
    chart: &gtk4::Widget,
    node: &DiskNode,
    tallies: &[DiskTally],
    name: fn(c_int) -> &'static CStr,
    label: fn(c_int) -> &'static CStr,
    searchable: bool,
) {
    let groups = tallies.iter().enumerate().map(|(i, t)| {
        let mut tip = crate::glib::cstring(&disk_group_tip(name(i as c_int), t, node.n_files, node.size));
        if searchable && t.count > 0 {
            tip = disk_usage_charts_search_tip(&tip);
        }
        HistogramGroup { label: Some(label(i as c_int).to_owned()), tip: Some(tip), count: t.count, size: t.size }
    });
    histogram_show(chart, groups.collect());
}

/// The two strings of the criteria of disk_size_criteria() / disk_age_criteria()
fn criteria(f: fn(c_int) -> (Option<String>, Option<String>), group: c_int) -> (Option<CString>, Option<CString>) {
    let (a, b) = f(group);
    (a.map(|v| crate::glib::cstring(v.as_bytes())), b.map(|v| crate::glib::cstring(v.as_bytes())))
}

/// The files of a group of the folder shown, in the Deep Search tab
fn search_group(c: &Charts, size: bool, group: c_uint) {
    let Some(search) = &c.search else { return };
    let Some(folder) = c.folder.borrow().clone() else { return };
    let n = folder.values();
    let tallies = if size { &n.sizes[..] } else { &n.ages[..] };
    if tallies.get(group as usize).is_none_or(|t| t.count == 0) {
        return;
    }
    let folder = Some(crate::glib::cstring(&folder.path()));
    let (a, b) = criteria(if size { disk_size_criteria } else { disk_age_criteria }, group as c_int);
    search(if size {
        DeepSearchRequest { folder, min_size: a, max_size: b, ..Default::default() }
    } else {
        DeepSearchRequest { folder, after: a, before: b, ..Default::default() }
    });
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
    let c = Rc::new(Charts { search, folder: RefCell::new(None), note, sizes, ages, charts });
    set_rust_data(&bx, CHARTS_KEY, c);
    disk_usage_charts_show(bx.upcast_ref(), None, false);
    bx.upcast()
}

/// Show the files of folder; None: a note that the charts come once the
/// folder is read
pub fn disk_usage_charts_show(charts: &gtk4::Widget, folder: Option<&DiskFolder>, searchable: bool) {
    let Some(c) = rust_data::<_, Charts>(charts, CHARTS_KEY) else { return };
    let searchable = searchable && c.search.is_some() && folder.is_some();
    c.folder.replace(folder.filter(|_| searchable).cloned());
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
    let n = folder.map(DiskFolder::values);
    let files = n.as_ref().is_some_and(|n| n.n_files > 0);
    c.charts.set_visible(files);
    c.note.set_visible(!files);
    let Some(n) = &n.filter(|_| files) else {
        c.note.set_text(&if folder.is_none() {
            tr_text("The charts come once the folder is read")
        } else {
            tr_text("(no file)")
        });
        return;
    };
    fill(&c.sizes, n, &n.sizes, disk_size_name, disk_size_label, searchable);
    fill(&c.ages, n, &n.ages, disk_age_name, disk_age_label, searchable);
}
