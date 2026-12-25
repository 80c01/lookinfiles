//! A countdown that restarts, stops or counts on below 0 on expiry
//! (core/countdown.rs)

#![forbid(unsafe_code)]

use gtk4::glib::{DateTime, TimeZone};
use std::ffi::c_int;

pub const SECOND: i64 = 1_000_000;
const HALF_SECOND: i64 = SECOND / 2;
const WARNING_SECONDS: i64 = 60;
const BLINK_SECONDS: i64 = 10;

/// What a timer does at its end
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimerExpiry {
    #[default]
    Restart,
    /// It stays at 0:00
    Stop,
    /// It counts on below 0:00
    CountOn,
}

/// A countdown (times in microseconds)
#[derive(Clone, Copy, Debug, Default)]
pub struct Countdown {
    pub duration: i64,
    pub deadline: i64,
    pub left: i64,
    pub paused: bool,
    pub cycle: u32,
    pub expiry: TimerExpiry,
}

impl Countdown {
    pub fn start(&mut self, duration: i64, now: i64) {
        self.duration = duration.max(SECOND);
        self.deadline = now + self.duration;
        self.left = self.duration;
        self.paused = false;
        self.cycle = 1;
        self.expiry = TimerExpiry::Restart;
    }

    pub fn left(&mut self, now: i64) -> i64 {
        if self.paused {
            return self.left;
        }
        if now >= self.deadline {
            if self.expiry == TimerExpiry::Stop {
                return 0;
            }
            if self.expiry == TimerExpiry::CountOn {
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

    pub fn set_expiry(&mut self, expiry: TimerExpiry, now: i64) {
        let at_zero = self.left(now) <= 0;
        if expiry == TimerExpiry::Restart && at_zero {
            self.deadline = now + self.duration;
            self.left = self.duration;
            self.cycle += (self.cycle < u32::MAX) as u32;
        } else if expiry == TimerExpiry::Stop && at_zero {
            self.left = 0; // paused in overtime
        }
        self.expiry = expiry;
    }

    /// Stopped at 0 (TimerExpiry::Stop)
    pub fn expired(&mut self, now: i64) -> bool {
        self.expiry == TimerExpiry::Stop && self.left(now) <= 0
    }

    /// Counting on below 0 (TimerExpiry::CountOn)
    pub fn overtime(&mut self, now: i64) -> bool {
        self.expiry == TimerExpiry::CountOn && self.left(now) <= 0
    }

    pub fn pause(&mut self, now: i64) {
        if !self.paused {
            self.left = self.left(now);
            self.paused = true;
        }
    }

    pub fn resume(&mut self, now: i64) {
        if self.paused {
            self.deadline = now + self.left;
            self.paused = false;
        }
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

/// Whether the countdown shows inverted colours: at 0 and below, in the
/// last minute (blinking twice a second in the last ten seconds)
pub fn inverted(left: i64, blink: bool) -> bool {
    let secs = seconds(left);
    if secs <= 0 {
        true
    } else if secs > WARNING_SECONDS {
        false
    } else if !blink || secs > BLINK_SECONDS {
        true
    } else {
        within_second(left) > HALF_SECOND
    }
}

/// The time until the text or the colours of the countdown change
pub fn next_change(left: i64, blink: bool) -> i64 {
    if left <= 0 {
        return SECOND - (-left) % SECOND;
    }
    let rest = within_second(left);
    if blink && seconds(left) <= BLINK_SECONDS && rest > HALF_SECOND {
        rest - HALF_SECOND
    } else {
        rest
    }
}

/// The next hour:minute in the time zone tz after now (today, tomorrow
/// or the day after), now plus a day when none is found
pub fn until(tz: &TimeZone, hour: c_int, minute: c_int, now: i64) -> i64 {
    let fallback = now + 24 * 3600 * SECOND;
    let Ok(local) = DateTime::from_unix_utc(now.div_euclid(SECOND)).and_then(|utc| utc.to_timezone(tz)) else {
        return fallback;
    };
    for day in 0..=2 {
        let Ok(base) = local.add_days(day) else { continue };
        let target = DateTime::new(tz, base.year(), base.month(), base.day_of_month(), hour, minute, 0.0);
        let at = target.map_or(now, |t| t.to_unix() * SECOND);
        if at > now {
            return at;
        }
    }
    fallback
}
