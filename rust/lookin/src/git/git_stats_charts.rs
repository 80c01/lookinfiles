//! The charts of the Statistics view of the Git tab
//! (git/git_stats_charts.rs): GtkDrawingAreas in the palette colours, a
//! tooltip on each cell or bar:
//! - the activity of the last 53 weeks, a square per day (a column per week,
//!   Monday on top), darker with more commits;
//! - the punch card: a circle per day of the week and hour, larger with more
//!   commits (in each author's time zone);
//! - the commits per month (per year past six years) from the first commit.

#![forbid(unsafe_code)]

use crate::cmacros::{clamp, max, min};
use crate::gettext::ntr;
use crate::git::git_stats::{git_stats_day_of, git_stats_weekday, GitStats};
use crate::glib::{printf, Arg};
use crate::theme::palette::{palette_rgb, PAL_ACCENT, PAL_BG_INPUT, PAL_BORDER, PAL_FG_SUBTLE};
use gtk4::cairo;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::RefCell;

// GitChartKind
/// A chart of the Git statistics
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GitChart {
    #[default]
    Calendar,
    Punch,
    Months,
}

const WEEKS: i32 = 53;
/// row of the month / hour labels
const TOP_H: f64 = 18.0;
const CAL_MAX_CELL: f64 = 16.0;
const CAL_MIN_CELL: f64 = 6.0;
const PUNCH_ROW: f64 = 22.0;
/// height of the bars
const MONTHS_H: f64 = 110.0;
const MONTHS_LABEL_H: f64 = 18.0;
/// Past this many months, one bar per year
const MONTHS_MAX: u32 = 72;
/// Widest slot of a bar
const MONTHS_MAX_SLOT: f64 = 28.0;
const G_PI: f64 = std::f64::consts::PI;

struct Bar {
    /// under the bar, None: none
    label: Option<String>,
    tip: String,
    count: u32,
}

