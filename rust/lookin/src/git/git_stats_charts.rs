//! The charts of the Statistics view of the Git tab
//! (src/git/git_stats_charts.h): GtkDrawingAreas in the palette colours, a
//! tooltip on each cell or bar:
//! - the activity of the last 53 weeks, a square per day (a column per week,
//!   Monday on top), darker with more commits;
//! - the punch card: a circle per day of the week and hour, larger with more
//!   commits (in each author's time zone);
//! - the commits per month (per year past six years) from the first commit.
//!
//! Written on the C API of GTK, as the C was.

use crate::cmacros::{clamp, max, min};
use crate::gettext::ntr;
use crate::git::git_stats::{git_stats_day_of, git_stats_on_day, git_stats_weekday, GitStats};
use crate::glib::array_items;
use crate::theme::palette::{palette_rgb, PAL_ACCENT, PAL_BG_INPUT, PAL_BORDER, PAL_FG_SUBTLE};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

// GitChartKind
pub const GIT_CHART_CALENDAR: c_int = 0;
pub const GIT_CHART_PUNCH: c_int = 1;
pub const GIT_CHART_MONTHS: c_int = 2;

const CHART_KEY: &CStr = c"lookin-git-chart";
const WEEKS: c_int = 53;
/// row of the month / hour labels
const TOP_H: f64 = 18.0;
const CAL_MAX_CELL: f64 = 16.0;
const CAL_MIN_CELL: f64 = 6.0;
const PUNCH_ROW: f64 = 22.0;
/// height of the bars
const MONTHS_H: f64 = 110.0;
const MONTHS_LABEL_H: f64 = 18.0;
/// Past this many months, one bar per year
const MONTHS_MAX: c_uint = 72;
/// Widest slot of a bar
const MONTHS_MAX_SLOT: f64 = 28.0;
const G_PI: f64 = std::f64::consts::PI;

struct Bar {
    /// under the bar, NULL: none
    label: *mut c_char,
    tip: *mut c_char,
    count: c_uint,
}

impl Drop for Bar {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup_printf(), owned
        unsafe {
            glib::g_free(self.label.cast());
            glib::g_free(self.tip.cast());
        }
    }
}

struct Chart {
    kind: c_int,
    area: *mut Widget,
    /// borrowed
    stats: *const GitStats,
    /// GIT_CHART_MONTHS
    bars: Vec<Bar>,
    /// day number of today, here
    today: c_int,
}

unsafe extern "C" fn chart_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Chart));
}

unsafe fn set_color(cr: *mut cairo::cairo_t, role: usize, alpha: f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgba(cr, r, g, b, alpha);
}

unsafe fn text_width(layout: *mut pango::PangoLayout, text: *const c_char) -> c_int {
    pango::pango_layout_set_text(layout, text, -1);
    let (mut w, mut h) = (0, 0);
    pango::pango_layout_get_pixel_size(layout, &mut w, &mut h);
    w
}

/// text with its left edge at x (or centred on x), its top at y
unsafe fn draw_text(cr: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, text: *const c_char, x: f64, y: f64,
                    centred: bool) {
    let w = text_width(layout, text);
    set_color(cr, PAL_FG_SUBTLE, 1.0);
    cairo::cairo_move_to(cr, if centred { x - w as f64 / 2.0 } else { x }, y);
    pango_cairo_show_layout(cr.cast(), layout.cast());
}

/// The date of a day number, formatted (strftime format)
unsafe fn day_text(day: c_int, format: &CStr) -> *mut c_char {
    let t = glib::g_date_time_new_from_unix_utc(day as i64 * 86400);
    let text = if t.is_null() { null_mut() } else { glib::g_date_time_format(t, format.as_ptr()) };
    if !t.is_null() {
        glib::g_date_time_unref(t);
    }
    if text.is_null() {
        glib::g_strdup(c"".as_ptr())
    } else {
        text
    }
}

