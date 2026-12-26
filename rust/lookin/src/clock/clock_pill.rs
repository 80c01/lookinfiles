//! The clock and the three timers of the top bar (clock/clock_pill.rs).
//!
//! The clock shows the time (24-hour or 12-hour, with or without the
//! seconds; the date in its tooltip), or, when the time is hidden, an icon
//! while no timer shows and nothing while one does. Each timer counts down
//! (countdown.rs): its last minute in reverse colours, its last ten seconds
//! blinking (steady when GTK animations are off); when it expires it
//! restarts, stays at 0:00 (Stop) or counts on below 0 (Count On). A click
//! opens a popover with a page per timer; a right click pauses / resumes.
//! LOOKIN_CLOCK_FROZEN shows a fixed time and stopped timers (UI
//! screenshots). With [Clock] timers=false no timer shows and a click on
//! the clock opens nothing.

#![forbid(unsafe_code)]

use crate::core::countdown::TimerExpiry;
use crate::core::countdown::{self, Countdown, SECOND};
use crate::core::settings_store::Settings;
use crate::gettext::tr;
use crate::glib::{printf, Arg};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::icon_image;
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const CLOCK_KEY: &str = "lookin-clock-pill";
const MINUTE: i64 = 60 * SECOND;
const TIMER_COUNT: usize = 3;
const DEFAULT_MINUTES: i32 = 5; // duration offered by a timer never started

/// The countdown of a timer and what it shows
struct TimerState {
    countdown: Countdown,
    enabled: bool,       // shown and counting
    minutes: i32,        // last duration started (or offered)
    until: i32,          // counts down to this time of day (minutes after midnight), else -1
    expiry: TimerExpiry, // expiry action, kept across starts
    tooltip_minute: i64,
}

/// The widgets of a timer's page in the open popover
#[derive(Clone)]
struct TimerPage {
    status: gtk::Label,
    spin: gtk::SpinButton,
    until_entry: gtk::Entry,
    pause: gtk::Button,
    reset: gtk::Button,
    off: gtk::Button,
}

struct Timer {
    number: u32, // 1, 2, 3
    button: gtk::Button,
    label: gtk::Label,
    st: RefCell<TimerState>,
    page: RefCell<Option<TimerPage>>, // of the open popover
}

struct PillState {
    shown: bool,
    twelve_hour: bool,
    seconds: bool,
    timers_on: bool, // [Clock] timers: off, no timer and no popover
    clock_text: Option<String>,
}

struct ClockPill {
    clock: gtk::Button, // opens the popover too, when no timer shows
    clock_label: gtk::Label,
    clock_icon: gtk::Widget, // instead of the time when it is hidden
    frozen: bool,            // LOOKIN_CLOCK_FROZEN: nothing moves
    st: RefCell<PillState>,
    timers: [Timer; TIMER_COUNT],
    popover: RefCell<Option<gtk::Popover>>, // open
    source: RefCell<Option<glib::SourceId>>,
}

impl Drop for ClockPill {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
    }
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".clock-pill label { font-feature-settings: \"tnum\"; }button.status-pill.clock-clock { padding: 2px 4px; }label.clock-time { color: @fg_muted; font-size: @size_bar; }button.status-pill.clock-timer-paused > label { color: @fg_faint; }button.status-pill.clock-timer-inverse,button.status-pill.clock-timer-inverse:hover { background-color: @fg_bright; }button.status-pill.clock-timer-inverse > label,button.status-pill.clock-timer-inverse:hover > label { color: @bg_bar; }.clock-popover label.clock-status { font-feature-settings: \"tnum\"; }");
}

fn animations_on(widget: &impl IsA<gtk::Widget>) -> bool {
    widget.settings().is_gtk_enable_animations()
}

fn set_class(widget: &impl IsA<gtk::Widget>, name: &str, on: bool) {
    if on {
        widget.add_css_class(name);
    } else {
        widget.remove_css_class(name);
    }
}

fn now_us() -> i64 {
    glib::real_time()
}

