//! countdown: the repeating countdown

use crate::support::{cstr, owned, Suite};
use glib::ffi::{g_time_zone_new_offset, g_time_zone_new_utc, g_time_zone_unref, GTimeZone};
extern "C" {
    // glib/gtimezone.h (GLib 2.68; glib-sys exposes it behind a feature)
    fn g_time_zone_new_identifier(identifier: *const std::ffi::c_char) -> *mut GTimeZone;
}
use lookin::core::countdown::{
    countdown_expired, countdown_format, countdown_inverted, countdown_left, countdown_next_change, countdown_overtime,
    countdown_parse_time, countdown_pause, countdown_resume, countdown_seconds, countdown_set_expiry, countdown_start,
    countdown_until, Countdown, OVERTIME as COUNTDOWN_OVERTIME, RESTART as COUNTDOWN_RESTART, SECOND, STOP as COUNTDOWN_STOP,
};
use std::ffi::c_int;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "countdown",
    display: false,
    cases: &[
        ("count_and_restart", count_and_restart),
        ("stop_on_expiry", stop_on_expiry),
        ("overtime", overtime),
        ("clock_back", clock_back),
        ("pause", pause),
        ("minimum_duration", minimum_duration),
        ("seconds_and_format", seconds_and_format),
        ("inverted", inverted),
        ("next_change", next_change),
        ("until", until),
        ("parse_time", parse_time),
    ],
    ..Suite::BASE
};

const S: i64 = SECOND;
const T0: i64 = 1700000000 * S;

fn new() -> Countdown {
    // SAFETY: plain integers, set by countdown_start()
    unsafe { std::mem::zeroed() }
}

// SAFETY of the wrappers: a Countdown of ours
fn start(c: &mut Countdown, duration: i64, now: i64) {
    // SAFETY: see above
    unsafe { countdown_start(c, duration, now) };
}
fn left(c: &mut Countdown, now: i64) -> i64 {
    // SAFETY: see above
    unsafe { countdown_left(c, now) }
}
fn expired(c: &mut Countdown, now: i64) -> bool {
    // SAFETY: see above
    unsafe { countdown_expired(c, now) != 0 }
}
fn is_overtime(c: &mut Countdown, now: i64) -> bool {
    // SAFETY: see above
    unsafe { countdown_overtime(c, now) != 0 }
}
fn set_expiry(c: &mut Countdown, expiry: c_int, now: i64) {
    // SAFETY: see above
    unsafe { countdown_set_expiry(c, expiry, now) };
}
fn pause_at(c: &mut Countdown, now: i64) {
    // SAFETY: see above
    unsafe { countdown_pause(c, now) };
}
fn resume(c: &mut Countdown, now: i64) {
    // SAFETY: see above
    unsafe { countdown_resume(c, now) };
}
fn format(left: i64, duration: i64) -> Option<String> {
    // SAFETY: the text handed over
    unsafe { owned(countdown_format(left, duration)) }
}
fn inv(left: i64, blink: bool) -> bool {
    countdown_inverted(left, blink.into()) != 0
}

fn count_and_restart() {
    let mut c = new();
    start(&mut c, 60 * 60 * S, T0);
    assert_eq!(left(&mut c, T0), 3600 * S);
    assert_eq!(left(&mut c, T0 + 10 * S), 3590 * S);
    assert_eq!(c.cycle, 1);
    // Expired: restarts at once with the full duration
    assert_eq!(left(&mut c, T0 + 3600 * S), 3600 * S);
    assert_eq!(c.cycle, 2);
    // Several cycles missed (suspend): skipped whole
    assert_eq!(left(&mut c, T0 + 4 * 3600 * S + 5 * S), 3595 * S);
    assert_eq!(c.cycle, 5);
}

fn stop_on_expiry() {
    let mut c = new();
    start(&mut c, 60 * S, T0);
    set_expiry(&mut c, COUNTDOWN_STOP, T0);
    assert_eq!(left(&mut c, T0 + 59 * S), S);
    assert!(!expired(&mut c, T0 + 59 * S));
    // Expired: stays at 0, steady reverse colours
    assert_eq!(left(&mut c, T0 + 60 * S), 0);
    assert_eq!(left(&mut c, T0 + 3600 * S), 0);
    assert!(expired(&mut c, T0 + 3600 * S));
    assert_eq!(c.cycle, 1);
    assert!(inv(0, true));
    assert_eq!(format(0, c.duration).as_deref(), Some("0:00"));
    // Back to restart: a new cycle from now
    set_expiry(&mut c, COUNTDOWN_RESTART, T0 + 4000 * S);
    assert_eq!(left(&mut c, T0 + 4010 * S), 50 * S);
    assert_eq!(c.cycle, 2);
    // Switched to stop while running: only the expiry changes
    set_expiry(&mut c, COUNTDOWN_STOP, T0 + 4010 * S);
    assert_eq!(left(&mut c, T0 + 4020 * S), 40 * S);
    // A new start restarts on expiry again
    start(&mut c, 60 * S, T0);
    assert_eq!(c.expiry, COUNTDOWN_RESTART);
}

