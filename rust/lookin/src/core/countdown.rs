//! A countdown that restarts, stops or counts on below 0 on expiry
//! (src/core/countdown.h)

use crate::glib::{cstr, strdup, Gboolean};
use crate::glib::{g_date_time_add_days, g_date_time_unref, GDateTime};
use std::ffi::{c_char, c_int, c_void};

extern "C" {
    fn g_date_time_new_from_unix_utc_usec(usec: i64) -> *mut GDateTime;
    fn g_date_time_to_timezone(dt: *mut GDateTime, tz: *mut c_void) -> *mut GDateTime;
    fn g_date_time_new(tz: *mut c_void, y: c_int, m: c_int, d: c_int, h: c_int, min: c_int, s: f64) -> *mut GDateTime;
    fn g_date_time_get_year(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_month(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_day_of_month(dt: *mut GDateTime) -> c_int;
    fn g_date_time_to_unix_usec(dt: *mut GDateTime) -> i64;
}

pub const SECOND: i64 = 1_000_000;
const HALF_SECOND: i64 = SECOND / 2;
const WARNING_SECONDS: i64 = 60;
const BLINK_SECONDS: i64 = 10;

/// CountdownExpiry
pub const RESTART: c_int = 0;
pub const STOP: c_int = 1;
pub const OVERTIME: c_int = 2;

/// Countdown
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Countdown {
    pub duration: i64,
    pub deadline: i64,
    pub left: i64,
    pub paused: Gboolean,
    pub cycle: u32,
    pub expiry: c_int,
}

impl Countdown {
    pub fn start(&mut self, duration: i64, now: i64) {
        self.duration = duration.max(SECOND);
        self.deadline = now + self.duration;
        self.left = self.duration;
        self.paused = 0;
        self.cycle = 1;
        self.expiry = RESTART;
    }

    pub fn left(&mut self, now: i64) -> i64 {
        if self.paused != 0 {
            return self.left;
        }
        if now >= self.deadline {
            if self.expiry == STOP {
                return 0;
            }
            if self.expiry == OVERTIME {
                return self.deadline - now;
            }
            let ended = (now - self.deadline) / self.duration + 1;
            self.deadline += ended * self.duration;
            self.cycle += ended.min((u32::MAX - self.cycle) as i64) as u32;
        } else if self.deadline - now > self.duration {
            self.deadline = now + self.duration; // the clock went back: restart this cycle
        }
        self.deadline - now
    }

    pub fn set_expiry(&mut self, expiry: c_int, now: i64) {
        let at_zero = self.left(now) <= 0;
        if expiry == RESTART && at_zero {
            self.deadline = now + self.duration;
            self.left = self.duration;
            self.cycle += (self.cycle < u32::MAX) as u32;
        } else if expiry == STOP && at_zero {
            self.left = 0; // paused in overtime
        }
        self.expiry = expiry;
    }
}

/// Whole seconds shown for left (rounded up)
pub fn seconds(left: i64) -> i64 {
    if left <= 0 {
        -(-left / SECOND)
    } else {
        (left + SECOND - 1) / SECOND
    }
}

/// Time left within the second shown, in (0, SECOND]
fn within_second(left: i64) -> i64 {
    left - (seconds(left) - 1) * SECOND
}

pub fn format(left: i64, duration: i64) -> String {
    let secs = seconds(left);
    let sign = if secs < 0 { "-" } else { "" };
    let secs = secs.abs();
    if seconds(duration) >= 100 * 60 || (!sign.is_empty() && secs >= 3600) {
        format!("{sign}{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{sign}{}:{:02}", secs / 60, secs % 60)
    }
}

/// Strips a trailing "am" / "pm" ("a.m.", "p", any case): 1 am, 2 pm, 0 none
fn strip_meridiem(text: &mut Vec<u8>) -> i32 {
    let end = text.len();
    let mut letters = end;
    while letters > 0 && (text[letters - 1].is_ascii_alphabetic() || text[letters - 1] == b'.') {
        letters -= 1;
    }
    if end - letters >= 8 {
        return 0;
    }
    let word: Vec<u8> = text[letters..].iter().filter(|&&c| c != b'.').map(u8::to_ascii_lowercase).collect();
    let meridiem = match word.as_slice() {
        b"am" | b"a" => 1,
        b"pm" | b"p" => 2,
        _ => 0,
    };
    if meridiem != 0 {
        text.truncate(letters);
        while text.last().is_some_and(|&c| crate::glib::is_space(c)) {
            text.pop();
        }
    }
    meridiem
}

/// A time of day typed by the user, or None
pub fn parse_time(text: &[u8]) -> Option<(c_int, c_int)> {
    let start = text.iter().position(|&c| !crate::glib::is_space(c)).unwrap_or(text.len());
    let end = text.iter().rposition(|&c| !crate::glib::is_space(c)).map_or(start, |e| e + 1);
    let mut copy = text[start..end.max(start)].to_vec();
    let meridiem = strip_meridiem(&mut copy);
    let s = &copy;
    let (mut i, mut value, mut digits) = (0usize, 0i32, 0);
    while i < s.len() && s[i].is_ascii_digit() && digits < 4 {
        value = value * 10 + (s[i] - b'0') as i32;
        i += 1;
        digits += 1;
    }
    let (h, m);
    if digits == 0 {
        return None;
    } else if i == s.len() {
        // "9", "14", "930", "1430"
        h = if digits <= 2 { value } else { value / 100 };
        m = if digits <= 2 { 0 } else { value % 100 };
    } else if digits <= 2 && matches!(s[i], b':' | b'h' | b'H' | b'.') {
        h = value;
        i += 1;
        let (mut mm, mut md) = (0, 0);
        while i < s.len() && s[i].is_ascii_digit() && md < 2 {
            mm = mm * 10 + (s[i] - b'0') as i32;
            i += 1;
            md += 1;
        }
        let ok = i == s.len() && (md == 2 || (md == 0 && matches!(s[i - 1], b'h' | b'H')));
        if !ok {
            return None;
        }
        m = mm;
    } else {
        return None;
    }
    if m > 59 {
        return None;
    }
    let h = if meridiem != 0 {
        if !(1..=12).contains(&h) {
            return None;
        }
        h % 12 + if meridiem == 2 { 12 } else { 0 }
    } else if h > 23 {
        return None;
    } else {
        h
    };
    Some((h, m))
}

#[no_mangle]
pub unsafe extern "C" fn countdown_start(c: *mut Countdown, duration: i64, now: i64) {
    (*c).start(duration, now)
}

#[no_mangle]
pub unsafe extern "C" fn countdown_left(c: *mut Countdown, now: i64) -> i64 {
    (*c).left(now)
}

#[no_mangle]
pub unsafe extern "C" fn countdown_expired(c: *mut Countdown, now: i64) -> Gboolean {
    ((*c).expiry == STOP && (*c).left(now) <= 0) as Gboolean
}

#[no_mangle]
pub unsafe extern "C" fn countdown_overtime(c: *mut Countdown, now: i64) -> Gboolean {
    ((*c).expiry == OVERTIME && (*c).left(now) <= 0) as Gboolean
}

#[no_mangle]
pub unsafe extern "C" fn countdown_set_expiry(c: *mut Countdown, expiry: c_int, now: i64) {
    (*c).set_expiry(expiry, now)
}

#[no_mangle]
pub unsafe extern "C" fn countdown_pause(c: *mut Countdown, now: i64) {
    let c = &mut *c;
    if c.paused == 0 {
        c.left = c.left(now);
        c.paused = 1;
    }
}

#[no_mangle]
pub unsafe extern "C" fn countdown_resume(c: *mut Countdown, now: i64) {
    let c = &mut *c;
    if c.paused != 0 {
        c.deadline = now + c.left;
        c.paused = 0;
    }
}

#[no_mangle]
pub extern "C" fn countdown_seconds(left: i64) -> i64 {
    seconds(left)
}

#[no_mangle]
pub extern "C" fn countdown_inverted(left: i64, blink: Gboolean) -> Gboolean {
    let secs = seconds(left);
    let inverted = if secs <= 0 {
        true
    } else if secs > WARNING_SECONDS {
        false
    } else if blink == 0 || secs > BLINK_SECONDS {
        true
    } else {
        within_second(left) > HALF_SECOND
    };
    inverted as Gboolean
}

#[no_mangle]
pub extern "C" fn countdown_next_change(left: i64, blink: Gboolean) -> i64 {
    if left <= 0 {
        return SECOND - (-left) % SECOND;
    }
    let rest = within_second(left);
    if blink != 0 && seconds(left) <= BLINK_SECONDS && rest > HALF_SECOND {
        rest - HALF_SECOND
    } else {
        rest
    }
}

#[no_mangle]
pub extern "C" fn countdown_format(left: i64, duration: i64) -> *mut c_char {
    strdup(format(left, duration).as_bytes())
}

/// # Safety
/// `tz` is a GTimeZone.
#[no_mangle]
pub unsafe extern "C" fn countdown_until(tz: *mut c_void, hour: c_int, minute: c_int, now: i64) -> i64 {
    let utc = g_date_time_new_from_unix_utc_usec(now);
    let local = g_date_time_to_timezone(utc, tz);
    let mut deadline = now + 24 * 3600 * SECOND;
    for day in 0..=2 {
        let base = g_date_time_add_days(local, day);
        let target = g_date_time_new(tz, g_date_time_get_year(base), g_date_time_get_month(base), g_date_time_get_day_of_month(base), hour, minute, 0.0);
        let at = if target.is_null() { now } else { g_date_time_to_unix_usec(target) };
        if !target.is_null() {
            g_date_time_unref(target);
        }
        g_date_time_unref(base);
        if at > now {
            deadline = at;
            break;
        }
    }
    g_date_time_unref(local);
    g_date_time_unref(utc);
    deadline
}

/// # Safety
/// `text` is NULL or a C string; `hour` and `minute` are valid.
#[no_mangle]
pub unsafe extern "C" fn countdown_parse_time(text: *const c_char, hour: *mut c_int, minute: *mut c_int) -> Gboolean {
    match cstr(text).and_then(parse_time) {
        Some((h, m)) => {
            *hour = h;
            *minute = m;
            1
        }
        None => 0,
    }
}