/// The text of a GLib date format of dt, stripped (%p is empty in some
/// languages)
fn format_date(dt: &glib::DateTime, format: &str) -> String {
    dt.format(format).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn cstr_text(s: &str) -> String {
    s.to_string()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

impl ClockPill {
    fn update_clock(&self, now: i64) {
        let dt = if self.frozen {
            glib::DateTime::from_local(2026, 1, 1, 12, 0, 0.0)
        } else {
            glib::DateTime::from_unix_local(now.div_euclid(SECOND))
        };
        let Ok(dt) = dt else { return };
        let (twelve_hour, seconds, timers_on) = {
            let st = self.st.borrow();
            (st.twelve_hour, st.seconds, st.timers_on)
        };
        let format = match (twelve_hour, seconds) {
            (true, true) => "%-I:%M:%S %p",
            (true, false) => "%-I:%M %p",
            (false, true) => "%H:%M:%S",
            (false, false) => "%H:%M",
        };
        let time = format_date(&dt, format);
        if self.st.borrow().clock_text.as_deref() == Some(time.as_str()) {
            return;
        }
        self.clock_label.set_text(&time);
        self.st.borrow_mut().clock_text = Some(time);
        let date = format_date(&dt, &cstr_text(&tr("%A, %B %-d, %Y")));
        let tip = if timers_on { format!("{date}\n{}", cstr_text(&tr("Click: Timers"))) } else { date };
        self.clock.set_tooltip_text(Some(&tip));
    }
}

fn set_button_label(button: &gtk::Button, label: &str) {
    if button.label().as_deref() != Some(label) {
        button.set_label(label);
    }
}

impl ClockPill {
    /// hour:minute as the clock shows it (24-hour or 12-hour)
    fn time_of_day(&self, minutes: i32) -> String {
        let Ok(dt) = glib::DateTime::from_local(2026, 1, 1, minutes / 60, minutes % 60, 0.0) else {
            return String::new();
        };
        let format = if self.st.borrow().twelve_hour { "%-I:%M %p" } else { "%H:%M" };
        format_date(&dt, format)
    }

    /// The page of t in the open popover
    fn update_page(&self, t: &Timer, st: &TimerState, time: &str, expired: bool, overtime: bool) {
        let Some(page) = t.page.borrow().clone() else { return };
        let s = time.as_bytes();
        let status = if !st.enabled {
            cstr_text(&tr("Off"))
        } else if expired {
            text(printf(&tr("%s — expired"), &[Arg::S(s)]))
        } else if st.countdown.paused {
            text(printf(&tr("%s — paused"), &[Arg::S(s)]))
        } else if overtime {
            text(printf(&tr("%s — overtime"), &[Arg::S(s)]))
        } else if st.until >= 0 {
            let target = self.time_of_day(st.until);
            text(printf(&tr("%1$s — until %2$s"), &[Arg::S(s), Arg::S(target.as_bytes())]))
        } else {
            text(printf(&tr("%s — running"), &[Arg::S(s)]))
        };
        if page.status.text() != status {
            page.status.set_text(&status);
        }
        let paused = st.enabled && st.countdown.paused;
        set_button_label(&page.pause, &if paused { cstr_text(&tr("_Resume")) } else { cstr_text(&tr("_Pause")) });
        page.pause.set_sensitive(st.enabled && !expired && st.until < 0);
        page.reset.set_sensitive(st.enabled);
        page.off.set_sensitive(st.enabled);
    }
}

/// The text after a leading minus sign
fn without_minus(text: &str) -> &str {
    text.strip_prefix('-').unwrap_or(text)
}

impl ClockPill {
    fn update_tooltip(&self, t: &Timer, st: &mut TimerState, left: i64, time: &str, expired: bool, overtime: bool) {
        let paused = st.countdown.paused;
        // The tooltip changes once a minute (and on a click)
        let minutes = if left > 0 { (left + MINUTE - 1) / MINUTE } else { -(-left / MINUTE) };
        let minute = ((minutes * 2 + paused as i64) * 2 + overtime as i64) * 3 + st.expiry as i64;
        if minute == st.tooltip_minute {
            return;
        }
        st.tooltip_minute = minute;
        let c = &st.countdown;
        let total = countdown::format(c.duration, c.duration);
        let total = total.as_bytes();
        let target = (st.until >= 0).then(|| self.time_of_day(st.until));
        let n = Arg::U(t.number);
        let s = time.as_bytes();
        let over = without_minus(time).as_bytes();
        let state = if let Some(target) = &target {
            let target = target.as_bytes();
            if expired {
                text(printf(&tr("Timer %1$u expired at %2$s"), &[n, Arg::S(target)]))
            } else if overtime {
                text(printf(&tr("Timer %1$u: %2$s past %3$s"), &[n, Arg::S(over), Arg::S(target)]))
            } else {
                text(printf(&tr("Timer %1$u: %2$s left until %3$s"), &[n, Arg::S(s), Arg::S(target)]))
            }
        } else if expired {
            text(printf(&tr("Timer %1$u expired after %2$s"), &[n, Arg::S(total)]))
        } else if overtime {
            if paused {
                text(printf(&tr("Timer %1$u paused: %2$s over %3$s"), &[n, Arg::S(over), Arg::S(total)]))
            } else {
                text(printf(&tr("Timer %1$u: %2$s over %3$s"), &[n, Arg::S(over), Arg::S(total)]))
            }
        } else if paused {
            text(printf(&tr("Timer %1$u paused: %2$s left of %3$s"), &[n, Arg::S(s), Arg::S(total)]))
        } else {
            text(printf(&tr("Timer %1$u: %2$s left of %3$s"), &[n, Arg::S(s), Arg::S(total)]))
        };
        let cycle = if st.expiry == TimerExpiry::Stop {
            cstr_text(&tr("Stops at 0:00 when it expires"))
        } else if st.expiry == TimerExpiry::CountOn {
            cstr_text(&tr("Counts on below 0:00 when it expires"))
        } else if target.is_some() {
            cstr_text(&tr("Restarts for the same time tomorrow when it expires"))
        } else {
            text(printf(&tr("Cycle %u (restarts when it expires)"), &[Arg::U(c.cycle)]))
        };
        let click = if target.is_some() {
            cstr_text(&tr("Click: Timers, Start, Reset"))
        } else {
            cstr_text(&tr("Click: Timers, Start, Pause, Reset — Right-Click: Pause / Resume"))
        };
        t.button.set_tooltip_text(Some(&format!("{state}\n{cycle}\n{click}")));
    }

    fn update_timer(&self, t: &Timer, now: i64, blink: bool) {
        let mut st = t.st.borrow_mut();
        if !st.enabled {
            self.update_page(t, &st, "", false, false);
            return;
        }
        let mut left = st.countdown.left(now);
        if st.until >= 0 && st.countdown.cycle > 1 {
            self.arm_until(t, &mut st, now); // restarted: the same time the next day
            left = st.countdown.left(now);
        }
        let overtime = st.countdown.overtime(now);
        let expired = left <= 0 && !overtime;
        let time = countdown::format(left, st.countdown.duration);
        t.label.set_text(&time);
        let paused = st.countdown.paused;
        set_class(&t.button, "clock-timer-inverse", expired || (!paused && countdown::inverted(left, blink)));
        set_class(&t.button, "clock-timer-paused", paused && !expired && !self.frozen);
        self.update_tooltip(t, &mut st, left, &time, expired, overtime);
        self.update_page(t, &st, &time, expired, overtime);
    }

    /// The time, or the icon while no timer shows (and timers are on), or
    /// nothing
    fn update_visibility(&self) {
        let timer_shown = self.timers.iter().any(|t| t.st.borrow().enabled);
        let (shown, timers_on) = {
            let st = self.st.borrow();
            (st.shown, st.timers_on)
        };
        self.clock_label.set_visible(shown);
        self.clock_icon.set_visible(!shown);
        self.clock.set_visible(shown || (timers_on && !timer_shown));
    }

    /// One wake-up at the next change: the second of a running timer (half
    /// second while it blinks), else the clock's second or minute
    fn schedule(self: &Rc<Self>) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
        if self.frozen {
            return;
        }
        let now = now_us();
        let unit = {
            let st = self.st.borrow();
            if st.shown && st.seconds {
                SECOND
            } else {
                MINUTE
            }
        };
        let mut delay = unit - now % unit;
        let blink = animations_on(&self.clock);
        for t in &self.timers {
            let mut st = t.st.borrow_mut();
            if !st.enabled || st.countdown.paused {
                continue;
            }
            let left = st.countdown.left(now);
            if left > 0 || st.countdown.expiry == TimerExpiry::CountOn {
                delay = delay.min(countdown::next_change(left, blink));
            }
        }
        let weak = Rc::downgrade(self);
        let source =
            glib::timeout_add_local_once(std::time::Duration::from_millis((delay / 1000) as u64 + 1), move || {
                if let Some(p) = weak.upgrade() {
                    // Done: its id goes
                    drop(p.source.take());
                    p.refresh();
                }
            });
        self.source.replace(Some(source));
    }

    fn refresh(self: &Rc<Self>) {
        let now = now_us();
        let blink = animations_on(&self.clock);
        self.update_clock(now);
        self.update_visibility();
        for t in &self.timers {
            self.update_timer(t, now, blink);
        }
        self.schedule();
    }

    fn toggle_pause(self: &Rc<Self>, i: usize) {
        {
            let mut st = self.timers[i].st.borrow_mut();
            let now = now_us();
            if !st.enabled || st.until >= 0 || st.countdown.expired(now) {
                return;
            }
            if st.countdown.paused {
                st.countdown.resume(now);
            } else {
                st.countdown.pause(now);
            }
        }
        self.refresh();
    }
}

impl Timer {
    /// Room for the full duration (and the minus sign of overtime): the bar
    /// does not move
    fn set_label_width(&self, st: &TimerState) {
        let full = countdown::format(st.countdown.duration, st.countdown.duration);
        self.label.set_width_chars(full.len() as i32 + (st.expiry == TimerExpiry::CountOn) as i32);
    }
}

impl ClockPill {
    /// A new cycle of minutes, starting now (0: the timer is hidden, its
    /// duration kept for the popover)
    fn start_countdown(&self, t: &Timer, st: &mut TimerState, duration: i64, now: i64) {
        st.countdown.start(duration, now);
        let expiry = st.expiry;
        st.countdown.set_expiry(expiry, now);
        if self.frozen {
            st.countdown.pause(now);
        }
        t.set_label_width(st);
        set_class(&t.button, "clock-timer-inverse", false);
        st.tooltip_minute = -1;
    }

    fn start_minutes(self: &Rc<Self>, i: usize, minutes: i32) {
        let t = &self.timers[i];
        {
            let mut st = t.st.borrow_mut();
            st.enabled = minutes > 0;
            st.until = -1;
            t.button.set_visible(st.enabled);
            if minutes > 0 {
                st.minutes = minutes;
            }
            let duration = st.minutes as i64 * MINUTE;
            self.start_countdown(t, &mut st, duration, now_us());
        }
        self.refresh();
    }

    /// A new cycle up to the next t.until
    fn arm_until(&self, t: &Timer, st: &mut TimerState, now: i64) {
        let deadline = countdown::until(&glib::TimeZone::local(), st.until / 60, st.until % 60, now);
        self.start_countdown(t, st, deadline - now, now);
    }

    /// Counts down to hour:minute, today or tomorrow
    fn start_until(self: &Rc<Self>, i: usize, hour: i32, minute: i32) {
        let t = &self.timers[i];
        {
            let mut st = t.st.borrow_mut();
            st.enabled = true;
            st.until = hour * 60 + minute;
            t.button.set_visible(true);
            self.arm_until(t, &mut st, now_us());
        }
        self.refresh();
    }

    fn set_expiry(self: &Rc<Self>, i: usize, expiry: TimerExpiry) {
        let t = &self.timers[i];
        {
            let mut st = t.st.borrow_mut();
            if st.expiry == expiry {
                return;
            }
            st.expiry = expiry;
            st.countdown.set_expiry(expiry, now_us());
            t.set_label_width(&st);
            st.tooltip_minute = -1;
        }
        self.refresh();
    }
}

// ---- The popover of a click on a timer or the clock ----

const PRESETS: [i32; 4] = [5, 15, 25, 60];

fn popdown(widget: &impl IsA<gtk::Widget>) {
    if let Some(popover) = widget.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
        popover.popdown();
    }
}

