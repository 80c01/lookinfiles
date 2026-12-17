//! The clock and the three timers of the top bar (src/clock/clock_pill.h).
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
//!
//! Written on the C API of GTK, as the C was.

use crate::core::countdown::{countdown_expired, countdown_format, countdown_inverted, countdown_left,
                             countdown_next_change, countdown_overtime, countdown_parse_time, countdown_pause,
                             countdown_resume, countdown_set_expiry, countdown_start, countdown_until, Countdown,
                             OVERTIME, RESTART, SECOND, STOP};
use crate::core::settings_store::Settings;
use crate::gettext::tr_static;
use crate::theme::icons::icon_image_new;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

extern "C" {
    // GLib 2.80, past the glib-sys features enabled
    fn g_date_time_new_from_unix_local_usec(usecs: i64) -> *mut glib::GDateTime;
}

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const FALSE: Gboolean = 0;
const TRUE: Gboolean = 1;

const CLOCK_KEY: &CStr = c"lookin-clock-pill";
const MINUTE: i64 = 60 * SECOND;
const TIMER_COUNT: usize = 3;
const DEFAULT_MINUTES: c_int = 5; // duration offered by a timer never started

struct Timer {
    pill: *mut ClockPill,
    number: c_uint, // 1, 2, 3
    button: *mut Widget,
    label: *mut Widget,
    countdown: Countdown,
    enabled: bool, // shown and counting
    minutes: c_int, // last duration started (or offered)
    until: c_int,   // counts down to this time of day (minutes after midnight), else -1
    expiry: c_int,  // expiry action, kept across starts
    tooltip_minute: i64,
    // Widgets of the open popover, else NULL
    status: *mut Widget,
    spin: *mut Widget,
    until_entry: *mut Widget,
    pause: *mut Widget,
    reset: *mut Widget,
    off: *mut Widget,
    restart_choice: *mut Widget,
    stop_choice: *mut Widget,
    overtime_choice: *mut Widget,
}

impl Timer {
    fn new() -> Timer {
        Timer { pill: null_mut(), number: 0, button: null_mut(), label: null_mut(), countdown: Countdown::default(),
                enabled: false, minutes: 0, until: -1, expiry: RESTART, tooltip_minute: -1, status: null_mut(),
                spin: null_mut(), until_entry: null_mut(), pause: null_mut(), reset: null_mut(), off: null_mut(),
                restart_choice: null_mut(), stop_choice: null_mut(), overtime_choice: null_mut() }
    }

    fn clear_popover(&mut self) {
        self.status = null_mut();
        self.spin = null_mut();
        self.until_entry = null_mut();
        self.pause = null_mut();
        self.reset = null_mut();
        self.off = null_mut();
        self.restart_choice = null_mut();
        self.stop_choice = null_mut();
        self.overtime_choice = null_mut();
    }
}

struct ClockPill {
    clock: *mut Widget, // GtkButton: opens the popover too, when no timer shows
    clock_label: *mut Widget,
    clock_icon: *mut Widget, // instead of the time when it is hidden
    shown: bool,
    twelve_hour: bool,
    seconds: bool,
    timers_on: bool, // [Clock] timers: off, no timer and no popover
    timers: [Timer; TIMER_COUNT],
    popover: *mut Widget, // open, else NULL
    frozen: bool,         // LOOKIN_CLOCK_FROZEN: nothing moves
    clock_text: *mut c_char,
    source: c_uint,
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".clock-pill label { font-feature-settings: \"tnum\"; }button.status-pill.clock-clock { padding: 2px 4px; }label.clock-time { color: @fg_muted; font-size: @size_bar; }button.status-pill.clock-timer-paused > label { color: @fg_faint; }button.status-pill.clock-timer-inverse,button.status-pill.clock-timer-inverse:hover { background-color: @fg_bright; }button.status-pill.clock-timer-inverse > label,button.status-pill.clock-timer-inverse:hover > label { color: @bg_bar; }.clock-popover label.clock-status { font-feature-settings: \"tnum\"; }".as_ptr());
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe fn on_click(widget: *mut Widget, handler: ButtonHandler, data: *mut c_void) {
    connect(widget.cast(), c"clicked", std::mem::transmute::<ButtonHandler, unsafe extern "C" fn()>(handler), data);
}

unsafe fn animations_on(widget: *mut Widget) -> Gboolean {
    let mut on: Gboolean = TRUE;
    gobject::g_object_get(gtk::gtk_widget_get_settings(widget).cast(), c"gtk-enable-animations".as_ptr(),
                          &mut on as *mut Gboolean, std::ptr::null::<c_char>());
    on
}

