//! clock_pill, with LOOKIN_CLOCK_FROZEN (a fixed time, stopped timers): the
//! time as the settings say (24-hour, 12-hour, seconds; the icon when
//! hidden), timer 1 from the settings, set_timer / set_expiry / set_display,
//! the timers off, the popover's pages and actions, a right click pausing.
//! Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{
    all_of, child, children, click, click_of, emit, is, label_text, nth, press, to, tooltip, visible, window,
};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::clock::clock_pill::{clock_pill_new, clock_pill_set_display, clock_pill_set_expiry, clock_pill_set_timer};
use lookin::core::settings_store::Settings;
use std::ffi::c_int;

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

fn find_label_widget(root: &Widget) -> Option<Widget> {
    if is::<gtk4::Label>(root) && visible(root) && !label_text(root).is_empty() {
        return Some(root.clone());
    }
    children(root).iter().filter(|c| !is::<gtk4::Popover>(c)).find_map(find_label_widget)
}

/// The text a button of the pill shows
fn text_of(button: &Widget) -> String {
    label_text(find_label_widget(button).expect("a label"))
}

fn popover_of(button: &Widget) -> Option<gtk4::Popover> {
    children(button).into_iter().find(|c| is::<gtk4::Popover>(c) && visible(c)).map(to)
}

/// The button whose label is label
fn find_button(root: &Widget, label: &str) -> gtk4::Button {
    all_of::<gtk4::Button>(root).into_iter().find(|b| b.label().as_deref() == Some(label)).expect(label)
}

fn visible_page(popover: Option<gtk4::Popover>) -> Widget {
    stack_of(popover).visible_child().unwrap()
}