impl ClockPill {
    /// The page widgets of timer i (of the open popover)
    fn page_of(&self, i: usize) -> Option<TimerPage> {
        self.timers[i].page.borrow().clone()
    }

    fn start_spin(self: &Rc<Self>, i: usize) {
        let Some(page) = self.page_of(i) else { return };
        page.spin.update();
        self.start_minutes(i, page.spin.value_as_int());
        popdown(&page.spin);
    }

    fn start_entry(self: &Rc<Self>, i: usize) {
        let Some(page) = self.page_of(i) else { return };
        let entry = page.until_entry;
        let Some((hour, minute)) = countdown::parse_time(entry.text().as_bytes()) else {
            entry.add_css_class("error");
            entry.grab_focus();
            return;
        };
        self.start_until(i, hour, minute);
        popdown(&entry);
    }

    fn on_reset(self: &Rc<Self>, i: usize) {
        let (until, minutes) = {
            let st = self.timers[i].st.borrow();
            (st.until, st.minutes)
        };
        if until >= 0 {
            self.start_until(i, until / 60, until % 60);
        } else {
            self.start_minutes(i, minutes);
        }
    }

    fn on_popover_closed(&self, popover: &gtk::Popover) {
        let current = self.popover.borrow().as_ref() == Some(popover);
        if current {
            self.popover.replace(None);
            for t in &self.timers {
                t.page.replace(None);
            }
        }
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    }
}