unsafe fn set_class(widget: *mut Widget, name: &CStr, on: bool) {
    if on {
        gtk::gtk_widget_add_css_class(widget, name.as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(widget, name.as_ptr());
    }
}

/// g_strstrip, a macro in C
unsafe fn strstrip(s: *mut c_char) -> *mut c_char {
    glib::g_strchomp(glib::g_strchug(s))
}

unsafe fn update_clock(p: &mut ClockPill, now: i64) {
    let dt = if p.frozen {
        glib::g_date_time_new_local(2026, 1, 1, 12, 0, 0.0)
    } else {
        g_date_time_new_from_unix_local_usec(now)
    };
    let format: &CStr = match (p.twelve_hour, p.seconds) {
        (true, true) => c"%-I:%M:%S %p",
        (true, false) => c"%-I:%M %p",
        (false, true) => c"%H:%M:%S",
        (false, false) => c"%H:%M",
    };
    let mut text = strstrip(glib::g_date_time_format(dt, format.as_ptr())); // %p is empty in some languages
    if glib::g_strcmp0(text, p.clock_text) != 0 {
        gtk::gtk_label_set_text(p.clock_label.cast(), text);
        glib::g_free(p.clock_text.cast());
        p.clock_text = text;
        text = null_mut();
        let date = glib::g_date_time_format(dt, tr_static("%A, %B %-d, %Y"));
        let tip = if p.timers_on {
            glib::g_strdup_printf(c"%s\n%s".as_ptr(), date, tr_static("Click: Timers"))
        } else {
            glib::g_strdup(date)
        };
        gtk::gtk_widget_set_tooltip_text(p.clock, tip);
        glib::g_free(tip.cast());
        glib::g_free(date.cast());
    }
    glib::g_free(text.cast());
    glib::g_date_time_unref(dt);
}

unsafe fn set_button_label(button: *mut Widget, label: *const c_char) {
    if glib::g_strcmp0(gtk::gtk_button_get_label(button.cast()), label) != 0 {
        gtk::gtk_button_set_label(button.cast(), label);
    }
}

/// hour:minute as the clock shows it (24-hour or 12-hour)
unsafe fn time_of_day(p: &ClockPill, minutes: c_int) -> *mut c_char {
    let dt = glib::g_date_time_new_local(2026, 1, 1, minutes / 60, minutes % 60, 0.0);
    let format: &CStr = if p.twelve_hour { c"%-I:%M %p" } else { c"%H:%M" };
    let text = strstrip(glib::g_date_time_format(dt, format.as_ptr()));
    glib::g_date_time_unref(dt);
    text
}

/// The page of t in the open popover
unsafe fn update_popover_page(t: &mut Timer, text: *const c_char, expired: bool, overtime: bool) {
    if t.status.is_null() {
        return;
    }
    let status = if !t.enabled {
        glib::g_strdup(tr_static("Off"))
    } else if expired {
        glib::g_strdup_printf(tr_static("%s — expired"), text)
    } else if t.countdown.paused != FALSE {
        glib::g_strdup_printf(tr_static("%s — paused"), text)
    } else if overtime {
        glib::g_strdup_printf(tr_static("%s — overtime"), text)
    } else if t.until >= 0 {
        let target = time_of_day(&*t.pill, t.until);
        let s = glib::g_strdup_printf(tr_static("%1$s — until %2$s"), text, target);
        glib::g_free(target.cast());
        s
    } else {
        glib::g_strdup_printf(tr_static("%s — running"), text)
    };
    if glib::g_strcmp0(gtk::gtk_label_get_text(t.status.cast()), status) != 0 {
        gtk::gtk_label_set_text(t.status.cast(), status);
    }
    glib::g_free(status.cast());
    let paused = t.enabled && t.countdown.paused != FALSE;
    set_button_label(t.pause, if paused { tr_static("_Resume") } else { tr_static("_Pause") });
    gtk::gtk_widget_set_sensitive(t.pause, (t.enabled && !expired && t.until < 0) as Gboolean);
    gtk::gtk_widget_set_sensitive(t.reset, t.enabled as Gboolean);
    gtk::gtk_widget_set_sensitive(t.off, t.enabled as Gboolean);
}

/// The text after a leading minus sign
unsafe fn without_minus(text: *const c_char) -> *const c_char {
    if *text == b'-' as c_char {
        text.add(1)
    } else {
        text
    }
}

unsafe fn update_tooltip(t: &mut Timer, left: i64, text: *const c_char, expired: bool, overtime: bool) {
    let c = &t.countdown;
    let paused = c.paused != FALSE;
    // The tooltip changes once a minute (and on a click)
    let minutes = if left > 0 { (left + MINUTE - 1) / MINUTE } else { -(-left / MINUTE) };
    let minute = ((minutes * 2 + paused as i64) * 2 + overtime as i64) * 3 + t.expiry as i64;
    if minute == t.tooltip_minute {
        return;
    }
    t.tooltip_minute = minute;
    let total = countdown_format(c.duration, c.duration);
    let target = if t.until >= 0 { time_of_day(&*t.pill, t.until) } else { null_mut() };
    let n = t.number;
    let state = if !target.is_null() {
        if expired {
            glib::g_strdup_printf(tr_static("Timer %1$u expired at %2$s"), n, target)
        } else if overtime {
            glib::g_strdup_printf(tr_static("Timer %1$u: %2$s past %3$s"), n, without_minus(text), target)
        } else {
            glib::g_strdup_printf(tr_static("Timer %1$u: %2$s left until %3$s"), n, text, target)
        }
    } else if expired {
        glib::g_strdup_printf(tr_static("Timer %1$u expired after %2$s"), n, total)
    } else if overtime {
        let over = without_minus(text);
        if paused {
            glib::g_strdup_printf(tr_static("Timer %1$u paused: %2$s over %3$s"), n, over, total)
        } else {
            glib::g_strdup_printf(tr_static("Timer %1$u: %2$s over %3$s"), n, over, total)
        }
    } else if paused {
        glib::g_strdup_printf(tr_static("Timer %1$u paused: %2$s left of %3$s"), n, text, total)
    } else {
        glib::g_strdup_printf(tr_static("Timer %1$u: %2$s left of %3$s"), n, text, total)
    };
    let cycle = if t.expiry == STOP {
        glib::g_strdup(tr_static("Stops at 0:00 when it expires"))
    } else if t.expiry == OVERTIME {
        glib::g_strdup(tr_static("Counts on below 0:00 when it expires"))
    } else if !target.is_null() {
        glib::g_strdup(tr_static("Restarts for the same time tomorrow when it expires"))
    } else {
        glib::g_strdup_printf(tr_static("Cycle %u (restarts when it expires)"), c.cycle)
    };
    let click = if !target.is_null() {
        tr_static("Click: Timers, Start, Reset")
    } else {
        tr_static("Click: Timers, Start, Pause, Reset — Right-Click: Pause / Resume")
    };
    let tip = glib::g_strdup_printf(c"%s\n%s\n%s".as_ptr(), state, cycle, click);
    gtk::gtk_widget_set_tooltip_text(t.button, tip);
    for s in [tip, cycle, state, target, total] {
        glib::g_free(s.cast());
    }
}

unsafe fn update_timer(t: &mut Timer, now: i64, blink: Gboolean) {
    if !t.enabled {
        update_popover_page(t, null_mut(), false, false);
        return;
    }
    let mut left = countdown_left(&mut t.countdown, now);
    if t.until >= 0 && t.countdown.cycle > 1 {
        arm_until(t, now); // restarted: the same time the next day
        left = countdown_left(&mut t.countdown, now);
    }
    let overtime = countdown_overtime(&mut t.countdown, now) != FALSE;
    let expired = left <= 0 && !overtime;
    let text = countdown_format(left, t.countdown.duration);
    gtk::gtk_label_set_text(t.label.cast(), text);
    let paused = t.countdown.paused != FALSE;
    set_class(t.button, c"clock-timer-inverse", expired || (!paused && countdown_inverted(left, blink) != FALSE));
    set_class(t.button, c"clock-timer-paused", paused && !expired && !(*t.pill).frozen);
    update_tooltip(t, left, text, expired, overtime);
    update_popover_page(t, text, expired, overtime);
    glib::g_free(text.cast());
}

/// The time, or the icon while no timer shows (and timers are on), or
/// nothing
unsafe fn update_clock_visibility(p: &ClockPill) {
    let timer_shown = p.timers.iter().any(|t| t.enabled);
    gtk::gtk_widget_set_visible(p.clock_label, p.shown as Gboolean);
    gtk::gtk_widget_set_visible(p.clock_icon, (!p.shown) as Gboolean);
    gtk::gtk_widget_set_visible(p.clock, (p.shown || (p.timers_on && !timer_shown)) as Gboolean);
}

/// One wake-up at the next change: the second of a running timer (half
/// second while it blinks), else the clock's second or minute
unsafe fn schedule(p: *mut ClockPill) {
    let pr = &mut *p;
    if pr.source != 0 {
        glib::g_source_remove(pr.source);
    }
    pr.source = 0;
    if pr.frozen {
        return;
    }
    let now = glib::g_get_real_time();
    let unit = if pr.shown && pr.seconds { SECOND } else { MINUTE };
    let mut delay = unit - now % unit;
    let blink = animations_on(pr.clock);
    for t in pr.timers.iter_mut() {
        if !t.enabled || t.countdown.paused != FALSE {
            continue;
        }
        let left = countdown_left(&mut t.countdown, now);
        if left > 0 || t.countdown.expiry == OVERTIME {
            delay = delay.min(countdown_next_change(left, blink));
        }
    }
    pr.source = glib::g_timeout_add((delay / 1000) as c_uint + 1, Some(on_tick), p.cast());
}

unsafe fn refresh(p: *mut ClockPill) {
    let now = glib::g_get_real_time();
    let blink = animations_on((*p).clock);
    update_clock(&mut *p, now);
    update_clock_visibility(&*p);
    for i in 0..TIMER_COUNT {
        update_timer(&mut (*p).timers[i], now, blink);
    }
    schedule(p);
}

unsafe extern "C" fn on_tick(data: *mut c_void) -> Gboolean {
    let p = data as *mut ClockPill;
    (*p).source = 0;
    refresh(p);
    glib::G_SOURCE_REMOVE
}

unsafe fn toggle_pause(t: *mut Timer) {
    let t = &mut *t;
    let now = glib::g_get_real_time();
    if !t.enabled || t.until >= 0 || countdown_expired(&mut t.countdown, now) != FALSE {
        return;
    }
    if t.countdown.paused != FALSE {
        countdown_resume(&mut t.countdown, now);
    } else {
        countdown_pause(&mut t.countdown, now);
    }
    refresh(t.pill);
}

/// Room for the full duration (and the minus sign of overtime): the bar
/// does not move
unsafe fn set_label_width(t: &mut Timer) {
    let full = countdown_format(t.countdown.duration, t.countdown.duration);
    let width = libc::strlen(full) as c_int + (t.expiry == OVERTIME) as c_int;
    gtk::gtk_label_set_width_chars(t.label.cast(), width);
    glib::g_free(full.cast());
}

/// A new cycle of minutes, starting now (0: the timer is hidden, its
/// duration kept for the popover)
unsafe fn start_countdown(t: &mut Timer, duration: i64, now: i64) {
    countdown_start(&mut t.countdown, duration, now);
    countdown_set_expiry(&mut t.countdown, t.expiry, now);
    if (*t.pill).frozen {
        countdown_pause(&mut t.countdown, now);
    }
    set_label_width(t);
    set_class(t.button, c"clock-timer-inverse", false);
    t.tooltip_minute = -1;
}

unsafe fn start_minutes(t: *mut Timer, minutes: c_int) {
    let tr_ = &mut *t;
    tr_.enabled = minutes > 0;
    tr_.until = -1;
    gtk::gtk_widget_set_visible(tr_.button, tr_.enabled as Gboolean);
    if minutes > 0 {
        tr_.minutes = minutes;
    }
    start_countdown(tr_, tr_.minutes as i64 * MINUTE, glib::g_get_real_time());
    refresh(tr_.pill);
}

/// A new cycle up to the next t.until
unsafe fn arm_until(t: &mut Timer, now: i64) {
    let tz = glib::g_time_zone_new_local();
    let deadline = countdown_until(tz.cast(), t.until / 60, t.until % 60, now);
    glib::g_time_zone_unref(tz);
    start_countdown(t, deadline - now, now);
}

/// Counts down to hour:minute, today or tomorrow
unsafe fn start_until(t: *mut Timer, hour: c_int, minute: c_int) {
    let tr_ = &mut *t;
    tr_.enabled = true;
    tr_.until = hour * 60 + minute;
    gtk::gtk_widget_set_visible(tr_.button, TRUE);
    arm_until(tr_, glib::g_get_real_time());
    refresh(tr_.pill);
}

unsafe fn set_expiry(t: *mut Timer, expiry: c_int) {
    let tr_ = &mut *t;
    if tr_.expiry == expiry {
        return;
    }
    tr_.expiry = expiry;
    countdown_set_expiry(&mut tr_.countdown, expiry, glib::g_get_real_time());
    set_label_width(tr_);
    tr_.tooltip_minute = -1;
    refresh(tr_.pill);
}

// ---- The popover of a click on a timer or the clock ----

const PRESETS: [c_int; 4] = [5, 15, 25, 60];

unsafe fn popdown(widget: *mut Widget) {
    gtk::gtk_popover_popdown(gtk::gtk_widget_get_ancestor(widget, gtk::gtk_popover_get_type()).cast());
}

unsafe extern "C" fn on_preset_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = gobject::g_object_get_data(button.cast(), c"lookin-timer".as_ptr()) as *mut Timer;
    start_minutes(t, data as isize as c_int);
    popdown(button.cast());
}