/// Short name of day of the week w (0: Monday) in the current language
unsafe fn weekday_name(w: c_int, full: bool) -> *mut c_char {
    day_text(4 + w, if full { c"%A" } else { c"%a" }) // day 4, 1970-01-05, was a Monday
}

unsafe fn today_here() -> c_int {
    let now = glib::g_date_time_new_now_local();
    let offset = (glib::g_date_time_get_utc_offset(now) / glib::G_TIME_SPAN_MINUTE) as c_int;
    let day = git_stats_day_of(glib::g_date_time_to_unix(now), offset);
    glib::g_date_time_unref(now);
    day
}

// --- Activity of the last weeks

/// Width of the weekday labels on the left
unsafe fn label_width(layout: *mut pango::PangoLayout) -> f64 {
    let mut widest = 0;
    for w in 0..7 {
        let name = weekday_name(w, false);
        widest = max(widest, text_width(layout, name));
        glib::g_free(name.cast());
    }
    widest as f64 + 8.0
}

fn calendar_cell(width: f64, left: f64) -> f64 {
    clamp(((width - left) / WEEKS as f64).floor(), CAL_MIN_CELL, CAL_MAX_CELL)
}

/// The day number of the first square (the Monday 52 weeks before this week's)
fn calendar_start(c: &Chart) -> c_int {
    c.today - git_stats_weekday(c.today) - (WEEKS - 1) * 7
}

unsafe fn max_day(c: &Chart) -> c_uint {
    let mut top = 0;
    let start = calendar_start(c);
    for d in start..=c.today {
        top = max(top, git_stats_on_day(c.stats, d));
    }
    top
}

/// Darker with more commits: four steps of the accent over the empty colour
unsafe fn day_color(cr: *mut cairo::cairo_t, n: c_uint, top: c_uint) {
    if n == 0 || top == 0 {
        set_color(cr, PAL_BG_INPUT, 1.0);
        return;
    }
    let f = n as f64 / top as f64;
    let alpha = if f <= 0.25 {
        0.35
    } else if f <= 0.5 {
        0.55
    } else if f <= 0.75 {
        0.78
    } else {
        1.0
    };
    set_color(cr, PAL_ACCENT, alpha);
}

unsafe fn draw_calendar(c: &Chart, cr: *mut cairo::cairo_t, width: c_int, layout: *mut pango::PangoLayout) {
    let left = label_width(layout);
    let cell = calendar_cell(width as f64, left);
    let start = calendar_start(c);
    let top = if c.stats.is_null() { 0 } else { max_day(c) };
    let mut last_label = -10;
    for col in 0..WEEKS {
        let first = start + col * 7;
        let dom = day_text(first, c"%d");
        if libc::atoi(dom) <= 7 && col - last_label >= 3 {
            // a month starts in this week
            let month = day_text(first, c"%b");
            draw_text(cr, layout, month, left + col as f64 * cell, 0.0, false);
            glib::g_free(month.cast());
            last_label = col;
        }
        glib::g_free(dom.cast());
        for row in 0..7 {
            let day = first + row;
            if day > c.today {
                break;
            }
            day_color(cr, if c.stats.is_null() { 0 } else { git_stats_on_day(c.stats, day) }, top);
            cairo::cairo_rectangle(cr, left + col as f64 * cell, TOP_H + row as f64 * cell, cell - 2.0, cell - 2.0);
            cairo::cairo_fill(cr);
        }
    }
    for row in (0..7).step_by(2) {
        // Monday, Wednesday, Friday, Sunday
        let name = weekday_name(row, false);
        draw_text(cr, layout, name, 0.0, TOP_H + row as f64 * cell + (cell - 2.0) / 2.0 - 7.0, false);
        glib::g_free(name.cast());
    }
}