/// A button of the popover running f on timer i, then closing the popover
fn clock_popover_button(label: &str, p: &Weak<ClockPill>, i: usize, f: fn(&Rc<ClockPill>, usize)) -> gtk::Button {
    let button = gtk::Button::with_mnemonic(label);
    let p = p.clone();
    button.connect_clicked(move |button| {
        if let Some(p) = p.upgrade() {
            f(&p, i);
            popdown(button);
        }
    });
    button
}

impl ClockPill {
    /// A toggle of the expiry action (in the group of first, unless None)
    fn expiry_choice(
        self: &Rc<Self>,
        i: usize,
        bx: &gtk::Box,
        first: Option<&gtk::ToggleButton>,
        label: &str,
        tooltip: &str,
        expiry: TimerExpiry,
    ) -> gtk::ToggleButton {
        let choice = gtk::ToggleButton::with_label(label);
        choice.set_tooltip_text(Some(tooltip));
        if let Some(first) = first {
            choice.set_group(Some(first));
        }
        choice.set_active(self.timers[i].st.borrow().expiry == expiry);
        let weak = Rc::downgrade(self);
        choice.connect_toggled(move |choice| {
            if !choice.is_active() {
                return;
            }
            if let Some(p) = weak.upgrade() {
                p.set_expiry(i, expiry);
            }
        });
        bx.append(&choice);
        choice
    }
}

