//! git_stats_charts: the three charts' heights and class, their tooltips (on
//! a day square, on a punch card cell only with statistics, on a bar and not
//! under the bars, never for the keyboard), the bars of months and of years
//! drawn, a call on another widget. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{keyboard_tooltip_at, render, tooltip_at, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::git::git_stats::{git_stats_add, git_stats_finish, git_stats_new, GitStats};
use lookin::git::git_stats_charts::{git_stats_chart_new, git_stats_chart_set, GitStatsChart};
use std::ffi::c_int;

pub const SUITE: Suite =
    Suite { name: "git_stats_charts", display: true, cases: &[("charts", charts)], init: Some(init), ..Suite::BASE };

// GitChartKind (git/git_stats_charts.rs)
use lookin::git::git_stats_charts::{GIT_CHART_CALENDAR, GIT_CHART_MONTHS, GIT_CHART_PUNCH};

fn init() {
    setenv("LANGUAGE", "C");
}

fn tip_at(chart: &GitStatsChart, x: i32, y: i32) -> bool {
    tooltip_at(chart, x, y)
}

fn painted(w: &impl AsRef<Widget>) -> usize {
    let mut s = render(w);
    crate::support::display::painted(&mut s)
}

fn set(chart: &impl AsRef<Widget>, st: Option<&GitStats>) {
    git_stats_chart_set(chart.as_ref(), st);
}

fn add(st: &mut GitStats, time: i64, offset: c_int, who: &str) {
    git_stats_add(st, time, offset, who.as_bytes());
}

fn charts() {
    if no_display() {
        return;
    }
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    bx.set_size_request(900, -1);
    let (cal, punch, months) = (
        &git_stats_chart_new(GIT_CHART_CALENDAR),
        &git_stats_chart_new(GIT_CHART_PUNCH),
        &git_stats_chart_new(GIT_CHART_MONTHS),
    );
    bx.append(cal);
    bx.append(punch);
    bx.append(months);
    assert_eq!(cal.content_height(), 18 + 7 * 16);
    assert_eq!(punch.content_height(), 18 + 7 * 22);
    assert_eq!(months.content_height(), 110 + 18);
    assert!(cal.has_css_class("git-chart"));
    assert!(punch.has_tooltip());
    let win = window(&bx);

    // Empty: the calendar's squares have tooltips, the punch card and the
    // bars none
    let empty_months = painted(months);
    let w = cal.width();
    assert!(tip_at(cal, w - 30, 30));
    assert!(!keyboard_tooltip_at(cal, w - 30, 30));
    assert!(!tip_at(cal, 2, 2));
    assert!(!tip_at(punch, w / 2, 60));
    assert!(!tip_at(months, 5, 50));

    let mut st = git_stats_new();
    let now = glib::real_time() / 1_000_000;
    for i in 0..30i64 {
        add(&mut st, now - i * 86400 * 7, 60, if i % 3 != 0 { "Ann" } else { "Bob" });
    }
    git_stats_finish(&mut st);
    let st = Some(&st);
    set(cal, st);
    set(punch, st);
    set(months, st);
    assert!(tip_at(punch, w / 2, 60));
    assert!(tip_at(months, 5, 50));
    assert!(!tip_at(months, 5, 115)); // under the bars
    assert!(!tip_at(months, w - 2, 50)); // past the last bar (narrow slots on the left)
    assert!(painted(months) > empty_months);

    // Twelve years: a bar per year
    let mut years = git_stats_new();
    for i in 0..12i64 {
        add(&mut years, now - i * 365 * 86400, 0, "Ann");
    }
    git_stats_finish(&mut years);
    set(months, Some(&years));
    assert!(tip_at(months, 5, 50));
    assert!(tip_at(months, 28 * 11 + 5, 50)); // 12 years spanned: 12 bars of 28
    assert!(!tip_at(months, 28 * 12 + 5, 50));

    let other = gtk4::Label::new(Some("x"));
    set(&other, st);
    set(cal, None);
    set(punch, None);
    set(months, None);
    assert!(!tip_at(punch, w / 2, 60));
    assert_eq!(painted(months), empty_months);
    win.destroy();
}