unsafe fn calendar_tip(c: &Chart, width: c_int, layout: *mut pango::PangoLayout, x: c_int, y: c_int) -> *mut c_char {
    let left = label_width(layout);
    let cell = calendar_cell(width as f64, left);
    if (x as f64) < left || (y as f64) < TOP_H {
        return null_mut();
    }
    let col = ((x as f64 - left) / cell) as c_int;
    let row = ((y as f64 - TOP_H) / cell) as c_int;
    if col >= WEEKS || row >= 7 {
        return null_mut();
    }
    let day = calendar_start(c) + col * 7 + row;
    if day > c.today {
        return null_mut();
    }
    let n = if c.stats.is_null() { 0 } else { git_stats_on_day(c.stats, day) };
    let date = day_text(day, c"%a %Y-%m-%d");
    // TRANSLATORS: tooltip of a day of the activity chart: commits, date
    let format = ntr("%u commit on %s", "%u commits on %s", n as u64);
    let tip = glib::g_strdup_printf(format.as_ptr(), n, date);
    glib::g_free(date.cast());
    tip
}

// --- Punch card

unsafe fn draw_punch(c: &Chart, cr: *mut cairo::cairo_t, width: c_int, layout: *mut pango::PangoLayout) {
    let left = label_width(layout);
    let col = max(4.0, (width as f64 - left) / 24.0);
    let mut top = 0;
    if !c.stats.is_null() {
        for w in 0..7 {
            for h in 0..24 {
                top = max(top, (*c.stats).punch[w][h]);
            }
        }
    }
    for h in (0..24).step_by(3) {
        let hour = glib::g_strdup_printf(c"%02d".as_ptr(), h as c_int);
        draw_text(cr, layout, hour, left + h as f64 * col + col / 2.0, 0.0, true);
        glib::g_free(hour.cast());
    }
    let radius_max = min(col, PUNCH_ROW) / 2.0 - 1.0;
    for w in 0..7usize {
        let name = weekday_name(w as c_int, false);
        draw_text(cr, layout, name, 0.0, TOP_H + w as f64 * PUNCH_ROW + PUNCH_ROW / 2.0 - 8.0, false);
        glib::g_free(name.cast());
        for h in 0..24usize {
            let n = if c.stats.is_null() { 0 } else { (*c.stats).punch[w][h] };
            let cx = left + h as f64 * col + col / 2.0;
            let cy = TOP_H + w as f64 * PUNCH_ROW + PUNCH_ROW / 2.0;
            if n == 0 || top == 0 {
                set_color(cr, PAL_BG_INPUT, 1.0);
                cairo::cairo_arc(cr, cx, cy, 1.5, 0.0, 2.0 * G_PI);
            } else {
                set_color(cr, PAL_ACCENT, 0.9);
                cairo::cairo_arc(cr, cx, cy, max(2.0, radius_max * (n as f64 / top as f64).sqrt()), 0.0, 2.0 * G_PI);
            }
            cairo::cairo_fill(cr);
        }
    }
}

unsafe fn punch_tip(c: &Chart, width: c_int, layout: *mut pango::PangoLayout, x: c_int, y: c_int) -> *mut c_char {
    let left = label_width(layout);
    let col = max(4.0, (width as f64 - left) / 24.0);
    if (x as f64) < left || (y as f64) < TOP_H || c.stats.is_null() {
        return null_mut();
    }
    let h = ((x as f64 - left) / col) as c_int;
    let w = ((y as f64 - TOP_H) / PUNCH_ROW) as c_int;
    if h >= 24 || w >= 7 {
        return null_mut();
    }
    let n = (*c.stats).punch[w as usize][h as usize];
    let name = weekday_name(w, true);
    // TRANSLATORS: tooltip of the punch card: commits, day of the week, hours
    let format = ntr("%u commit on %s, %02d:00–%02d:00", "%u commits on %s, %02d:00–%02d:00", n as u64);
    let tip = glib::g_strdup_printf(format.as_ptr(), n, name, h, h + 1);
    glib::g_free(name.cast());
    tip
}

// --- Commits per month (or year)

