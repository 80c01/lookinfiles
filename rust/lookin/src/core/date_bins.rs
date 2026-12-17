//! Calendar groups of dates for a histogram (src/core/date_bins.h)

use crate::glib::{self, DateTime};
use std::ffi::{c_char, c_int};

/// DateBinUnit
const DAY: c_int = 0;
const MONTH: c_int = 1;

fn is_leap(y: u32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(m: u32, y: u32) -> u32 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A day YYYYMMDD as GDate reads it from (GDateDay)(day % 100),
/// (GDateMonth)(day / 100 % 100), (GDateYear)(day / 10000): None when invalid
fn ymd(day: c_int) -> Option<(u32, u32, u32)> {
    let d = (day % 100) as u8 as u32;
    let m = day / 100 % 100;
    let y = (day / 10000) as u16 as u32;
    let valid = y >= 1 && (1..=12).contains(&m) && d >= 1 && d <= days_in_month(m as u32, y);
    valid.then_some((y, m as u32, d))
}

/// Days from 0001-01-01 (that day is 1), as g_date_get_julian()
fn julian(y: u32, m: u32, d: u32) -> u32 {
    let py = y - 1;
    let mut days = py * 365 + py / 4 - py / 100 + py / 400;
    for mm in 1..m {
        days += days_in_month(mm, y);
    }
    days + d
}

fn julian_of(day: c_int) -> u32 {
    ymd(day).map_or(1, |(y, m, d)| julian(y, m, d))
}

#[no_mangle]
pub extern "C" fn date_bins_day_of(t: i64) -> c_int {
    match DateTime::from_unix_local(t) {
        Some(dt) => {
            let (y, m, d) = dt.ymd();
            y * 10000 + m * 100 + d
        }
        None => 19700101,
    }
}

/// # Safety
/// `start` and `end` are valid.
#[no_mangle]
pub unsafe extern "C" fn date_bins_day_span(t: i64, start: *mut i64, end: *mut i64) -> c_int {
    let Some(dt) = DateTime::from_unix_local(t) else {
        *start = t;
        *end = t + 1;
        return 19700101;
    };
    let (y, m, d) = dt.ymd();
    let midnight = DateTime::new_local(y, m, d, 0, 0, 0.0);
    let next = midnight.as_ref().and_then(|mn| mn.add_days(1));
    *start = midnight.as_ref().map_or(t, |mn| mn.to_unix());
    *end = next.as_ref().map_or(t + 1, |n| n.to_unix());
    if *start > t || *end <= t {
        // a day without its midnight (a time change)
        *start = t;
        *end = t + 1;
    }
    y * 10000 + m * 100 + d
}

#[no_mangle]
pub extern "C" fn date_bins_span(a: c_int, b: c_int, unit: c_int) -> u32 {
    if b < a {
        return 0;
    }
    match unit {
        DAY => julian_of(b).wrapping_sub(julian_of(a)).wrapping_add(1),
        MONTH => ((b / 100 - a / 100) * 12 + (b % 100 - a % 100) + 1) as u32,
        _ => (b as i64 - a as i64 + 1) as u32,
    }
}

#[no_mangle]
pub extern "C" fn date_bins_unit(first: c_int, last: c_int, max: u32) -> c_int {
    if date_bins_span(first, last, DAY) <= max {
        DAY
    } else if date_bins_span(first / 100, last / 100, MONTH) <= max {
        MONTH
    } else {
        2
    }
}

#[no_mangle]
pub extern "C" fn date_bins_key(day: c_int, unit: c_int) -> c_int {
    match unit {
        DAY => day,
        MONTH => day / 100,
        _ => day / 10000,
    }
}

#[no_mangle]
pub extern "C" fn date_bins_next(key: c_int, unit: c_int) -> c_int {
    match unit {
        DAY => match ymd(key) {
            Some((y, m, d)) => {
                let (y, m, d) = if d < days_in_month(m, y) {
                    (y, m, d + 1)
                } else if m < 12 {
                    (y, m + 1, 1)
                } else {
                    (y + 1, 1, 1)
                };
                (y * 10000 + m * 100 + d) as c_int
            }
            None => key + 1,
        },
        MONTH => {
            if key % 100 >= 12 {
                (key / 100 + 1) * 100 + 1
            } else {
                key + 1
            }
        }
        _ => key + 1,
    }
}

/// # Safety
/// `first` and `last` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn date_bins_days(key: c_int, unit: c_int, first: *mut c_int, last: *mut c_int) {
    let (f, l) = match unit {
        DAY => (key, key),
        MONTH => {
            let (y, m) = (key / 100, key % 100);
            let (gy, gm) = (y as u16 as u32, m);
            let n = if gy >= 1 && (1..=12).contains(&gm) { days_in_month(gm as u32, gy) as c_int } else { 31 };
            (key * 100 + 1, key * 100 + n)
        }
        _ => (key * 10000 + 101, key * 10000 + 1231),
    };
    if !first.is_null() {
        *first = f;
    }
    if !last.is_null() {
        *last = l;
    }
}

fn label(key: c_int, unit: c_int) -> String {
    match unit {
        DAY => format!("{:02}-{:02}", key / 100 % 100, key % 100),
        MONTH => format!("{:04}-{:02}", key / 100, key % 100),
        _ => format!("{key}"),
    }
}

#[no_mangle]
pub extern "C" fn date_bins_label(key: c_int, unit: c_int) -> *mut c_char {
    glib::strdup(label(key, unit).as_bytes())
}

#[no_mangle]
pub extern "C" fn date_bins_name(key: c_int, unit: c_int) -> *mut c_char {
    let s = if unit == DAY { format!("{:04}-{:02}-{:02}", key / 10000, key / 100 % 100, key % 100) } else { label(key, unit) };
    glib::strdup(s.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn julian_matches_gdate() {
        assert_eq!(julian(1, 1, 1), 1);
        assert_eq!(julian(2000, 3, 1) - julian(2000, 2, 28), 2);
        assert_eq!(date_bins_span(20231231, 20240101, DAY), 2);
        assert_eq!(date_bins_next(20240228, DAY), 20240229);
        assert_eq!(date_bins_next(20231231, DAY), 20240101);
        assert_eq!(date_bins_next(20230230, DAY), 20230231); // invalid: key + 1
    }
}
