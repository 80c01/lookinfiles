//! Unit tests of deep_search_charts (rust/lookin/src/search/deep_searchcharts.rs):
//! the charts built (hint, Show All hidden, two charts); a bar of the sizes
//! chosen with the keyboard gives its bounds to the changed handler, the
//! same bar again none; a bar of the dates its days (days, months, years;
//! the oldest years merged in the first bar, which has no bottom); both
//! together; Show All; a reset (the handler not called); folders not
//! counted. Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{all_of, click, key, visible, window};
use crate::support::{local_noon, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::search::deep_search::DeepHit;
use lookin::search::deep_search_charts::*;
use std::cell::RefCell;
use std::rc::Rc;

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

/// Bar n of chart activated (Home, Right n times, Enter); false when the chart has no bar
fn activate(chart: &gtk4::DrawingArea, n: i32) -> bool {
    if !key(chart, gdk::GDK_KEY_Home, 0) {
        return false;
    }
    for _ in 0..n {
        key(chart, gdk::GDK_KEY_Right, 0);
    }
    key(chart, gdk::GDK_KEY_Return, 0)
}

fn hit(size: u64, mtime: i64, dir: bool) -> DeepHit {
    DeepHit { path: c"/x".to_owned(), size, mtime, is_dir: dir, ..DeepHit::default() }
}

struct World {
    win: gtk4::Window,
    sizes: gtk4::DrawingArea,
    dates: gtk4::DrawingArea,
    show_all: gtk4::Button,
    seen: Rc<RefCell<Seen>>,
    charts: DeepSearchCharts,
}

fn world_new() -> World {
    let seen: Rc<RefCell<Seen>> = Rc::default();
    let s = seen.clone();
    let charts = deep_search_charts_new(move |range| {
        let mut s = s.borrow_mut();
        s.calls += 1;
        s.none = range.is_none();
        if let Some(r) = range {
            s.range = Some(*r);
        }
    });
    let win = window(charts.widget());
    win.set_default_size(900, 400);
    let areas = all_of::<gtk4::DrawingArea>(charts.widget());
    let buttons = all_of::<gtk4::Button>(charts.widget());
    assert_eq!((areas.len(), buttons.len()), (2, 1));
    World { win, sizes: areas[0].clone(), dates: areas[1].clone(), show_all: buttons[0].clone(), seen, charts }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(20);
    drop(w);
}

fn add(w: &World, h: &[DeepHit]) {
    w.charts.add(h);
    w.charts.refresh();
}

fn sizes() {
    if no_display() {
        return;
    }
    let w = world_new();
    assert!(!visible(&w.show_all));
    assert!(!activate(&w.sizes, 0)); // nothing counted: no bar
    add(
        &w,
        &[
            hit(0, local_noon(2024, 3, 1), false),
            hit(500, local_noon(2024, 3, 2), false),
            hit(5000, local_noon(2024, 3, 3), false),
        ],
    );
    // Bar 2: 1k to under 10k
    assert!(activate(&w.sizes, 2));
    assert_eq!(w.seen.borrow().calls, 1);
    assert!(!w.seen.borrow().none);
    assert_eq!(w.seen.borrow().range().min_size, 1024);
    assert_eq!(w.seen.borrow().range().max_size, 10 * 1024 - 1);
    assert_eq!(w.seen.borrow().range().first_day, 0);
    assert_eq!(w.seen.borrow().range().last_day, 0);
    assert!(visible(&w.show_all));
    // The same bar again: none
    assert!(activate(&w.sizes, 2));
    assert_eq!(w.seen.borrow().calls, 2);
    assert!(w.seen.borrow().none);
    assert!(!visible(&w.show_all));
    // Bar 0 (empty files), then Show All
    assert!(activate(&w.sizes, 0));
    assert_eq!(w.seen.borrow().range().min_size, 0);
    assert_eq!(w.seen.borrow().range().max_size, 0);
    click(&w.show_all);
    assert!(w.seen.borrow().none);
    assert!(!visible(&w.show_all));
    // A reset: the handler not called
    assert!(activate(&w.sizes, 1));
    let calls = w.seen.borrow().calls;
    w.charts.reset();
    assert_eq!(w.seen.borrow().calls, calls);
    assert!(!visible(&w.show_all));
    assert!(!activate(&w.sizes, 0));
    // Counted again: the bar chosen before the reset is not chosen
    add(&w, &[hit(500, local_noon(2024, 3, 2), false)]);
    assert!(activate(&w.sizes, 1));
    assert!(!w.seen.borrow().none);
    assert_eq!(w.seen.borrow().range().min_size, 1);
    world_free(w);
}

fn dates() {
    if no_display() {
        return;
    }
    let w = world_new();
    // Days of one month: a bar a day, from the first to the last
    add(
        &w,
        &[
            hit(10, local_noon(2024, 3, 1), false),
            hit(10, local_noon(2024, 3, 5), false),
            hit(10, local_noon(2020, 1, 1), true), /* a folder: not counted */
        ],
    );
    assert!(activate(&w.dates, 4));
    assert_eq!(w.seen.borrow().range().first_day, 20240305);
    assert_eq!(w.seen.borrow().range().last_day, 20240305);
    assert_eq!(w.seen.borrow().range().min_size, -1);
    assert_eq!(w.seen.borrow().range().max_size, -1);
    // A size chosen too: both
    assert!(activate(&w.sizes, 1));
    assert_eq!(w.seen.borrow().range().first_day, 20240305);
    assert_eq!(w.seen.borrow().range().min_size, 1);
    // More days: months; the day chosen goes (another unit)
    let calls = w.seen.borrow().calls;
    add(&w, &[hit(10, local_noon(2024, 11, 20), false)]);
    assert_eq!(w.seen.borrow().calls, calls + 1);
    assert_eq!(w.seen.borrow().range().first_day, 0);
    assert_eq!(w.seen.borrow().range().min_size, 1);
    assert!(activate(&w.dates, 0));
    assert_eq!(w.seen.borrow().range().first_day, 20240301);
    assert_eq!(w.seen.borrow().range().last_day, 20240331);
    // Only a month chosen, then years: nothing chosen any more
    click(&w.show_all);
    assert!(activate(&w.dates, 0));
    assert!(!w.seen.borrow().none);
    add(&w, &[hit(10, local_noon(1990, 5, 5), false)]);
    assert!(w.seen.borrow().none);
    assert!(!visible(&w.show_all));
    world_free(w);
}

fn merged_years() {
    if no_display() {
        return;
    }
    let w = world_new();
    add(&w, &[hit(10, local_noon(1980, 6, 1), false), hit(10, local_noon(2024, 6, 1), false)]);
    // 45 years: 24 bars, the first with the years before it
    assert!(activate(&w.dates, 0));
    assert_eq!(w.seen.borrow().range().first_day, 0);
    assert_eq!(w.seen.borrow().range().last_day, 20011231);
    assert!(activate(&w.dates, 30)); // past the end: the last bar
    assert_eq!(w.seen.borrow().range().first_day, 20240101);
    assert_eq!(w.seen.borrow().range().last_day, 20241231);
    world_free(w);
}

fn null() {
    if no_display() {
        return;
    }
    // Charts never shown: counting nothing and a refresh are harmless
    let charts = deep_search_charts_new(|_| {});
    charts.add(&[]);
    charts.refresh();
    charts.reset();
    charts.on_layout(|_| {});
    drop(charts);
}
