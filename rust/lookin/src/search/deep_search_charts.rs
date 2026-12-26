//! The charts of the Deep Search tab (search/deep_search_charts.rs),
//! under its results: the files found by size (the groups of the Disk
//! Usage tab: empty, under 1k... 10G and more) and by day of last change
//! (days, months or years, the finest that fits; the oldest years merged in
//! one), each a histogram of their number and of their room (histogram.rs),
//! filled while the search runs. A click on a bar (or Enter on it) shows
//! only its files in the list, a second one shows them all again, as does
//! the Show All button; a size and a date chosen together both apply.
//! Folders are not counted. The two charts are side by side in a wide
//! panel, else one over the other.

#![forbid(unsafe_code)]

use crate::core::date_bins::DateUnit;
use crate::core::date_bins::{
    date_bins_day_span, date_bins_days, date_bins_key, date_bins_label, date_bins_name, date_bins_next, date_bins_span,
    date_bins_unit,
};
use crate::core::disk_scan::{disk_size_bounds, disk_size_of, DiskTally, DISK_SIZE_COUNT};
use crate::core::disk_stats::{disk_group_tip, disk_size_texts};
use crate::gettext::tr;
use crate::glib::printf_s;
use crate::search::deep_search::DeepHit;
use crate::theme::icons::{icon_button, icon_button_content};
use crate::widgets::histogram::{
    histogram_chart, histogram_on_activate, histogram_pair, histogram_pair_on_changed, histogram_select,
    histogram_show, HistogramGroup,
};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

const DATE_GROUPS_MAX: u32 = 24; // bars of the dates at most

/// The bars chosen: the files listed (sizes and days inclusive; -1 / 0:
/// no bound)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeepSearchRange {
    pub min_size: i64,
    pub max_size: i64,
    pub first_day: i32,
    pub last_day: i32,
}

/// A bar of the dates
#[derive(Clone, Copy)]
struct DateGroup {
    key: i32,       // date_bins key
    first_day: i32, // 0: no bottom (the oldest years merged)
    last_day: i32,
    tally: DiskTally,
}

/// What was counted and chosen
struct State {
    sizes: [DiskTally; DISK_SIZE_COUNT],
    days: HashMap<i32, DiskTally>, // day (YYYYMMDD) -> tally
    n_files: u64,
    size: u64,
    first_day: i32, // oldest and newest day counted, 0: none
    last_day: i32,
    dirty: bool,    // counted since the last refresh
    day_start: i64, // the last day met, its times [day_start, day_end)
    day_end: i64,
    day: i32,

    groups: Vec<DateGroup>, // the bars of the dates shown
    unit: DateUnit,

    size_chosen: i32, // DiskSize, -1: none
    date_chosen: bool,
    date_unit: DateUnit, // the bar chosen: its unit and key
    date_key: i32,
}

struct Inner {
    widget: gtk4::Box,
    pair: gtk4::Widget, // the two charts, side by side or one over the other
    sizes_chart: gtk4::Widget,
    dates_chart: gtk4::Widget,
    show_all: gtk4::Button,
    changed: Box<dyn Fn(Option<&DeepSearchRange>)>,
    st: RefCell<State>,
}

/// The charts (a handle: clones share them)
#[derive(Clone)]
pub struct DeepSearchCharts(Rc<Inner>);

impl State {
    /// The range of the bars chosen; None when none is
    fn chosen_range(&self) -> Option<DeepSearchRange> {
        let mut range = DeepSearchRange { min_size: -1, max_size: -1, first_day: 0, last_day: 0 };
        if self.size_chosen >= 0 {
            (range.min_size, range.max_size) = disk_size_bounds(self.size_chosen);
        }
        if self.date_chosen {
            for g in self.groups.iter().filter(|g| g.key == self.date_key) {
                range.first_day = g.first_day;
                range.last_day = g.last_day;
            }
        }
        (self.size_chosen >= 0 || self.date_chosen).then_some(range)
    }

    fn size_groups(&self) -> Vec<HistogramGroup> {
        if self.n_files == 0 {
            return Vec::new();
        }
        (0..DISK_SIZE_COUNT)
            .map(|g| {
                let (label, name) = disk_size_texts(g as i32);
                let tip = disk_group_tip(name, &self.sizes[g], self.n_files, self.size);
                HistogramGroup {
                    label: Some(label.to_owned()),
                    tip: Some(crate::glib::lossy(&tip)),
                    count: self.sizes[g].count,
                    size: self.sizes[g].size,
                }
            })
            .collect()
    }

