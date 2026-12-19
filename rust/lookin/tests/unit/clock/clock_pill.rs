//! clock_pill, with LOOKIN_CLOCK_FROZEN (a fixed time, stopped timers): the
//! time as the settings say (24-hour, 12-hour, seconds; the icon when
//! hidden), timer 1 from the settings, set_timer / set_expiry / set_display,
//! the timers off, the popover's pages and actions, a right click pausing.
//! Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use glib::ffi::g_usleep;
use glib::gobject_ffi::{g_object_unref, g_signal_emit_by_name, g_type_check_instance_is_a, GTypeInstance};
use gtk4::ffi as g;
use lookin::clock::clock_pill::{clock_pill_new, clock_pill_set_display, clock_pill_set_expiry, clock_pill_set_timer};
use lookin::core::settings_store::Settings;
use glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::c_int;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "clock_pill",
    display: true,
    cases: &[("clock", clock), ("timers", timers), ("popover", popover), ("right_click", right_click)],
    init: Some(init),
    ..Suite::BASE
};

// SettingsExpiry of core/settings_store.rs
use lookin::core::settings_store::{SETTINGS_EXPIRY_COUNT_ON, SETTINGS_EXPIRY_RESTART, SETTINGS_EXPIRY_STOP};

fn init() {
    setenv("LOOKIN_CLOCK_FROZEN", "1");
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            // SAFETY: a plain sleep
            unsafe { g_usleep(1000) };
        }
    }
}

fn is_a(w: W, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget (or controller)
    unsafe { g_type_check_instance_is_a(w as *mut GTypeInstance, t) != 0 }
}

fn children(w: W) -> Vec<W> {
    let mut v = Vec::new();
    // SAFETY: a live widget and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            v.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    v
}

fn nth(pill: W, n: usize) -> W {
    children(pill).get(n).copied().unwrap_or(null_mut())
}