fn overtime() {
    let mut c = new();
    start(&mut c, 60 * S, T0);
    set_expiry(&mut c, COUNTDOWN_OVERTIME, T0);
    assert_eq!(left(&mut c, T0 + 59 * S), S);
    assert!(!is_overtime(&mut c, T0 + 59 * S));
    // Expired: counts on below 0, steady reverse colours
    assert_eq!(left(&mut c, T0 + 60 * S), 0);
    assert_eq!(left(&mut c, T0 + 125 * S), -65 * S);
    assert!(is_overtime(&mut c, T0 + 125 * S));
    assert!(!expired(&mut c, T0 + 125 * S));
    assert_eq!(c.cycle, 1);
    assert!(inv(-65 * S, true));
    // The first second over shows 0:00, then -0:01
    assert_eq!(countdown_seconds(-S / 2), 0);
    assert_eq!(countdown_seconds(-S), -1);
    assert_eq!(countdown_seconds(-S - 1), -1);
    assert_eq!(countdown_next_change(-S / 4, 1), 3 * S / 4);
    assert_eq!(countdown_next_change(-S, 1), S);
    assert_eq!(format(-65 * S - S / 2, c.duration).as_deref(), Some("-1:05"));
    assert_eq!(format(-3599 * S, c.duration).as_deref(), Some("-59:59"));
    assert_eq!(format(-3600 * S, c.duration).as_deref(), Some("-1:00:00")); // an hour over: hours
    assert_eq!(format(-S / 2, c.duration).as_deref(), Some("0:00"));
    assert_eq!(format(-3601 * S, 120 * 60 * S).as_deref(), Some("-1:00:01"));
    // Paused in overtime, then resumed
    pause_at(&mut c, T0 + 125 * S);
    assert_eq!(left(&mut c, T0 + 500 * S), -65 * S);
    resume(&mut c, T0 + 500 * S);
    assert_eq!(left(&mut c, T0 + 510 * S), -75 * S);
    // Switched to stop: 0; back to overtime: the time since the deadline
    set_expiry(&mut c, COUNTDOWN_STOP, T0 + 510 * S);
    assert_eq!(left(&mut c, T0 + 520 * S), 0);
    set_expiry(&mut c, COUNTDOWN_OVERTIME, T0 + 520 * S);
    assert_eq!(left(&mut c, T0 + 520 * S), -85 * S);
    // Paused in overtime, switched to stop: 0
    pause_at(&mut c, T0 + 520 * S);
    set_expiry(&mut c, COUNTDOWN_STOP, T0 + 530 * S);
    assert_eq!(left(&mut c, T0 + 540 * S), 0);
    // Switched to restart: a new cycle from now
    resume(&mut c, T0 + 540 * S);
    set_expiry(&mut c, COUNTDOWN_OVERTIME, T0 + 540 * S);
    set_expiry(&mut c, COUNTDOWN_RESTART, T0 + 540 * S);
    assert_eq!(left(&mut c, T0 + 550 * S), 50 * S);
    assert_eq!(c.cycle, 2);
}

fn clock_back() {
    let mut c = new();
    start(&mut c, 60 * S, T0);
    assert_eq!(left(&mut c, T0 - 3600 * S), 60 * S);
    assert_eq!(left(&mut c, T0 - 3600 * S + 30 * S), 30 * S);
}

fn pause() {
    let mut c = new();
    start(&mut c, 60 * S, T0);
    pause_at(&mut c, T0 + 20 * S);
    assert_eq!(left(&mut c, T0 + 500 * S), 40 * S);
    resume(&mut c, T0 + 500 * S);
    assert_eq!(left(&mut c, T0 + 510 * S), 30 * S);
    resume(&mut c, T0 + 520 * S); // already running: no effect
    assert_eq!(left(&mut c, T0 + 520 * S), 20 * S);
    assert_eq!(c.cycle, 1);
}

fn minimum_duration() {
    let mut c = new();
    start(&mut c, 0, T0);
    assert_eq!(c.duration, S);
}

fn seconds_and_format() {
    assert_eq!(countdown_seconds(3600 * S), 3600);
    assert_eq!(countdown_seconds(3599 * S + 1), 3600);
    assert_eq!(countdown_seconds(1), 1);
    assert_eq!(countdown_seconds(0), 0);

    assert_eq!(format(3600 * S, 3600 * S).as_deref(), Some("60:00"));
    assert_eq!(format(65 * S - 1, 3600 * S).as_deref(), Some("1:05"));
    assert_eq!(format(3600 * S, 120 * 60 * S).as_deref(), Some("1:00:00"));
    assert_eq!(format(59 * S, 120 * 60 * S).as_deref(), Some("0:00:59"));
}