fn expanding_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_hexpand(true);
    label.set_xalign(0.0);
    label
}

impl ClockPill {
    /// The page of a timer: its state, durations, expiry action and actions
    fn timer_page(self: &Rc<Self>, i: usize) -> gtk::Box {
        let weak = Rc::downgrade(self);
        let (minutes, until) = {
            let st = self.timers[i].st.borrow();
            (st.minutes, st.until)
        };
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 8);

        let status = gtk::Label::new(None);
        status.add_css_class("clock-status");
        status.set_xalign(0.0);
        bx.append(&status);

        let presets = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        presets.set_homogeneous(true);
        for minutes in PRESETS {
            let preset = gtk::Button::with_label(&text(printf(&tr("%d min"), &[Arg::D(minutes)])));
            preset.set_tooltip_text(Some(&cstr_text(&tr("Start the timer with this duration"))));
            let weak = weak.clone();
            preset.connect_clicked(move |button| {
                if let Some(p) = weak.upgrade() {
                    p.start_minutes(i, minutes);
                }
                popdown(button);
            });
            presets.append(&preset);
        }
        bx.append(&presets);

        let custom = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let spin = gtk::SpinButton::with_range(1.0, 1440.0, 1.0);
        spin.set_value(minutes as f64);
        spin.set_tooltip_text(Some(&cstr_text(&tr("Duration in minutes (Enter starts the timer)"))));
        let w = weak.clone();
        // ("activate" of GtkSpinButton: no binding before GTK 4.14)
        spin.connect_local("activate", false, move |_| {
            if let Some(p) = w.upgrade() {
                p.start_spin(i);
            }
            None
        });
        custom.append(&spin);
        custom.append(&expanding_label(&cstr_text(&tr("minutes"))));
        let start = gtk::Button::with_mnemonic(&cstr_text(&tr("_Start")));
        let w = weak.clone();
        start.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.start_spin(i);
            }
        });
        custom.append(&start);
        bx.append(&custom);

        let until_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let until_entry = gtk::Entry::new();
        until_entry.set_width_chars(8);
        // TRANSLATORS: example of a time of day in the entry of the timers menu
        until_entry.set_placeholder_text(Some(&cstr_text(&tr("14:30"))));
        if until >= 0 {
            // parsed in any language
            until_entry.set_text(&format!("{:02}:{:02}", until / 60, until % 60));
        }
        until_entry
            .set_tooltip_text(Some(&cstr_text(&tr("A time of day: 14:30, 14h30, 2:30 pm (Enter starts the timer)"))));
        let w = weak.clone();
        until_entry.connect_activate(move |_| {
            if let Some(p) = w.upgrade() {
                p.start_entry(i);
            }
        });
        until_entry.connect_changed(|entry| entry.remove_css_class("error"));
        let until_button = gtk::Button::with_mnemonic(&cstr_text(&tr("_Until")));
        until_button.set_tooltip_text(Some(&cstr_text(&tr("Count down to this time, today or tomorrow"))));
        let w = weak.clone();
        until_button.connect_clicked(move |_| {
            if let Some(p) = w.upgrade() {
                p.start_entry(i);
            }
        });
        until_box.append(&until_entry);
        until_box.append(&expanding_label(&cstr_text(&tr("time of day"))));
        until_box.append(&until_button);
        bx.append(&until_box);

        let expiry = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        choices.add_css_class("linked");
        let first = self.expiry_choice(
            i,
            &choices,
            None,
            &cstr_text(&tr("Restart")),
            &cstr_text(&tr("Start again at once with the same duration (or for the same time tomorrow)")),
            TimerExpiry::Restart,
        );
        self.expiry_choice(
            i,
            &choices,
            Some(&first),
            &cstr_text(&tr("Stop")),
            &cstr_text(&tr("Stay at 0:00 in reverse colours until Reset or Start")),
            TimerExpiry::Stop,
        );
        self.expiry_choice(
            i,
            &choices,
            Some(&first),
            &cstr_text(&tr("Count On")),
            &cstr_text(&tr("Count on below 0:00 (-0:01, -0:02…) in reverse colours until Reset or Start")),
            TimerExpiry::CountOn,
        );
        expiry.append(&expanding_label(&cstr_text(&tr("When it expires"))));
        expiry.append(&choices);
        bx.append(&expiry);

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        actions.set_homogeneous(true);
        let pause = clock_popover_button(&cstr_text(&tr("_Pause")), &weak, i, ClockPill::toggle_pause);
        pause.set_tooltip_text(Some(&cstr_text(&tr("Right-click on the timer does the same (not for a time of day)"))));
        let reset = clock_popover_button(&cstr_text(&tr("_Reset")), &weak, i, ClockPill::on_reset);
        reset.set_tooltip_text(Some(&cstr_text(&tr("Start the current duration again from the beginning"))));
        let off = clock_popover_button(&cstr_text(&tr("_Off")), &weak, i, |p, i| p.start_minutes(i, 0));
        off.set_tooltip_text(Some(&cstr_text(&tr("Hide this timer from the top bar"))));
        actions.append(&pause);
        actions.append(&reset);
        actions.append(&off);
        bx.append(&actions);

        self.timers[i].page.replace(Some(TimerPage { status, spin, until_entry, pause, reset, off }));
        bx
    }

    /// Opens under parent, on the page of timer shown
    fn open_popover(self: &Rc<Self>, parent: &gtk::Button, shown: usize) {
        let popover = gtk::Popover::new();
        popover.set_parent(parent); // the pill styles only reach the button's own label
        popover.set_position(gtk::PositionType::Bottom);

        let bx = gtk::Box::new(gtk::Orientation::Vertical, 8);
        bx.add_css_class("clock-popover");
        bx.set_margin_top(8);
        bx.set_margin_bottom(8);
        bx.set_margin_start(8);
        bx.set_margin_end(8);

        let stack = gtk::Stack::new();
        for i in 0..TIMER_COUNT {
            let title = text(printf(&tr("Timer %u"), &[Arg::U(i as u32 + 1)]));
            let page = self.timer_page(i);
            stack.add_titled(&page, Some(&format!("timer{}", i + 1)), &title);
        }
        let switcher = gtk::StackSwitcher::new();
        switcher.set_stack(Some(&stack));
        switcher.set_halign(gtk::Align::Center);
        bx.append(&switcher);
        bx.append(&stack);
        stack.set_visible_child_name(&format!("timer{}", self.timers[shown].number));

        popover.set_child(Some(&bx));
        self.popover.replace(Some(popover.clone()));
        let weak = Rc::downgrade(self);
        popover.connect_closed(move |popover| {
            if let Some(p) = weak.upgrade() {
                p.on_popover_closed(popover);
            }
        });
        self.refresh(); // fills the pages
        popover.popup();
        if let Some(page) = self.page_of(shown) {
            page.spin.grab_focus();
        }
    }
}