    /// The bars of the dates from what was counted
    fn build_groups(&mut self) {
        self.groups.clear();
        if self.n_files == 0 {
            return;
        }
        self.unit = date_bins_unit(self.first_day, self.last_day, DATE_GROUPS_MAX);
        let mut start = date_bins_key(self.first_day, self.unit);
        let end = date_bins_key(self.last_day, self.unit);
        let merged = date_bins_span(start, end, self.unit) > DATE_GROUPS_MAX; // years only
        if merged {
            start = end - (DATE_GROUPS_MAX as i32 - 1);
        }
        let mut key = start;
        while key <= end {
            let mut g = DateGroup { key, first_day: 0, last_day: 0, tally: DiskTally::default() };
            (g.first_day, g.last_day) = date_bins_days(key, self.unit);
            if merged && key == start {
                g.first_day = 0;
            }
            self.groups.push(g);
            key = date_bins_next(key, self.unit);
        }
        for (&day, v) in self.days.iter() {
            let key = date_bins_key(day, self.unit);
            let i = if key <= start { 0 } else { date_bins_span(start, key, self.unit).wrapping_sub(1) } as usize;
            if let Some(g) = self.groups.get_mut(i) {
                g.tally.count += v.count;
                g.tally.size += v.size;
            }
        }
    }

    /// The bars of the dates, and the one chosen among them (-1: none)
    fn date_groups(&mut self) -> (Vec<HistogramGroup>, i32) {
        self.build_groups();
        let mut chosen = -1;
        let mut bins = Vec::with_capacity(self.groups.len());
        for (i, g) in self.groups.iter().enumerate() {
            let mut label = date_bins_label(g.key, self.unit).into_bytes();
            let mut name = date_bins_name(g.key, self.unit).into_bytes();
            if g.first_day == 0 {
                // The oldest years merged in the first bar
                label = [b"\xe2\x89\xa4".as_slice(), &label].concat();
                // TRANSLATORS: a bar of the dates: the files of this year and of the years before
                name = printf_s(&tr("%s and before"), &name);
            }
            let tip = disk_group_tip(&crate::glib::lossy(&name), &g.tally, self.n_files, self.size);
            bins.push(HistogramGroup {
                label: Some(crate::glib::lossy(&label)),
                tip: Some(crate::glib::lossy(&tip)),
                count: g.tally.count,
                size: g.tally.size,
            });
            if self.date_chosen && self.date_unit == self.unit && g.key == self.date_key {
                chosen = i as i32;
            }
        }
        (bins, chosen)
    }
}

impl Inner {
    /// The bars chosen changed: Show All, the handler (no borrow held)
    fn notify(&self) {
        let range = self.st.borrow().chosen_range();
        self.show_all.set_visible(range.is_some());
        (self.changed)(range.as_ref());
    }

    fn show_sizes(&self) {
        let (bins, chosen) = {
            let st = self.st.borrow();
            (st.size_groups(), st.size_chosen)
        };
        histogram_show(&self.sizes_chart, bins);
        histogram_select(&self.sizes_chart, chosen);
    }

    fn show_dates(&self) {
        let (bins, chosen) = self.st.borrow_mut().date_groups();
        histogram_show(&self.dates_chart, bins);
        histogram_select(&self.dates_chart, chosen);
        let lost = {
            let mut st = self.st.borrow_mut();
            let lost = st.date_chosen && chosen < 0;
            if lost {
                // The bars changed under the one chosen (another unit): it goes
                st.date_chosen = false;
            }
            lost
        };
        if lost {
            self.notify();
        }
    }

    fn on_size_bar(&self, bin: u32) {
        let chosen = {
            let mut st = self.st.borrow_mut();
            st.size_chosen = if st.size_chosen == bin as i32 { -1 } else { bin as i32 };
            st.size_chosen
        };
        histogram_select(&self.sizes_chart, chosen);
        self.notify();
    }

    fn on_date_bar(&self, bin: u32) {
        let same = {
            let mut st = self.st.borrow_mut();
            let Some(key) = st.groups.get(bin as usize).map(|g| g.key) else { return };
            let same = st.date_chosen && st.date_unit == st.unit && st.date_key == key;
            st.date_chosen = !same;
            st.date_unit = st.unit;
            st.date_key = key;
            same
        };
        histogram_select(&self.dates_chart, if same { -1 } else { bin as i32 });
        self.notify();
    }