fn stack_of(popover: Option<gtk4::Popover>) -> gtk4::Stack {
    nth(popover.expect("a popover"), 0)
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

fn set_display(pill: &Widget, s: &Settings) {
    clock_pill_set_display(pill, s);
}

fn set_timer(pill: &Widget, minutes: c_int) {
    clock_pill_set_timer(pill, minutes);
}

fn set_expiry(pill: &Widget, expiry: c_int) {
    clock_pill_set_expiry(pill, expiry);
}

fn width_chars(button: &Widget) -> c_int {
    to::<gtk4::Label>(find_label_widget(button).unwrap()).width_chars()
}

fn new_pill(s: &Settings) -> (Widget, gtk4::Window) {
    let pill = clock_pill_new(s).upcast::<Widget>();
    let win = window(&pill);
    (pill, win)
}

fn destroy(win: &gtk4::Window) {
    win.destroy();
    spin(30);
}

fn clock() {
    if no_display() {
        return;
    }
    let mut s = settings(true, false, false, false, 0);
    let (pill, win) = &new_pill(&s);
    let clock = &child(pill, 0);
    // Timers off: nothing shown until set_display (the top bar calls it)
    set_display(pill, &s);
    assert_eq!(text_of(clock), "12:00");
    assert!(visible(clock));
    s = settings(true, false, true, false, 0);
    set_display(pill, &s);
    assert_eq!(text_of(clock), "12:00:00");
    s = settings(true, true, false, false, 0);
    set_display(pill, &s);
    assert!(text_of(clock).starts_with("12:00"));
    // Hidden, no timers: nothing shows
    s = settings(false, false, false, false, 0);
    set_display(pill, &s);
    assert!(!visible(clock));
    // Hidden, timers on but none running: the icon
    s = settings(false, false, false, true, 0);
    set_display(pill, &s);
    assert!(visible(clock));
    assert!(tooltip(clock).unwrap().ends_with("Click: Timers"));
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
    let (pill, win) = &new_pill(&s);
    let t1 = &child(pill, 1);
    assert!(visible(t1));
    assert_eq!(text_of(t1), "25:00");
    assert_eq!(width_chars(t1), 5);
    assert!(!visible(child(pill, 2)));
    assert!(tooltip(t1).unwrap().contains("25:00 left of 25:00"));
    assert!(tooltip(t1).unwrap().contains("Cycle 1"));
    set_timer(pill, 120);
    assert_eq!(text_of(t1), "2:00:00");
    set_expiry(pill, SETTINGS_EXPIRY_COUNT_ON);
    assert_eq!(width_chars(t1), 8);
    assert!(tooltip(t1).unwrap().contains("Counts on below 0:00"));
    set_expiry(pill, SETTINGS_EXPIRY_STOP);
    assert!(tooltip(t1).unwrap().contains("Stops at 0:00"));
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
    assert_eq!(text_of(t1), "10:00");
    // Another widget is refused quietly
    let other = gtk4::Label::new(None).upcast::<Widget>();
    set_timer(&other, 3);
    set_expiry(&other, SETTINGS_EXPIRY_STOP);
    set_display(&other, &s);
    destroy(win);
}

fn popover() {
    if no_display() {
        return;
    }
    let s = settings(true, false, false, true, 5);
    let (pill, win) = &new_pill(&s);
    let t1 = &child(pill, 1);
    click(t1);
    spin(50);
    let popover = popover_of(t1);
    let page = &visible_page(popover);
    // Frozen: a timer is paused
    let status = find_label_widget(page).unwrap();
    assert_eq!(label_text(status), "5:00 — paused");
    find_button(page, "_Resume");
    // A preset: timer 1 restarts with it, the popover closes
    click(find_button(page, "15 min"));
    spin(50);
    assert_eq!(text_of(t1), "15:00");
    assert!(popover_of(t1).is_none());
    // The clock opens timer 1's page too; Off hides the timer
    click(child(pill, 0));
    spin(50);
    let popover = popover_of(&child(pill, 0));
    let page = &visible_page(popover);
    to::<gtk4::ToggleButton>(find_button(page, "Stop")).set_active(true);
    assert!(tooltip(t1).unwrap().contains("Stops at 0:00"));
    click(find_button(page, "_Off"));
    spin(50);
    assert!(!visible(t1));
    // A time of day: wrong, then right
    click(child(pill, 0));
    spin(50);
    let popover = popover_of(&child(pill, 0));
    let page = &visible_page(popover);
    let entry = &children(page)
        .iter()
        .filter_map(|row| row.first_child()?.downcast::<gtk4::Entry>().ok())
        .next_back()
        .expect("an entry");
    let has_error = || entry.has_css_class("error");
    entry.set_text("nonsense");
    click(find_button(page, "_Until"));
    assert!(has_error());
    entry.set_text("14:30");
    assert!(!has_error());
    emit(entry, "activate");
    spin(50);
    assert!(visible(t1));
    assert!(tooltip(t1).unwrap().contains("until 14:30"));
    // Timer 2 started from its page; a click on it opens its page
    click(t1);
    spin(50);
    let popover = popover_of(t1);
    let stack = stack_of(popover);
    stack.set_visible_child_name("timer2");
    click(find_button(&stack.visible_child().unwrap(), "25 min"));
    spin(50);
    let t2 = &child(pill, 2);
    assert!(visible(t2));
    assert_eq!(text_of(t2), "25:00");
    click(t2);
    spin(50);
    let stack = stack_of(popover_of(t2));
    assert_eq!(stack.visible_child_name().as_deref(), Some("timer2"));
    popover_of(t2).unwrap().popdown();
    spin(50); // unparented at idle
    destroy(win);
}

fn right_click() {
    if no_display() {
        return;
    }
    let s = settings(true, false, false, true, 5);
    let (pill, win) = &new_pill(&s);
    let t1 = &child(pill, 1);
    let right = &click_of(t1, gtk4::gdk::ffi::GDK_BUTTON_SECONDARY);
    assert!(tooltip(t1).unwrap().contains("paused"));
    press(right, 1, 2.0, 2.0);
    assert!(!tooltip(t1).unwrap().contains("paused"));
    press(right, 1, 2.0, 2.0);
    assert!(tooltip(t1).unwrap().contains("paused"));
    destroy(win);
}