fn pill_get(pill: &gtk::Widget) -> Option<Rc<ClockPill>> {
    rust_data::<_, ClockPill>(pill, CLOCK_KEY)
}

/// Restart timer 1 of pill with minutes (0 hides it); nothing while the
/// timers are off or for another widget
pub fn clock_pill_set_timer(pill: &gtk::Widget, minutes: i32) {
    if let Some(p) = pill_get(pill) {
        let on = p.st.borrow().timers_on;
        if on {
            p.start_minutes(0, minutes);
        }
    }
}

impl ClockPill {
    /// Timers off: every timer stops and hides, the popover closes; on again:
    /// timer 1 starts with minutes
    fn set_timers_on(self: &Rc<Self>, on: bool, minutes: i32) {
        if self.st.borrow().timers_on == on {
            return;
        }
        self.st.borrow_mut().timers_on = on;
        if on {
            self.start_minutes(0, minutes);
            return;
        }
        let popover = self.popover.borrow().clone();
        if let Some(popover) = popover {
            popover.popdown();
        }
        for t in &self.timers {
            {
                let mut st = t.st.borrow_mut();
                st.enabled = false;
                st.until = -1;
            }
            t.button.set_visible(false);
        }
    }
}

/// The expiry action of timer 1, without restarting it
pub fn clock_pill_set_expiry(pill: &gtk::Widget, expiry: TimerExpiry) {
    if let Some(p) = pill_get(pill) {
        p.set_expiry(0, expiry);
    }
}