unsafe fn start_spin(t: *mut Timer) {
    let spin = (*t).spin;
    gtk::gtk_spin_button_update(spin.cast());
    start_minutes(t, gtk::gtk_spin_button_get_value_as_int(spin.cast()));
    popdown(spin);
}

unsafe extern "C" fn on_start_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    start_spin(data.cast());
}

unsafe extern "C" fn on_spin_activate(_spin: *mut gtk::GtkSpinButton, data: *mut c_void) {
    start_spin(data.cast());
}

unsafe fn start_entry(t: *mut Timer) {
    let (mut hour, mut minute): (c_int, c_int) = (0, 0);
    let entry = (*t).until_entry;
    if countdown_parse_time(gtk::gtk_editable_get_text(entry.cast()), &mut hour, &mut minute) == FALSE {
        gtk::gtk_widget_add_css_class(entry, c"error".as_ptr());
        gtk::gtk_widget_grab_focus(entry);
        return;
    }
    start_until(t, hour, minute);
    popdown(entry);
}

unsafe extern "C" fn on_until_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    start_entry(data.cast());
}

unsafe extern "C" fn on_until_activate(_entry: *mut gtk::GtkEntry, data: *mut c_void) {
    start_entry(data.cast());
}

unsafe extern "C" fn on_until_changed(editable: *mut gtk::GtkEditable, _data: *mut c_void) {
    gtk::gtk_widget_remove_css_class(editable.cast(), c"error".as_ptr());
}