fn inverted() {
    assert!(!inv(61 * S, true));
    assert!(inv(60 * S, true));
    assert!(inv(11 * S - S / 4, true)); // steady before the last 10 s
    // Last 10 s: reverse in the first half of each second shown
    assert!(inv(10 * S, true));
    assert!(inv(9 * S + S / 2 + 1, true));
    assert!(!inv(9 * S + S / 2, true));
    assert!(!inv(9 * S + 1, true));
    assert!(inv(9 * S, true));
    // No blinking: steady
    assert!(inv(9 * S + 1, false));
}

fn next_change() {
    assert_eq!(countdown_next_change(3600 * S, 1), S);
    assert_eq!(countdown_next_change(30 * S + S / 4, 1), S / 4);
    assert_eq!(countdown_next_change(10 * S, 1), S / 2);
    assert_eq!(countdown_next_change(9 * S + S / 2, 1), S / 2);
    assert_eq!(countdown_next_change(10 * S, 0), S);
}

fn until_in(tz: *mut GTimeZone, hour: c_int, minute: c_int, now: i64) -> i64 {
    // SAFETY: a live zone
    unsafe { countdown_until(tz.cast(), hour, minute, now) }
}

fn until() {
    // SAFETY: zones made and unreferenced here
    let utc = unsafe { g_time_zone_new_utc() };
    // T0 is 2023-11-14 22:13:20 UTC
    let midnight = T0 - (22 * 3600 + 13 * 60 + 20) * S;
    assert_eq!(until_in(utc, 23, 0, T0), midnight + 23 * 3600 * S);
    // Passed today, or this very minute: tomorrow
    assert_eq!(until_in(utc, 9, 30, T0), midnight + (24 + 9) * 3600 * S + 30 * 60 * S);
    assert_eq!(until_in(utc, 22, 13, T0), midnight + (24 + 22) * 3600 * S + 13 * 60 * S);
    // Exactly at the time: the next day
    assert_eq!(until_in(utc, 23, 0, midnight + 23 * 3600 * S), midnight + 47 * 3600 * S);
    // SAFETY: as above
    unsafe { g_time_zone_unref(utc) };
    // Another offset: 22:13 UTC is 00:13 at +02:00
    // SAFETY: as above
    let plus2 = unsafe { g_time_zone_new_offset(2 * 3600) };
    assert_eq!(until_in(plus2, 1, 0, T0), T0 + (46 * 60 + 40) * S);
    // SAFETY: as above
    unsafe { g_time_zone_unref(plus2) };
    // Daylight saving: 2024-03-31 in Paris skips 02:00-03:00
    // SAFETY: as above
    let paris = unsafe { g_time_zone_new_identifier(c"Europe/Paris".as_ptr()) };
    if !paris.is_null() {
        let before = 1711843200 * S; // 2024-03-31 00:00 UTC, 01:00 in Paris
        let at = until_in(paris, 4, 0, before); // 02:00 UTC after the change
        assert_eq!(at, before + 2 * 3600 * S);
        let skipped = until_in(paris, 2, 30, before);
        assert!(skipped > before);
        assert!(skipped <= before + 2 * 3600 * S);
        // SAFETY: as above
        unsafe { g_time_zone_unref(paris) };
    }
}

fn parse_time() {
    const GOOD: &[(&str, c_int, c_int)] = &[
        ("14:30", 14, 30),
        (" 9:05 ", 9, 5),
        ("14h30", 14, 30),
        ("14H", 14, 0),
        ("14.30", 14, 30),
        ("1430", 14, 30),
        ("930", 9, 30),
        ("9", 9, 0),
        ("0:00", 0, 0),
        ("23:59", 23, 59),
        ("2:30 pm", 14, 30),
        ("2PM", 14, 0),
        ("12 a.m.", 0, 0),
        ("12:15pm", 12, 15),
        ("7 a", 7, 0),
    ];
    for &(text, hour, minute) in GOOD {
        let (mut h, mut m) = (-1, -1);
        let t = cstr(text);
        // SAFETY: a C string; ints of ours
        assert!(unsafe { countdown_parse_time(t.as_ptr(), &mut h, &mut m) } != 0, "{text}");
        assert_eq!(h, hour);
        assert_eq!(m, minute);
    }
    const BAD: &[&str] =
        &["", "pm", "24:00", "14:60", "14:3", "14h3", "13 pm", "0am", "12345", "14:30:00", "ab", "-1", "14 30", "14:30 xm"];
    for &text in BAD {
        let (mut h, mut m) = (-1, -1);
        let t = cstr(text);
        // SAFETY: a C string; ints of ours
        assert!(unsafe { countdown_parse_time(t.as_ptr(), &mut h, &mut m) } == 0, "{text}");
        assert_eq!(h, -1);
    }
    // SAFETY: NULL everywhere is allowed
    assert!(unsafe { countdown_parse_time(null(), null_mut(), null_mut()) } == 0);
}