unsafe fn fill_bars(c: &mut Chart) {
    c.bars.clear();
    if c.stats.is_null() {
        return;
    }
    let s = &*c.stats;
    let months: &[c_uint] = array_items(s.months);
    if months.is_empty() {
        return;
    }
    let by_year = months.len() as c_uint > MONTHS_MAX;
    for (i, &n) in months.iter().enumerate() {
        let month = s.first_month + i as c_int;
        let year = month / 12;
        if by_year {
            if c.bars.is_empty() || i == 0 || month % 12 == 0 {
                c.bars.push(Bar { label: glib::g_strdup_printf(c"%d".as_ptr(), year), tip: null_mut(), count: 0 });
            }
            let last = c.bars.len() - 1;
            c.bars[last].count = c.bars[last].count.wrapping_add(n);
            continue;
        }
        let mut b = Bar { label: null_mut(), tip: null_mut(), count: n };
        if i == 0 || month % 12 == 0 {
            b.label = glib::g_strdup_printf(c"%d".as_ptr(), year);
        }
        let when = glib::g_strdup_printf(c"%d-%02d".as_ptr(), year, month % 12 + 1);
        // TRANSLATORS: tooltip of a bar of commits: commits, month ("2026-11") or year
        let format = ntr("%u commit in %s", "%u commits in %s", n as u64);
        b.tip = glib::g_strdup_printf(format.as_ptr(), n, when);
        glib::g_free(when.cast());
        c.bars.push(b);
    }
    if by_year {
        for b in c.bars.iter_mut() {
            let format = ntr("%u commit in %s", "%u commits in %s", b.count as u64);
            b.tip = glib::g_strdup_printf(format.as_ptr(), b.count, b.label);
        }
    }
}

unsafe fn draw_months(c: &Chart, cr: *mut cairo::cairo_t, width: c_int, layout: *mut pango::PangoLayout) {
    let n = c.bars.len() as c_uint;
    if n == 0 {
        return;
    }
    let mut top = 0;
    for b in &c.bars {
        top = max(top, b.count);
    }
    let slot = min(width as f64 / n as f64, MONTHS_MAX_SLOT); // a few months: narrow bars on the left
    let gap = if slot > 6.0 { 1.0 } else { 0.0 };
    let mut last_label = -1000.0;
    set_color(cr, PAL_BORDER, 1.0);
    cairo::cairo_rectangle(cr, 0.0, MONTHS_H, width as f64, 1.0);
    cairo::cairo_fill(cr);
    for (i, b) in c.bars.iter().enumerate() {
        let i = i as f64;
        let h = if b.count == 0 || top == 0 { 0.0 } else { max(1.0, (MONTHS_H - 4.0) * b.count as f64 / top as f64) };
        set_color(cr, PAL_ACCENT, 0.85);
        cairo::cairo_rectangle(cr, i * slot + gap, MONTHS_H - h, max(1.0, slot - 2.0 * gap), h);
        cairo::cairo_fill(cr);
        if !b.label.is_null() && i * slot - last_label >= text_width(layout, b.label) as f64 + 8.0 {
            draw_text(cr, layout, b.label, i * slot, MONTHS_H + 2.0, false);
            last_label = i * slot;
        }
    }
}

unsafe fn months_tip(c: &Chart, width: c_int, x: c_int, y: c_int) -> *mut c_char {
    if c.bars.is_empty() || y as f64 > MONTHS_H {
        return null_mut();
    }
    let f = x as f64 / min(width as f64 / c.bars.len() as f64, MONTHS_MAX_SLOT);
    // a whole slot or more left of the first bar: none (the C's (guint)
    // cast of a negative number wrapped there, past the last bar)
    let i = f as c_uint;
    if f <= -1.0 || i as usize >= c.bars.len() {
        return null_mut();
    }
    glib::g_strdup(c.bars[i as usize].tip)
}

// --- The drawing area