unsafe extern "C" fn on_pause_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    toggle_pause(data.cast());
    popdown(button.cast());
}

unsafe extern "C" fn on_reset_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut Timer;
    let until = (*t).until;
    if until >= 0 {
        start_until(t, until / 60, until % 60);
    } else {
        start_minutes(t, (*t).minutes);
    }
    popdown(button.cast());
}

unsafe extern "C" fn on_off_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    start_minutes(data.cast(), 0);
    popdown(button.cast());
}

unsafe extern "C" fn on_expiry_toggled(button: *mut gtk::GtkToggleButton, data: *mut c_void) {
    if gtk::gtk_toggle_button_get_active(button) == FALSE {
        return;
    }
    let expiry = gobject::g_object_get_data(button.cast(), c"lookin-expiry".as_ptr());
    set_expiry(data.cast(), expiry as isize as c_int);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, data: *mut c_void) {
    let p = &mut *(data as *mut ClockPill);
    if p.popover == popover.cast() {
        p.popover = null_mut();
        for t in p.timers.iter_mut() {
            t.clear_popover();
        }
    }
    glib::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe fn popover_button(label: *const c_char, handler: ButtonHandler, data: *mut c_void) -> *mut Widget {
    let button = gtk::gtk_button_new_with_mnemonic(label);
    on_click(button, handler, data);
    button
}

type ToggledHandler = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);

