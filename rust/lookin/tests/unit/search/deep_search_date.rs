//! Unit tests of deep_search_date (rust/lookin/src/search/deep_search_date.rs):
//! the calendar button (icon, tooltip, popover with a calendar and a clear
//! button); shown, the calendar goes to the entry's date, else today; a day
//! of the month shown written as YYYY-MM-DD and the popover closed; a day
//! of another month only moves the calendar; the arrows; Clear empties the
//! entry. Needs a display: skipped without one.

use crate::support::gui::{all_of, click, first, has_label, last, to, window};
use gtk4::prelude::*;
use gtk4::glib;
use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use lookin::search::deep_search_date::deep_search_calendar_button;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "deep_search_date",
    display: true,
    cases: &[
        ("build", build),
        ("shown_on_date", shown_on_date),
        ("today", today),
        ("other_month", other_month),
        ("arrows", arrows),
        ("clear", clear),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    win: gtk4::Window,
    entry: gtk4::Entry,
    button: gtk4::MenuButton,
    popover: gtk4::Popover,
    cal: gtk4::Calendar,
    clear: gtk4::Button,
}

fn world_new(text: &str) -> World {
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let entry = gtk4::Entry::new();
    entry.set_text(text);
    bx.append(&entry);
    let button: gtk4::MenuButton = to(deep_search_calendar_button(&entry));
    bx.append(&button);
    let win = window(&bx);
    let popover = button.popover().unwrap();
    let inner = popover.child().unwrap();
    World { win, entry, button, popover, cal: to(first(&inner)), clear: to(last(&inner)) }
}

fn world_free(w: World) {
    w.button.popdown();
    spin(30);
    w.win.destroy();
    spin(30);
}

fn cal_date(cal: &gtk4::Calendar) -> String {
    cal.date().format("%Y-%m-%d").unwrap().into()
}

fn pick(cal: &gtk4::Calendar, y: c_int, m: c_int, d: c_int) {
    cal.select_day(&glib::DateTime::from_local(y, m, d, 0, 0, 0.0).unwrap());
}

fn text(w: &World) -> String {
    w.entry.text().into()
}

fn popover_visible(w: &World) -> bool {
    w.popover.get_visible()
}

fn build() {
    if no_display() {
        return;
    }
    let w = world_new("");
    assert_eq!(w.button.tooltip_text().as_deref(), Some("Pick a Day"));
    assert!(!w.button.has_frame());
    assert!(!w.button.gets_focus_on_click());
    assert_eq!(w.clear.halign(), gtk4::Align::End);
    assert!(has_label(&w.clear, "Clear the Date"));
    world_free(w);
}

fn shown_on_date() {
    if no_display() {
        return;
    }
    let w = world_new("2021-07-04");
    w.button.popup();
    spin(30);
    assert!(popover_visible(&w));
    assert_eq!(cal_date(&w.cal), "2021-07-04");
    // Shown on the date: the entry unchanged
    assert_eq!(text(&w), "2021-07-04");
    // A day of that month: written, the popover closed
    pick(&w.cal, 2021, 7, 19);
    spin(30);
    assert_eq!(text(&w), "2021-07-19");
    assert!(!popover_visible(&w));
    world_free(w);
}

fn today() {
    if no_display() {
        return;
    }
    // Shown on a date first, so that the calendar is elsewhere
    let w = world_new("2021-07-04");
    w.button.popup();
    spin(30);
    w.button.popdown();
    spin(30);
    w.entry.set_text("not a date");
    let today = glib::DateTime::now_local().unwrap().format("%Y-%m-%d").unwrap();
    w.button.popup();
    spin(30);
    assert_eq!(cal_date(&w.cal), today);
    assert_eq!(text(&w), "not a date");
    world_free(w);
}

fn other_month() {
    if no_display() {
        return;
    }
    let w = world_new("2020-02-10");
    w.button.popup();
    spin(30);
    // A day of the next month (clicked in the grid): the calendar moves, nothing written
    pick(&w.cal, 2020, 3, 2);
    spin(30);
    assert_eq!(text(&w), "2020-02-10");
    assert!(popover_visible(&w));
    // Then a day of that month: written
    pick(&w.cal, 2020, 3, 5);
    spin(30);
    assert_eq!(text(&w), "2020-03-05");
    assert!(!popover_visible(&w));
    world_free(w);
}

fn arrows() {
    if no_display() {
        return;
    }
    let w = world_new("2022-05-10");
    w.button.popup();
    spin(30);
    let arrows = all_of::<gtk4::Button>(&w.cal);
    assert_eq!(arrows.len(), 4);
    // Each arrow moves the calendar, nothing written
    for a in &arrows {
        let before = cal_date(&w.cal);
        click(a);
        let after = cal_date(&w.cal);
        assert_ne!(before, after);
        assert_eq!(text(&w), "2022-05-10");
    }
    // An arrow, then a day of the month it moved to: written
    click(arrows.last().unwrap());
    let (y, m) = (w.cal.date().year(), w.cal.date().month());
    pick(&w.cal, y, m, 3);
    spin(20);
    assert_eq!(text(&w), format!("{y:04}-{m:02}-03"));
    world_free(w);
}

fn clear() {
    if no_display() {
        return;
    }
    let w = world_new("2024-01-31");
    w.button.popup();
    spin(30);
    click(&w.clear);
    spin(30);
    assert_eq!(text(&w), "");
    assert!(!popover_visible(&w));
    world_free(w);
}