fn label_text<'a>(w: W) -> &'a str {
    // SAFETY: a live label; its text read at once
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("")
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn find_label_widget(root: W) -> W {
    // SAFETY: GType getters
    let (label, pop) = unsafe { (g::gtk_label_get_type(), g::gtk_popover_get_type()) };
    if is_a(root, label) && visible(root) && !label_text(root).is_empty() {
        return root;
    }
    for c in children(root) {
        if is_a(c, pop) {
            continue;
        }
        let found = find_label_widget(c);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

/// The text a button of the pill shows
fn text_of<'a>(button: W) -> Option<&'a str> {
    let label = find_label_widget(button);
    (!label.is_null()).then(|| label_text(label))
}

fn find_button(root: W, label: &str) -> W {
    // SAFETY: GType getter; a live widget, its label read at once
    if is_a(root, unsafe { g::gtk_button_get_type() }) && unsafe { borrowed(g::gtk_button_get_label(root.cast())) } == Some(label) {
        return root;
    }
    children(root).into_iter().map(|c| find_button(c, label)).find(|f| !f.is_null()).unwrap_or(null_mut())
}

fn popover_of(button: W) -> W {
    // SAFETY: GType getter
    let pop = unsafe { g::gtk_popover_get_type() };
    children(button).into_iter().find(|&c| is_a(c, pop) && visible(c)).unwrap_or(null_mut())
}

fn find_stack(root: W) -> W {
    // SAFETY: GType getter
    if is_a(root, unsafe { g::gtk_stack_get_type() }) {
        return root;
    }
    children(root).into_iter().map(find_stack).find(|f| !f.is_null()).unwrap_or(null_mut())
}

fn visible_page(popover: W) -> W {
    let stack = find_stack(popover);
    if stack.is_null() {
        return null_mut();
    }
    // SAFETY: a live stack
    unsafe { g::gtk_stack_get_visible_child(stack.cast()) }
}

fn settings(shown: bool, h12: bool, seconds: bool, timers: bool, minutes: c_int) -> Settings {
    let mut s = Settings::default();
    s.clock_shown = shown.into();
    s.clock_12h = h12.into();
    s.clock_seconds = seconds.into();
    s.timers_shown = timers.into();
    s.timer_minutes = minutes;
    s.timer_expiry = SETTINGS_EXPIRY_RESTART;
    s
}

/// The pill as gtk4-rs holds it (NULL: another widget, not a pill)
fn pill_of(pill: W) -> gtk4::Widget {
    if pill.is_null() {
        return gtk4::Label::new(None).upcast();
    }
    // SAFETY: the pill, alive in its window
    unsafe { from_glib_none(pill) }
}

fn set_display(pill: W, s: &Settings) {
    clock_pill_set_display(&pill_of(pill), s);
}

fn set_timer(pill: W, minutes: c_int) {
    clock_pill_set_timer(&pill_of(pill), minutes);
}

fn set_expiry(pill: W, expiry: c_int) {
    clock_pill_set_expiry(&pill_of(pill), expiry);
}

fn tooltip(w: W) -> String {
    // SAFETY: a live widget; its tooltip copied
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.unwrap_or("").to_string()
}

fn emit_clicked(w: W) {
    // SAFETY: a live button
    unsafe { g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn width_chars(button: W) -> c_int {
    // SAFETY: the label of a pill button
    unsafe { g::gtk_label_get_width_chars(find_label_widget(button).cast()) }
}

fn new_pill(s: &Settings) -> (W, W) {
    let obj = clock_pill_new(s);
    let pill: W = obj.as_ptr();
    // SAFETY: a window of the test holding the pill (then its only owner)
    let win = unsafe { window(pill) };
    (pill, win)
}

fn destroy(win: W) {
    // SAFETY: the case's window
    unsafe { g::gtk_window_destroy(win.cast()) };
    spin(30);
}

fn clock() {
    if no_display() {
        return;
    }
    let mut s = settings(true, false, false, false, 0);
    let (pill, win) = new_pill(&s);
    let clock = nth(pill, 0);
    // Timers off: nothing shown until set_display (the top bar calls it)
    set_display(pill, &s);
    assert_eq!(text_of(clock), Some("12:00"));
    assert!(visible(clock));
    s = settings(true, false, true, false, 0);
    set_display(pill, &s);
    assert_eq!(text_of(clock), Some("12:00:00"));
    s = settings(true, true, false, false, 0);
    set_display(pill, &s);
    assert!(text_of(clock).unwrap().starts_with("12:00"));
    // Hidden, no timers: nothing shows
    s = settings(false, false, false, false, 0);
    set_display(pill, &s);
    assert!(!visible(clock));
    // Hidden, timers on but none running: the icon
    s = settings(false, false, false, true, 0);
    set_display(pill, &s);
    assert!(visible(clock));
    assert!(tooltip(clock).ends_with("Click: Timers"));
    // A timer running: the clock goes
    set_timer(pill, 5);
    assert!(!visible(clock));
    destroy(win);
}

fn timers() {
    if no_display() {
        return;
    }
    let mut s = settings(true, false, false, true, 25);
    let (pill, win) = new_pill(&s);
    let t1 = nth(pill, 1);
    assert!(visible(t1));
    assert_eq!(text_of(t1), Some("25:00"));
    assert_eq!(width_chars(t1), 5);
    assert!(!visible(nth(pill, 2)));
    assert!(tooltip(t1).contains("25:00 left of 25:00"));
    assert!(tooltip(t1).contains("Cycle 1"));
    set_timer(pill, 120);
    assert_eq!(text_of(t1), Some("2:00:00"));
    set_expiry(pill, SETTINGS_EXPIRY_COUNT_ON);
    assert_eq!(width_chars(t1), 8);
    assert!(tooltip(t1).contains("Counts on below 0:00"));
    set_expiry(pill, SETTINGS_EXPIRY_STOP);
    assert!(tooltip(t1).contains("Stops at 0:00"));
    set_timer(pill, 0);
    assert!(!visible(t1));
    // Timers off: set_timer does nothing; on again: timer 1 starts
    s = settings(true, false, false, false, 10);
    set_display(pill, &s);
    set_timer(pill, 15);
    assert!(!visible(t1));
    s = settings(true, false, false, true, 10);
    set_display(pill, &s);
    assert!(visible(t1));
    assert_eq!(text_of(t1), Some("10:00"));
    // NULL is refused quietly
    set_timer(null_mut(), 3);
    set_expiry(null_mut(), SETTINGS_EXPIRY_STOP);
    set_display(null_mut(), &s);
    destroy(win);
}

fn popover() {
    if no_display() {
        return;
    }
    let s = settings(true, false, false, true, 5);
    let (pill, win) = new_pill(&s);
    let t1 = nth(pill, 1);
    emit_clicked(t1);
    spin(50);
    let mut popover = popover_of(t1);
    assert!(!popover.is_null());
    let mut page = visible_page(popover);
    assert!(!page.is_null());
    // Frozen: a timer is paused
    let status = find_label_widget(page);
    assert_eq!(label_text(status), "5:00 — paused");
    assert!(!find_button(page, "_Resume").is_null());
    // A preset: timer 1 restarts with it, the popover closes
    emit_clicked(find_button(page, "15 min"));
    spin(50);
    assert_eq!(text_of(t1), Some("15:00"));
    assert!(popover_of(t1).is_null());
    // The clock opens timer 1's page too; Off hides the timer
    emit_clicked(nth(pill, 0));
    spin(50);
    popover = popover_of(nth(pill, 0));
    assert!(!popover.is_null());
    page = visible_page(popover);
    let stop = find_button(page, "Stop");
    // SAFETY: a live toggle button
    unsafe { g::gtk_toggle_button_set_active(stop.cast(), 1) };
    assert!(tooltip(t1).contains("Stops at 0:00"));
    emit_clicked(find_button(page, "_Off"));
    spin(50);
    assert!(!visible(t1));
    // A time of day: wrong, then right
    emit_clicked(nth(pill, 0));
    spin(50);
    popover = popover_of(nth(pill, 0));
    page = visible_page(popover);
    let mut entry: W = null_mut();
    // SAFETY: GType getter
    let entry_type = unsafe { g::gtk_entry_get_type() };
    for row in children(page) {
        // SAFETY: a live widget
        let c = unsafe { g::gtk_widget_get_first_child(row) };
        if !c.is_null() && is_a(c, entry_type) {
            entry = c;
        }
    }
    assert!(!entry.is_null());
    let has_error = |e: W| {
        // SAFETY: a live entry
        unsafe { g::gtk_widget_has_css_class(e, c"error".as_ptr()) != 0 }
    };
    let set_text = |e: W, t: &str| {
        let t = cstr(t);
        // SAFETY: a live entry; a C string
        unsafe { g::gtk_editable_set_text(e.cast(), t.as_ptr()) };
    };
    set_text(entry, "nonsense");
    emit_clicked(find_button(page, "_Until"));
    assert!(has_error(entry));
    set_text(entry, "14:30");
    assert!(!has_error(entry));
    // SAFETY: a live entry
    unsafe { g_signal_emit_by_name(entry.cast(), c"activate".as_ptr()) };
    spin(50);
    assert!(visible(t1));
    assert!(tooltip(t1).contains("until 14:30"));
    // Timer 2 started from its page; a click on it opens its page
    emit_clicked(t1);
    spin(50);
    popover = popover_of(t1);
    let mut stack = find_stack(popover);
    // SAFETY: a live stack; a C string
    unsafe {
        g::gtk_stack_set_visible_child_name(stack.cast(), c"timer2".as_ptr());
        emit_clicked(find_button(g::gtk_stack_get_visible_child(stack.cast()), "25 min"));
    }
    spin(50);
    let t2 = nth(pill, 2);
    assert!(visible(t2));
    assert_eq!(text_of(t2), Some("25:00"));
    emit_clicked(t2);
    spin(50);
    stack = find_stack(popover_of(t2));
    // SAFETY: a live stack; its child name read at once; a live popover
    unsafe {
        assert_eq!(borrowed(g::gtk_stack_get_visible_child_name(stack.cast())), Some("timer2"));
        g::gtk_popover_popdown(popover_of(t2).cast());
    }
    spin(50); // unparented at idle
    destroy(win);
}

fn right_click() {
    if no_display() {
        return;
    }
    let s = settings(true, false, false, true, 5);
    let (pill, win) = new_pill(&s);
    let t1 = nth(pill, 1);
    let mut right: *mut g::GtkEventController = null_mut();
    // SAFETY: the button's controllers listed then released (the gesture
    // stays: the button holds it)
    unsafe {
        let list = g::gtk_widget_observe_controllers(t1);
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(list) {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i) as *mut g::GtkEventController;
            if is_a(c.cast(), g::gtk_gesture_click_get_type())
                && g::gtk_gesture_single_get_button(c.cast()) == gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32
            {
                right = c;
            }
            g_object_unref(c.cast());
        }
        g_object_unref(list.cast());
    }
    assert!(!right.is_null());
    // SAFETY: the gesture the button holds
    unsafe { assert_eq!(g::gtk_gesture_single_get_button(right.cast()), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32) };
    assert!(tooltip(t1).contains("paused"));
    // SAFETY: "pressed" takes (gint, gdouble, gdouble)
    unsafe { g_signal_emit_by_name(right.cast(), c"pressed".as_ptr(), 1i32, 2.0f64, 2.0f64) };
    assert!(!tooltip(t1).contains("paused"));
    // SAFETY: as above
    unsafe { g_signal_emit_by_name(right.cast(), c"pressed".as_ptr(), 1i32, 2.0f64, 2.0f64) };
    assert!(tooltip(t1).contains("paused"));
    destroy(win);
}