/// A toggle of the expiry action (in the group of first, unless NULL)
unsafe fn expiry_choice(t: *mut Timer, bx: *mut Widget, first: *mut Widget, label: *const c_char,
                        tooltip: *const c_char, expiry: c_int)
                        -> *mut Widget {
    let choice = gtk::gtk_toggle_button_new_with_label(label);
    gtk::gtk_widget_set_tooltip_text(choice, tooltip);
    if !first.is_null() {
        gtk::gtk_toggle_button_set_group(choice.cast(), first.cast());
    }
    gtk::gtk_toggle_button_set_active(choice.cast(), ((*t).expiry == expiry) as Gboolean);
    gobject::g_object_set_data(choice.cast(), c"lookin-expiry".as_ptr(), expiry as isize as *mut c_void);
    connect(choice.cast(), c"toggled",
            std::mem::transmute::<ToggledHandler, unsafe extern "C" fn()>(on_expiry_toggled), t.cast());
    gtk::gtk_box_append(bx.cast(), choice);
    choice
}

unsafe fn expanding_label(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    label
}

/// The page of a timer: its state, durations, expiry action and actions
unsafe fn timer_page(t: *mut Timer) -> *mut Widget {
    let tm = &mut *t;
    let data: *mut c_void = t.cast();
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);

    tm.status = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class(tm.status, c"clock-status".as_ptr());
    gtk::gtk_label_set_xalign(tm.status.cast(), 0.0);
    gtk::gtk_box_append(bx.cast(), tm.status);

    let presets = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_box_set_homogeneous(presets.cast(), TRUE);
    for minutes in PRESETS {
        let label = glib::g_strdup_printf(tr_static("%d min"), minutes);
        let preset = gtk::gtk_button_new_with_label(label);
        glib::g_free(label.cast());
        gtk::gtk_widget_set_tooltip_text(preset, tr_static("Start the timer with this duration"));
        gobject::g_object_set_data(preset.cast(), c"lookin-timer".as_ptr(), data);
        on_click(preset, on_preset_clicked, minutes as isize as *mut c_void);
        gtk::gtk_box_append(presets.cast(), preset);
    }
    gtk::gtk_box_append(bx.cast(), presets);

    let custom = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    tm.spin = gtk::gtk_spin_button_new_with_range(1.0, 1440.0, 1.0);
    gtk::gtk_spin_button_set_value(tm.spin.cast(), tm.minutes as f64);
    gtk::gtk_widget_set_tooltip_text(tm.spin, tr_static("Duration in minutes (Enter starts the timer)"));
    type SpinHandler = unsafe extern "C" fn(*mut gtk::GtkSpinButton, *mut c_void);
    connect(tm.spin.cast(), c"activate",
            std::mem::transmute::<SpinHandler, unsafe extern "C" fn()>(on_spin_activate), data);
    gtk::gtk_box_append(custom.cast(), tm.spin);
    gtk::gtk_box_append(custom.cast(), expanding_label(tr_static("minutes")));
    gtk::gtk_box_append(custom.cast(), popover_button(tr_static("_Start"), on_start_clicked, data));
    gtk::gtk_box_append(bx.cast(), custom);

    let until = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    tm.until_entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_width_chars(tm.until_entry.cast(), 8);
    // TRANSLATORS: example of a time of day in the entry of the timers menu
    gtk::gtk_entry_set_placeholder_text(tm.until_entry.cast(), tr_static("14:30"));
    if tm.until >= 0 {
        // parsed in any language
        let text = glib::g_strdup_printf(c"%02d:%02d".as_ptr(), tm.until / 60, tm.until % 60);
        gtk::gtk_editable_set_text(tm.until_entry.cast(), text);
        glib::g_free(text.cast());
    }
    gtk::gtk_widget_set_tooltip_text(tm.until_entry,
                                     tr_static("A time of day: 14:30, 14h30, 2:30 pm (Enter starts the timer)"));
    type EntryHandler = unsafe extern "C" fn(*mut gtk::GtkEntry, *mut c_void);
    type ChangedHandler = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
    connect(tm.until_entry.cast(), c"activate",
            std::mem::transmute::<EntryHandler, unsafe extern "C" fn()>(on_until_activate), data);
    connect(tm.until_entry.cast(), c"changed",
            std::mem::transmute::<ChangedHandler, unsafe extern "C" fn()>(on_until_changed), null_mut());
    let until_button = popover_button(tr_static("_Until"), on_until_clicked, data);
    gtk::gtk_widget_set_tooltip_text(until_button, tr_static("Count down to this time, today or tomorrow"));
    gtk::gtk_box_append(until.cast(), tm.until_entry);
    gtk::gtk_box_append(until.cast(), expanding_label(tr_static("time of day")));
    gtk::gtk_box_append(until.cast(), until_button);
    gtk::gtk_box_append(bx.cast(), until);

    let expiry = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let choices = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(choices, c"linked".as_ptr());
    tm.restart_choice =
        expiry_choice(t, choices, null_mut(), tr_static("Restart"),
                      tr_static("Start again at once with the same duration (or for the same time tomorrow)"), RESTART);
    let first = (*t).restart_choice;
    (*t).stop_choice = expiry_choice(t, choices, first, tr_static("Stop"),
                                     tr_static("Stay at 0:00 in reverse colours until Reset or Start"), STOP);
    (*t).overtime_choice =
        expiry_choice(t, choices, first, tr_static("Count On"),
                      tr_static("Count on below 0:00 (-0:01, -0:02…) in reverse colours until Reset or Start"),
                      OVERTIME);
    gtk::gtk_box_append(expiry.cast(), expanding_label(tr_static("When it expires")));
    gtk::gtk_box_append(expiry.cast(), choices);
    gtk::gtk_box_append(bx.cast(), expiry);

    let tm = &mut *t;
    let actions = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_box_set_homogeneous(actions.cast(), TRUE);
    tm.pause = popover_button(tr_static("_Pause"), on_pause_clicked, data);
    gtk::gtk_widget_set_tooltip_text(tm.pause, tr_static("Right-click on the timer does the same (not for a time of day)"));
    tm.reset = popover_button(tr_static("_Reset"), on_reset_clicked, data);
    gtk::gtk_widget_set_tooltip_text(tm.reset, tr_static("Start the current duration again from the beginning"));
    tm.off = popover_button(tr_static("_Off"), on_off_clicked, data);
    gtk::gtk_widget_set_tooltip_text(tm.off, tr_static("Hide this timer from the top bar"));
    gtk::gtk_box_append(actions.cast(), tm.pause);
    gtk::gtk_box_append(actions.cast(), tm.reset);
    gtk::gtk_box_append(actions.cast(), tm.off);
    gtk::gtk_box_append(bx.cast(), actions);
    bx
}