/// Show the time and the timers as the [Clock] values of settings say
/// (timers turned on again: timer 1 starts with timer-minutes)
pub fn clock_pill_set_display(pill: &gtk::Widget, s: &Settings) {
    let Some(p) = pill_get(pill) else { return };
    {
        let mut st = p.st.borrow_mut();
        st.shown = s.clock_shown;
        st.twelve_hour = s.clock_12h;
        st.seconds = s.clock_seconds;
    }
    p.set_timers_on(s.timers_shown, s.timer_minutes);
    p.st.borrow_mut().clock_text = None; // the label and its tooltip are rewritten
    for t in &p.timers {
        t.st.borrow_mut().tooltip_minute = -1; // times of day
    }
    p.refresh();
}

fn pill_button(child: &impl IsA<gtk::Widget>) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_child(Some(child));
    button.set_has_frame(false);
    button.set_focusable(false);
    button.add_css_class("status-pill");
    button
}

fn timer_new(number: u32) -> Timer {
    let label = gtk::Label::new(None);
    label.set_xalign(1.0);
    let button = pill_button(&label);
    button.add_css_class("clock-timer");
    button.set_visible(false);
    let mut countdown = Countdown::default();
    countdown.start(DEFAULT_MINUTES as i64 * MINUTE, now_us());
    Timer {
        number,
        button,
        label,
        page: RefCell::new(None),
        st: RefCell::new(TimerState {
            countdown,
            enabled: false,
            minutes: DEFAULT_MINUTES,
            until: -1,
            expiry: TimerExpiry::Restart,
            tooltip_minute: -1,
        }),
    }
}