unsafe extern "C" fn on_draw(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, _height: c_int,
                             data: *mut c_void) {
    let c = &*(data as *const Chart);
    let layout = gtk::gtk_widget_create_pango_layout(c.area, null());
    match c.kind {
        GIT_CHART_CALENDAR => draw_calendar(c, cr, width, layout),
        GIT_CHART_PUNCH => draw_punch(c, cr, width, layout),
        GIT_CHART_MONTHS => draw_months(c, cr, width, layout),
        _ => {}
    }
    gobject::g_object_unref(layout.cast());
}

unsafe extern "C" fn on_query_tooltip(widget: *mut Widget, x: c_int, y: c_int, keyboard: Gboolean,
                                      tooltip: *mut gtk::GtkTooltip, data: *mut c_void) -> Gboolean {
    let c = &*(data as *const Chart);
    if keyboard != 0 {
        return 0;
    }
    let width = gtk::gtk_widget_get_width(widget);
    let layout = gtk::gtk_widget_create_pango_layout(widget, null());
    let tip = match c.kind {
        GIT_CHART_CALENDAR => calendar_tip(c, width, layout, x, y),
        GIT_CHART_PUNCH => punch_tip(c, width, layout, x, y),
        _ => months_tip(c, width, x, y),
    };
    gobject::g_object_unref(layout.cast());
    if tip.is_null() {
        return 0;
    }
    gtk::gtk_tooltip_set_text(tooltip, tip);
    glib::g_free(tip.cast());
    1
}

/// A chart of kind (GitChartKind)
#[no_mangle]
pub extern "C" fn git_stats_chart_new(kind: c_int) -> *mut Widget {
    // SAFETY: GTK calls on a new widget; the chart lives with it
    unsafe {
        let c = Box::into_raw(Box::new(Chart { kind, area: null_mut(), stats: null(), bars: Vec::new(),
                                               today: today_here() }));
        let area = gtk::gtk_drawing_area_new();
        (*c).area = area;
        gtk::gtk_widget_add_css_class(area, c"git-chart".as_ptr());
        gtk::gtk_widget_set_hexpand(area, 1);
        let height = match kind {
            GIT_CHART_CALENDAR => (TOP_H + 7.0 * CAL_MAX_CELL) as c_int,
            GIT_CHART_PUNCH => (TOP_H + 7.0 * PUNCH_ROW) as c_int,
            _ => (MONTHS_H + MONTHS_LABEL_H) as c_int,
        };
        gtk::gtk_drawing_area_set_content_height(area.cast(), height);
        gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_draw), c.cast(), None);
        gtk::gtk_widget_set_has_tooltip(area, 1);
        type TooltipHandler =
            unsafe extern "C" fn(*mut Widget, c_int, c_int, Gboolean, *mut gtk::GtkTooltip, *mut c_void) -> Gboolean;
        gobject::g_signal_connect_data(area.cast(), c"query-tooltip".as_ptr(),
                                       Some(std::mem::transmute::<TooltipHandler, unsafe extern "C" fn()>(
                                           on_query_tooltip)),
                                       c.cast(), None, 0);
        gobject::g_object_set_data_full(area.cast(), CHART_KEY.as_ptr(), c.cast(), Some(chart_free));
        area
    }
}

/// Draw stats (borrowed: it must live while the chart shows it; NULL: an
/// empty chart)
///
/// # Safety
/// `chart` is NULL or a widget, `stats` NULL or statistics that outlive
/// their showing.
#[no_mangle]
pub unsafe extern "C" fn git_stats_chart_set(chart: *mut Widget, stats: *const GitStats) {
    let c = if chart.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(chart.cast(), CHART_KEY.as_ptr()) as *mut Chart
    };
    if c.is_null() {
        return;
    }
    let c = &mut *c;
    c.stats = stats;
    c.today = today_here();
    if c.kind == GIT_CHART_MONTHS {
        fill_bars(c);
    }
    gtk::gtk_widget_queue_draw(c.area);
}