/// Opens under parent, on the page of shown
unsafe fn open_popover(p: *mut ClockPill, parent: *mut Widget, shown: *mut Timer) {
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, parent); // the pill styles only reach the button's own label
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_add_css_class(bx, c"clock-popover".as_ptr());
    gtk::gtk_widget_set_margin_top(bx, 8);
    gtk::gtk_widget_set_margin_bottom(bx, 8);
    gtk::gtk_widget_set_margin_start(bx, 8);
    gtk::gtk_widget_set_margin_end(bx, 8);

    let stack = gtk::gtk_stack_new();
    for i in 0..TIMER_COUNT {
        let name = glib::g_strdup_printf(c"timer%u".as_ptr(), (i + 1) as c_uint);
        let title = glib::g_strdup_printf(tr_static("Timer %u"), (i + 1) as c_uint);
        let page = timer_page(&mut (*p).timers[i]);
        gtk::gtk_stack_add_titled(stack.cast(), page, name, title);
        glib::g_free(title.cast());
        glib::g_free(name.cast());
    }
    let switcher = gtk::gtk_stack_switcher_new();
    gtk::gtk_stack_switcher_set_stack(switcher.cast(), stack.cast());
    gtk::gtk_widget_set_halign(switcher, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_box_append(bx.cast(), switcher);
    gtk::gtk_box_append(bx.cast(), stack);
    let page = glib::g_strdup_printf(c"timer%u".as_ptr(), (*shown).number);
    gtk::gtk_stack_set_visible_child_name(stack.cast(), page);
    glib::g_free(page.cast());

    gtk::gtk_popover_set_child(popover.cast(), bx);
    (*p).popover = popover;
    type ClosedHandler = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);
    connect(popover.cast(), c"closed",
            std::mem::transmute::<ClosedHandler, unsafe extern "C" fn()>(on_popover_closed), p.cast());
    refresh(p); // fills the pages
    gtk::gtk_popover_popup(popover.cast());
    gtk::gtk_widget_grab_focus((*shown).spin);
}