    fn on_show_all(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.size_chosen = -1;
            st.date_chosen = false;
        }
        histogram_select(&self.sizes_chart, -1);
        histogram_select(&self.dates_chart, -1);
        self.notify();
    }
}

fn column(title: &str, chart: &gtk4::Widget) -> gtk4::Widget {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let label = gtk4::Label::new(Some(title));
    label.set_xalign(0.0);
    label.add_css_class("ds-chart-title");
    bx.append(&label);
    chart.set_vexpand(true);
    bx.append(chart);
    bx.set_hexpand(true);
    bx.upcast()
}

impl DeepSearchCharts {
    /// changed(range): the bars chosen changed; range None: none
    pub fn new(changed: impl Fn(Option<&DeepSearchRange>) + 'static) -> DeepSearchCharts {
        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        bx.add_css_class("ds-charts");
        let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let hint = gtk4::Label::new(Some(&tr("Click a bar to list only its files")));
        hint.set_xalign(0.0);
        hint.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        hint.set_hexpand(true);
        hint.add_css_class("ds-chart-hint");
        head.append(&hint);
        let show_all = icon_button("edit-clear", Some(&tr("List Every Result Again")));
        icon_button_content(&show_all, "edit-clear", Some(&tr("Show All")));
        show_all.set_visible(false);
        head.append(&show_all);
        bx.append(&head);

        let sizes_chart = histogram_chart();
        let sizes = column(&tr("By Size"), &sizes_chart);
        let dates_chart = histogram_chart();
        let dates = column(&tr("By Last Change"), &dates_chart);
        // Side by side in a wide panel, else one over the other
        let pair = histogram_pair(&sizes, &dates);
        pair.set_vexpand(true); // the height the pane gives
        sizes.set_vexpand(true);
        dates.set_vexpand(true);
        bx.append(&pair);

        let inner = Rc::new(Inner {
            widget: bx,
            pair,
            sizes_chart,
            dates_chart,
            show_all,
            changed: Box::new(changed),
            st: RefCell::new(State {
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
                unit: DateUnit::Day,
                size_chosen: -1,
                date_chosen: false,
                date_unit: DateUnit::Day,
                date_key: 0,
            }),
        });
        let weak: Weak<Inner> = Rc::downgrade(&inner);
        inner.show_all.connect_clicked(gtk4::glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(c) = weak.upgrade() {
                    c.on_show_all();
                }
            }
        ));
        histogram_on_activate(
            &inner.sizes_chart,
            gtk4::glib::clone!(
                #[strong]
                weak,
                move |bin| {
                    if let Some(c) = weak.upgrade() {
                        c.on_size_bar(bin);
                    }
                }
            ),
        );
        histogram_on_activate(&inner.dates_chart, move |bin| {
            if let Some(c) = weak.upgrade() {
                c.on_date_bar(bin);
            }
        });
        DeepSearchCharts(inner)
    }

    /// The box holding the charts
    pub fn widget(&self) -> gtk4::Widget {
        self.0.widget.clone().upcast()
    }

    /// No file counted, no bar chosen (changed is not called)
    pub fn reset(&self) {
        {
            let mut st = self.0.st.borrow_mut();
            st.sizes = [DiskTally::default(); DISK_SIZE_COUNT];
            st.days.clear();
            st.n_files = 0;
            st.size = 0;
            st.first_day = 0;
            st.last_day = 0;
            st.size_chosen = -1;
            st.date_chosen = false;
            st.dirty = true;
        }
        self.0.show_all.set_visible(false);
        self.refresh();
    }

    /// Count hits
    pub fn add(&self, hits: &[DeepHit]) {
        let mut st = self.0.st.borrow_mut();
        let c = &mut *st;
        for h in hits.iter().filter(|h| !h.is_dir) {
            let s = &mut c.sizes[disk_size_of(h.size) as usize];
            s.count += 1;
            s.size += h.size;
            if h.mtime < c.day_start || h.mtime >= c.day_end {
                (c.day, c.day_start, c.day_end) = date_bins_day_span(h.mtime);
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
    pub fn refresh(&self) {
        if !std::mem::take(&mut self.0.st.borrow_mut().dirty) {
            return;
        }
        self.0.show_sizes();
        self.0.show_dates();
    }

    /// changed(side_by_side): the two charts went side by side or one over
    /// the other (the panel width crossed the threshold), so that what
    /// holds them may give them their height again
    pub fn on_layout(&self, changed: impl Fn(bool) + 'static) {
        histogram_pair_on_changed(&self.0.pair, changed);
    }
}