/// The state of a chart
#[derive(Default)]
struct Chart {
    kind: GitChart,
    /// a copy of the statistics shown (None: an empty chart)
    stats: Option<GitStats>,
    /// GitChart::Months
    bars: Vec<Bar>,
    /// day number of today, here
    today: i32,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GitStatsChart {
        pub(super) chart: RefCell<Chart>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GitStatsChart {
        const NAME: &'static str = "LookinGitStatsChart";
        type Type = super::GitStatsChart;
        type ParentType = gtk4::DrawingArea;
    }

    impl ObjectImpl for GitStatsChart {}
    impl WidgetImpl for GitStatsChart {}
    impl DrawingAreaImpl for GitStatsChart {}
}

glib::wrapper! {
    /// A chart of the Statistics view
    pub struct GitStatsChart(ObjectSubclass<imp::GitStatsChart>)
        @extends gtk4::DrawingArea, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

fn set_color(cr: &cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = palette_rgb(role as i32);
    cr.set_source_rgba(r, g, b, alpha);
}

fn text_width(layout: &pango::Layout, text: &str) -> i32 {
    layout.set_text(text);
    layout.pixel_size().0
}

/// text with its left edge at x (or centred on x), its top at y
fn draw_text(cr: &cairo::Context, layout: &pango::Layout, text: &str, x: f64, y: f64, centred: bool) {
    let w = text_width(layout, text);
    set_color(cr, PAL_FG_SUBTLE, 1.0);
    cr.move_to(if centred { x - w as f64 / 2.0 } else { x }, y);
    pangocairo::functions::show_layout(cr, layout);
}

/// The date of a day number, formatted (strftime format)
fn day_text(day: i32, format: &str) -> String {
    glib::DateTime::from_unix_utc(day as i64 * 86400)
        .ok()
        .and_then(|t| t.format(format).ok())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

/// Short name of day of the week w (0: Monday) in the current language
fn weekday_name(w: i32, full: bool) -> String {
    day_text(4 + w, if full { "%A" } else { "%a" }) // day 4, 1970-01-05, was a Monday
}

fn today_here() -> i32 {
    let Ok(now) = glib::DateTime::now_local() else { return 0 };
    let offset = now.utc_offset().as_minutes() as i32;
    git_stats_day_of(now.to_unix(), offset)
}

// --- Activity of the last weeks

/// Width of the weekday labels on the left
fn label_width(layout: &pango::Layout) -> f64 {
    let mut widest = 0;
    for w in 0..7 {
        widest = max(widest, text_width(layout, &weekday_name(w, false)));
    }
    widest as f64 + 8.0
}

fn calendar_cell(width: f64, left: f64) -> f64 {
    clamp(((width - left) / WEEKS as f64).floor(), CAL_MIN_CELL, CAL_MAX_CELL)
}

impl Chart {
    /// The day number of the first square (the Monday 52 weeks before this week's)
    fn calendar_start(&self) -> i32 {
        self.today - git_stats_weekday(self.today) - (WEEKS - 1) * 7
    }

    fn on_day(&self, day: i32) -> u32 {
        self.stats.as_ref().map_or(0, |s| s.on_day(day))
    }

    fn max_day(&self) -> u32 {
        let mut top = 0;
        for d in self.calendar_start()..=self.today {
            top = max(top, self.on_day(d));
        }
        top
    }
}

/// Darker with more commits: four steps of the accent over the empty colour
fn day_color(cr: &cairo::Context, n: u32, top: u32) {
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

/// atoi() of a day of the month
fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let end = s.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().unwrap_or(0)
}

impl Chart {
    fn draw_calendar(&self, cr: &cairo::Context, width: i32, layout: &pango::Layout) {
        let left = label_width(layout);
        let cell = calendar_cell(width as f64, left);
        let start = self.calendar_start();
        let top = self.max_day();
        let mut last_label = -10;
        for col in 0..WEEKS {
            let first = start + col * 7;
            if atoi(&day_text(first, "%d")) <= 7 && col - last_label >= 3 {
                // a month starts in this week
                draw_text(cr, layout, &day_text(first, "%b"), left + col as f64 * cell, 0.0, false);
                last_label = col;
            }
            for row in 0..7 {
                let day = first + row;
                if day > self.today {
                    break;
                }
                day_color(cr, self.on_day(day), top);
                cr.rectangle(left + col as f64 * cell, TOP_H + row as f64 * cell, cell - 2.0, cell - 2.0);
                let _ = cr.fill();
            }
        }
        for row in (0..7).step_by(2) {
            // Monday, Wednesday, Friday, Sunday
            draw_text(
                cr,
                layout,
                &weekday_name(row, false),
                0.0,
                TOP_H + row as f64 * cell + (cell - 2.0) / 2.0 - 7.0,
                false,
            );
        }
    }

    fn calendar_tip(&self, width: i32, layout: &pango::Layout, x: i32, y: i32) -> Option<String> {
        let left = label_width(layout);
        let cell = calendar_cell(width as f64, left);
        if (x as f64) < left || (y as f64) < TOP_H {
            return None;
        }
        let col = ((x as f64 - left) / cell) as i32;
        let row = ((y as f64 - TOP_H) / cell) as i32;
        if col >= WEEKS || row >= 7 {
            return None;
        }
        let day = self.calendar_start() + col * 7 + row;
        if day > self.today {
            return None;
        }
        let n = self.on_day(day);
        let date = day_text(day, "%a %Y-%m-%d");
        // TRANSLATORS: tooltip of a day of the activity chart: commits, date
        let format = ntr("%u commit on %s", "%u commits on %s", n as u64);
        Some(text(printf(&format, &[Arg::U(n), Arg::S(date.as_bytes())])))
    }
}

// --- Punch card

impl Chart {
    fn draw_punch(&self, cr: &cairo::Context, width: i32, layout: &pango::Layout) {
        let left = label_width(layout);
        let col = max(4.0, (width as f64 - left) / 24.0);
        let mut top = 0;
        if let Some(s) = &self.stats {
            for w in 0..7 {
                for h in 0..24 {
                    top = max(top, s.punch[w][h]);
                }
            }
        }
        for h in (0..24).step_by(3) {
            draw_text(cr, layout, &format!("{h:02}"), left + h as f64 * col + col / 2.0, 0.0, true);
        }
        let radius_max = min(col, PUNCH_ROW) / 2.0 - 1.0;
        for w in 0..7usize {
            draw_text(
                cr,
                layout,
                &weekday_name(w as i32, false),
                0.0,
                TOP_H + w as f64 * PUNCH_ROW + PUNCH_ROW / 2.0 - 8.0,
                false,
            );
            for h in 0..24usize {
                let n = self.stats.as_ref().map_or(0, |s| s.punch[w][h]);
                let cx = left + h as f64 * col + col / 2.0;
                let cy = TOP_H + w as f64 * PUNCH_ROW + PUNCH_ROW / 2.0;
                if n == 0 || top == 0 {
                    set_color(cr, PAL_BG_INPUT, 1.0);
                    cr.arc(cx, cy, 1.5, 0.0, 2.0 * G_PI);
                } else {
                    set_color(cr, PAL_ACCENT, 0.9);
                    cr.arc(cx, cy, max(2.0, radius_max * (n as f64 / top as f64).sqrt()), 0.0, 2.0 * G_PI);
                }
                let _ = cr.fill();
            }
        }
    }

    fn punch_tip(&self, width: i32, layout: &pango::Layout, x: i32, y: i32) -> Option<String> {
        let left = label_width(layout);
        let col = max(4.0, (width as f64 - left) / 24.0);
        let s = self.stats.as_ref()?;
        if (x as f64) < left || (y as f64) < TOP_H {
            return None;
        }
        let h = ((x as f64 - left) / col) as i32;
        let w = ((y as f64 - TOP_H) / PUNCH_ROW) as i32;
        if h >= 24 || w >= 7 {
            return None;
        }
        let n = s.punch[w as usize][h as usize];
        let name = weekday_name(w, true);
        // TRANSLATORS: tooltip of the punch card: commits, day of the week, hours
        let format = ntr("%u commit on %s, %02d:00–%02d:00", "%u commits on %s, %02d:00–%02d:00", n as u64);
        Some(text(printf(&format, &[Arg::U(n), Arg::S(name.as_bytes()), Arg::D(h), Arg::D(h + 1)])))
    }
}

// --- Commits per month (or year)

fn months_tip_text(n: u32, when: &str) -> String {
    // TRANSLATORS: tooltip of a bar of commits: commits, month ("2026-11") or year
    let format = ntr("%u commit in %s", "%u commits in %s", n as u64);
    text(printf(&format, &[Arg::U(n), Arg::S(when.as_bytes())]))
}

impl Chart {
    fn fill_bars(&mut self) {
        self.bars.clear();
        let Some(s) = &self.stats else { return };
        let months: &[u32] = &s.months;
        if months.is_empty() {
            return;
        }
        let by_year = months.len() as u32 > MONTHS_MAX;
        let mut bars = Vec::new();
        for (i, &n) in months.iter().enumerate() {
            let month = s.first_month + i as i32;
            let year = month / 12;
            if by_year {
                if bars.is_empty() || i == 0 || month % 12 == 0 {
                    bars.push(Bar { label: Some(year.to_string()), tip: String::new(), count: 0 });
                }
                let last = bars.len() - 1;
                bars[last].count = bars[last].count.wrapping_add(n);
                continue;
            }
            let label = (i == 0 || month % 12 == 0).then(|| year.to_string());
            let when = format!("{}-{:02}", year, month % 12 + 1);
            bars.push(Bar { label, tip: months_tip_text(n, &when), count: n });
        }
        if by_year {
            for b in bars.iter_mut() {
                b.tip = months_tip_text(b.count, b.label.as_deref().unwrap_or_default());
            }
        }
        self.bars = bars;
    }

    fn draw_months(&self, cr: &cairo::Context, width: i32, layout: &pango::Layout) {
        let n = self.bars.len() as u32;
        if n == 0 {
            return;
        }
        let mut top = 0;
        for b in &self.bars {
            top = max(top, b.count);
        }
        let slot = min(width as f64 / n as f64, MONTHS_MAX_SLOT); // a few months: narrow bars on the left
        let gap = if slot > 6.0 { 1.0 } else { 0.0 };
        let mut last_label = -1000.0;
        set_color(cr, PAL_BORDER, 1.0);
        cr.rectangle(0.0, MONTHS_H, width as f64, 1.0);
        let _ = cr.fill();
        for (i, b) in self.bars.iter().enumerate() {
            let i = i as f64;
            let h =
                if b.count == 0 || top == 0 { 0.0 } else { max(1.0, (MONTHS_H - 4.0) * b.count as f64 / top as f64) };
            set_color(cr, PAL_ACCENT, 0.85);
            cr.rectangle(i * slot + gap, MONTHS_H - h, max(1.0, slot - 2.0 * gap), h);
            let _ = cr.fill();
            if let Some(label) = &b.label {
                if i * slot - last_label >= text_width(layout, label) as f64 + 8.0 {
                    draw_text(cr, layout, label, i * slot, MONTHS_H + 2.0, false);
                    last_label = i * slot;
                }
            }
        }
    }

    fn months_tip(&self, width: i32, x: i32, y: i32) -> Option<String> {
        if self.bars.is_empty() || y as f64 > MONTHS_H {
            return None;
        }
        let f = x as f64 / min(width as f64 / self.bars.len() as f64, MONTHS_MAX_SLOT);
        // a whole slot or more left of the first bar: none
        let i = f as u32;
        if f <= -1.0 || i as usize >= self.bars.len() {
            return None;
        }
        Some(self.bars[i as usize].tip.clone())
    }
}

// --- The drawing area

impl GitStatsChart {
    fn on_draw(&self, cr: &cairo::Context, width: i32) {
        let layout = self.create_pango_layout(None);
        let c = self.imp().chart.borrow();
        match c.kind {
            GitChart::Calendar => c.draw_calendar(cr, width, &layout),
            GitChart::Punch => c.draw_punch(cr, width, &layout),
            GitChart::Months => c.draw_months(cr, width, &layout),
        }
    }

    fn on_query_tooltip(&self, x: i32, y: i32, keyboard: bool, tooltip: &gtk4::Tooltip) -> bool {
        if keyboard {
            return false;
        }
        let width = self.width();
        let layout = self.create_pango_layout(None);
        let tip = {
            let c = self.imp().chart.borrow();
            match c.kind {
                GitChart::Calendar => c.calendar_tip(width, &layout, x, y),
                GitChart::Punch => c.punch_tip(width, &layout, x, y),
                _ => c.months_tip(width, x, y),
            }
        };
        match tip {
            Some(tip) => {
                tooltip.set_text(Some(&tip));
                true
            }
            None => false,
        }
    }
}

/// A chart of kind (GitChartKind)
pub fn git_stats_chart_new(kind: GitChart) -> GitStatsChart {
    let chart: GitStatsChart = glib::Object::new();
    chart.imp().chart.replace(Chart { kind, today: today_here(), ..Chart::default() });
    chart.add_css_class("git-chart");
    chart.set_hexpand(true);
    let height = match kind {
        GitChart::Calendar => (TOP_H + 7.0 * CAL_MAX_CELL) as i32,
        GitChart::Punch => (TOP_H + 7.0 * PUNCH_ROW) as i32,
        _ => (MONTHS_H + MONTHS_LABEL_H) as i32,
    };
    chart.set_content_height(height);
    chart.set_draw_func(|area, cr, width, _height| {
        if let Some(chart) = area.downcast_ref::<GitStatsChart>() {
            chart.on_draw(cr, width);
        }
    });
    chart.set_has_tooltip(true);
    chart.connect_query_tooltip(|w, x, y, keyboard, tooltip| {
        w.downcast_ref::<GitStatsChart>().is_some_and(|c| c.on_query_tooltip(x, y, keyboard, tooltip))
    });
    chart
}

/// Draw stats (copied; None: an empty chart) in chart, a widget (nothing
/// done when it is not a chart)
pub fn git_stats_chart_set(chart: &gtk4::Widget, stats: Option<&GitStats>) {
    let Some(chart) = chart.downcast_ref::<GitStatsChart>() else { return };
    {
        let mut c = chart.imp().chart.borrow_mut();
        c.stats = stats.cloned();
        c.today = today_here();
        if c.kind == GitChart::Months {
            c.fill_bars();
        }
    }
    chart.queue_draw();
}