unsafe extern "C" fn on_timer_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut Timer;
    open_popover((*t).pill, button.cast(), t);
}

unsafe extern "C" fn on_clock_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let p = data as *mut ClockPill;
    if !(*p).timers_on {
        return;
    }
    open_popover(p, button.cast(), &mut (*p).timers[0]);
}

unsafe extern "C" fn on_timer_right_clicked(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                            data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    toggle_pause(data.cast());
}

unsafe extern "C" fn clock_pill_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut ClockPill);
    if p.source != 0 {
        glib::g_source_remove(p.source);
    }
    glib::g_free(p.clock_text.cast());
}

unsafe fn pill_get(pill: *mut Widget) -> *mut ClockPill {
    if pill.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data(pill.cast(), CLOCK_KEY.as_ptr()).cast()
}

/// Restart timer 1 of pill with minutes (0 hides it); nothing while the
/// timers are off
///
/// # Safety
/// `pill` is NULL or a clock pill.
#[no_mangle]
pub unsafe extern "C" fn clock_pill_set_timer(pill: *mut Widget, minutes: c_int) {
    let p = pill_get(pill);
    if !p.is_null() && (*p).timers_on {
        start_minutes(&mut (*p).timers[0], minutes);
    }
}

/// Timers off: every timer stops and hides, the popover closes; on again:
/// timer 1 starts with minutes
unsafe fn set_timers_on(p: *mut ClockPill, on: bool, minutes: c_int) {
    if (*p).timers_on == on {
        return;
    }
    (*p).timers_on = on;
    if on {
        start_minutes(&mut (*p).timers[0], minutes);
        return;
    }
    if !(*p).popover.is_null() {
        gtk::gtk_popover_popdown((*p).popover.cast());
    }
    for t in (*p).timers.iter_mut() {
        t.enabled = false;
        t.until = -1;
        gtk::gtk_widget_set_visible(t.button, FALSE);
    }
}

/// SettingsExpiry to CountdownExpiry
fn countdown_expiry_of(expiry: c_int) -> c_int {
    match expiry {
        1 => STOP,
        2 => OVERTIME,
        _ => RESTART,
    }
}

/// The expiry action of timer 1, without restarting it
///
/// # Safety
/// `pill` is NULL or a clock pill.
#[no_mangle]
pub unsafe extern "C" fn clock_pill_set_expiry(pill: *mut Widget, expiry: c_int) {
    let p = pill_get(pill);
    if !p.is_null() {
        set_expiry(&mut (*p).timers[0], countdown_expiry_of(expiry));
    }
}