/// The row of the clock and the timers, with the [Clock] values of settings
pub fn clock_pill_new(s: &Settings) -> gtk::Widget {
    ensure_css();
    let clock_label = gtk::Label::new(None);
    clock_label.add_css_class("clock-time");
    let clock_icon = icon_image("alarm");
    let clock_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    clock_box.append(&clock_icon);
    clock_box.append(&clock_label);
    let clock = pill_button(&clock_box);
    clock.add_css_class("clock-clock");
    clock.set_valign(gtk::Align::Center);

    let p = Rc::new(ClockPill {
        clock: clock.clone(),
        clock_label,
        clock_icon,
        frozen: std::env::var_os("LOOKIN_CLOCK_FROZEN").is_some(),
        st: RefCell::new(PillState {
            shown: s.clock_shown,
            twelve_hour: s.clock_12h,
            seconds: s.clock_seconds,
            timers_on: s.timers_shown,
            clock_text: None,
        }),
        timers: [timer_new(1), timer_new(2), timer_new(3)],
        popover: RefCell::new(None),
        source: RefCell::new(None),
    });
    p.timers[0].st.borrow_mut().expiry = s.timer_expiry;

    let weak = Rc::downgrade(&p);
    clock.connect_clicked(move |button| {
        let Some(p) = weak.upgrade() else { return };
        let on = p.st.borrow().timers_on;
        if on {
            p.open_popover(button, 0);
        }
    });

    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bx.add_css_class("clock-pill");
    bx.append(&clock);
    for (i, t) in p.timers.iter().enumerate() {
        let weak = Rc::downgrade(&p);
        t.button.connect_clicked(move |button| {
            if let Some(p) = weak.upgrade() {
                p.open_popover(button, i);
            }
        });
        let right = gtk::GestureClick::new();
        right.set_button(gtk::gdk::BUTTON_SECONDARY);
        let weak = Rc::downgrade(&p);
        right.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(p) = weak.upgrade() {
                p.toggle_pause(i);
            }
        });
        t.button.add_controller(right);
        bx.append(&t.button);
    }
    let bx: gtk::Widget = bx.upcast();
    set_rust_data(&bx, CLOCK_KEY, p);
    clock_pill_set_timer(&bx, s.timer_minutes);
    bx
}
