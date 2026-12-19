//! git_stats_charts: the three charts' heights and class, their tooltips (on
//! a day square, on a punch card cell only with statistics, on a bar and not
//! under the bars, never for the keyboard), the bars of months and of years
//! drawn, a call on another widget. Needs a display.

use crate::support::display::{self, no_display};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::git::git_stats::{git_stats_add, git_stats_finish, git_stats_new, GitStats};
use lookin::git::git_stats_charts::{git_stats_chart_new, git_stats_chart_set};
use std::ffi::c_int;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "git_stats_charts",
    display: true,
    cases: &[("charts", charts)],
    init: Some(init),
    ..Suite::BASE
};

// GitChartKind (git/git_stats_charts.rs)
use lookin::git::git_stats_charts::{GIT_CHART_CALENDAR, GIT_CHART_MONTHS, GIT_CHART_PUNCH};

fn init() {
    setenv("LANGUAGE", "C");
}

fn tip_at(chart: *mut GtkWidget, x: i32, y: i32, keyboard: bool) -> bool {
    // SAFETY: a live widget; the tooltip object is dropped after the signal
    unsafe {
        let tooltip = glib::gobject_ffi::g_object_new(g::gtk_tooltip_get_type(), null());
        let mut shown: glib::ffi::gboolean = 0;
        glib::gobject_ffi::g_signal_emit_by_name(
            chart.cast(),
            c"query-tooltip".as_ptr(),
            x as c_int,
            y as c_int,
            keyboard as glib::ffi::gboolean,
            tooltip,
            &mut shown as *mut glib::ffi::gboolean,
        );
        glib::gobject_ffi::g_object_unref(tooltip);
        shown != 0
    }
}

fn painted(w: *mut GtkWidget) -> usize {
    // SAFETY: a mapped widget
    let mut s = unsafe { display::render(w) };
    display::painted(&mut s)
}

fn set(chart: *mut GtkWidget, st: Option<&GitStats>) {
    // SAFETY: a live widget, borrowed for the call
    let chart: glib::translate::Borrowed<gtk4::Widget> = unsafe { glib::translate::from_glib_borrow(chart) };
    git_stats_chart_set(&chart, st);
}

fn ptr(chart: &lookin::git::git_stats_charts::GitStatsChart) -> *mut GtkWidget {
    glib::prelude::ObjectType::as_ptr(gtk4::prelude::Cast::upcast_ref::<gtk4::Widget>(chart))
}

fn add(st: &mut GitStats, time: i64, offset: c_int, who: &std::ffi::CStr) {
    git_stats_add(st, time, offset, who.to_bytes());
}

fn charts() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the widgets live until the window goes
    unsafe {
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(bx, 900, -1);
        let (cal_obj, punch_obj, months_obj) =
            (git_stats_chart_new(GIT_CHART_CALENDAR), git_stats_chart_new(GIT_CHART_PUNCH), git_stats_chart_new(GIT_CHART_MONTHS));
        let (cal, punch, months) = (ptr(&cal_obj), ptr(&punch_obj), ptr(&months_obj));
        g::gtk_box_append(bx.cast(), cal);
        g::gtk_box_append(bx.cast(), punch);
        g::gtk_box_append(bx.cast(), months);
        assert_eq!(g::gtk_drawing_area_get_content_height(cal.cast()), 18 + 7 * 16);
        assert_eq!(g::gtk_drawing_area_get_content_height(punch.cast()), 18 + 7 * 22);
        assert_eq!(g::gtk_drawing_area_get_content_height(months.cast()), 110 + 18);
        assert!(g::gtk_widget_has_css_class(cal, c"git-chart".as_ptr()) != 0);
        assert!(g::gtk_widget_get_has_tooltip(punch) != 0);
        let win = display::window(bx);

        // Empty: the calendar's squares have tooltips, the punch card and the
        // bars none
        let empty_months = painted(months);
        let w = g::gtk_widget_get_width(cal);
        assert!(tip_at(cal, w - 30, 30, false));
        assert!(!tip_at(cal, w - 30, 30, true));
        assert!(!tip_at(cal, 2, 2, false));
        assert!(!tip_at(punch, w / 2, 60, false));
        assert!(!tip_at(months, 5, 50, false));

        let mut st = git_stats_new();
        let now = glib::ffi::g_get_real_time() / 1_000_000;
        for i in 0..30i64 {
            add(&mut st, now - i * 86400 * 7, 60, if i % 3 != 0 { c"Ann" } else { c"Bob" });
        }
        git_stats_finish(&mut st);
        let st = Some(&st);
        set(cal, st);
        set(punch, st);
        set(months, st);
        assert!(tip_at(punch, w / 2, 60, false));
        assert!(tip_at(months, 5, 50, false));
        assert!(!tip_at(months, 5, 115, false)); // under the bars
        assert!(!tip_at(months, w - 2, 50, false)); // past the last bar (narrow slots on the left)
        assert!(painted(months) > empty_months);

        // Twelve years: a bar per year
        let mut years = git_stats_new();
        for i in 0..12i64 {
            add(&mut years, now - i * 365 * 86400, 0, c"Ann");
        }
        git_stats_finish(&mut years);
        set(months, Some(&years));
        assert!(tip_at(months, 5, 50, false));
        assert!(tip_at(months, 28 * 11 + 5, 50, false)); // 12 years spanned: 12 bars of 28
        assert!(!tip_at(months, 28 * 12 + 5, 50, false));

        let other = g::gtk_label_new(c"x".as_ptr());
        glib::gobject_ffi::g_object_ref_sink(other.cast());
        set(other, st);
        glib::gobject_ffi::g_object_unref(other.cast());
        set(cal, None);
        set(punch, None);
        set(months, None);
        assert!(!tip_at(punch, w / 2, 60, false));
        assert_eq!(painted(months), empty_months);
        g::gtk_window_destroy(win.cast());
    }
}