/// Show the time and the timers as the [Clock] values of settings say
/// (timers turned on again: timer 1 starts with timer-minutes)
///
/// # Safety
/// `pill` is NULL or a clock pill, `settings` valid settings.
#[no_mangle]
pub unsafe extern "C" fn clock_pill_set_display(pill: *mut Widget, settings: *const Settings) {
    let p = pill_get(pill);
    if p.is_null() {
        return;
    }
    let s = &*settings;
    (*p).shown = s.clock_shown != FALSE;
    (*p).twelve_hour = s.clock_12h != FALSE;
    (*p).seconds = s.clock_seconds != FALSE;
    set_timers_on(p, s.timers_shown != FALSE, s.timer_minutes);
    glib::g_free((*p).clock_text.cast()); // the label and its tooltip are rewritten
    (*p).clock_text = null_mut();
    for t in (*p).timers.iter_mut() {
        t.tooltip_minute = -1; // times of day
    }
    refresh(p);
}

unsafe fn pill_button(child: *mut Widget) -> *mut Widget {
    let button = gtk::gtk_button_new();
    gtk::gtk_button_set_child(button.cast(), child);
    gtk::gtk_button_set_has_frame(button.cast(), FALSE);
    gtk::gtk_widget_set_focusable(button, FALSE);
    gtk::gtk_widget_add_css_class(button, c"status-pill".as_ptr());
    button
}

type PressedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

unsafe fn timer_init(p: *mut ClockPill, t: *mut Timer, number: c_uint) {
    let tm = &mut *t;
    tm.pill = p;
    tm.number = number;
    tm.label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(tm.label.cast(), 1.0);
    tm.button = pill_button(tm.label);
    gtk::gtk_widget_add_css_class(tm.button, c"clock-timer".as_ptr());
    gtk::gtk_widget_set_visible(tm.button, FALSE);
    on_click(tm.button, on_timer_clicked, t.cast());
    let right = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(right.cast(), 3); // GDK_BUTTON_SECONDARY
    connect(right.cast(), c"pressed",
            std::mem::transmute::<PressedHandler, unsafe extern "C" fn()>(on_timer_right_clicked), t.cast());
    gtk::gtk_widget_add_controller(tm.button, right.cast());
    tm.minutes = DEFAULT_MINUTES;
    tm.until = -1;
    countdown_start(&mut tm.countdown, DEFAULT_MINUTES as i64 * MINUTE, glib::g_get_real_time());
    tm.tooltip_minute = -1;
}

/// The row of the clock and the timers, with the [Clock] values of settings
///
/// # Safety
/// `settings` is valid settings.
#[no_mangle]
pub unsafe extern "C" fn clock_pill_new(settings: *const Settings) -> *mut Widget {
    ensure_css();
    let p = Box::into_raw(Box::new(ClockPill {
        clock: null_mut(),
        clock_label: null_mut(),
        clock_icon: null_mut(),
        shown: false,
        twelve_hour: false,
        seconds: false,
        timers_on: false,
        timers: [Timer::new(), Timer::new(), Timer::new()],
        popover: null_mut(),
        frozen: !glib::g_getenv(c"LOOKIN_CLOCK_FROZEN".as_ptr()).is_null(),
        clock_text: null_mut(),
        source: 0,
    }));
    let pr = &mut *p;
    pr.clock_label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class(pr.clock_label, c"clock-time".as_ptr());
    pr.clock_icon = icon_image_new(c"alarm".as_ptr());
    let clock_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_box_append(clock_box.cast(), pr.clock_icon);
    gtk::gtk_box_append(clock_box.cast(), pr.clock_label);
    pr.clock = pill_button(clock_box);
    gtk::gtk_widget_add_css_class(pr.clock, c"clock-clock".as_ptr());
    gtk::gtk_widget_set_valign(pr.clock, gtk::GTK_ALIGN_CENTER);
    on_click(pr.clock, on_clock_clicked, p.cast());

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_add_css_class(bx, c"clock-pill".as_ptr());
    gtk::gtk_box_append(bx.cast(), pr.clock);
    for i in 0..TIMER_COUNT {
        let t: *mut Timer = &mut (*p).timers[i];
        timer_init(p, t, (i + 1) as c_uint);
        gtk::gtk_box_append(bx.cast(), (*t).button);
    }
    let s = &*settings;
    let pr = &mut *p;
    pr.shown = s.clock_shown != FALSE;
    pr.twelve_hour = s.clock_12h != FALSE;
    pr.seconds = s.clock_seconds != FALSE;
    pr.timers_on = s.timers_shown != FALSE;
    pr.timers[0].expiry = countdown_expiry_of(s.timer_expiry);
    gobject::g_object_set_data_full(bx.cast(), CLOCK_KEY.as_ptr(), p.cast(), Some(clock_pill_free));
    clock_pill_set_timer(bx, s.timer_minutes);
    bx
}
