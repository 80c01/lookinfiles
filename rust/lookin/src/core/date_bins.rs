//! Calendar groups of dates for a histogram (core/date_bins.rs)

#![forbid(unsafe_code)]

use gtk4::glib::DateTime;
use std::ffi::c_int;

/// The unit of the bars of a histogram of dates
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DateUnit {
    Day,
    Month,
    Year,
}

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

pub fn date_bins_day_of(t: i64) -> c_int {
    match DateTime::from_unix_local(t) {
        Ok(dt) => {
            let (y, m, d) = dt.ymd();
            y * 10000 + m * 100 + d
        }
        Err(_) => 19700101,
    }
}

/// The day YYYYMMDD of t, with the span [start, end) of that day
pub fn date_bins_day_span(t: i64) -> (c_int, i64, i64) {
    let Ok(dt) = DateTime::from_unix_local(t) else {
        return (19700101, t, t + 1);
    };
    let (y, m, d) = dt.ymd();
    let midnight = DateTime::from_local(y, m, d, 0, 0, 0.0).ok();
    let next = midnight.as_ref().and_then(|mn| mn.add_days(1).ok());
    let mut start = midnight.as_ref().map_or(t, |mn| mn.to_unix());
    let mut end = next.as_ref().map_or(t + 1, |n| n.to_unix());
    if start > t || end <= t {
        // a day without its midnight (a time change)
        start = t;
        end = t + 1;
    }
    (y * 10000 + m * 100 + d, start, end)
}

pub fn date_bins_span(a: c_int, b: c_int, unit: DateUnit) -> u32 {
    if b < a {
        return 0;
    }
    match unit {
        DateUnit::Day => julian_of(b).wrapping_sub(julian_of(a)).wrapping_add(1),
        DateUnit::Month => ((b / 100 - a / 100) * 12 + (b % 100 - a % 100) + 1) as u32,
        _ => (b as i64 - a as i64 + 1) as u32,
    }
}

pub fn date_bins_unit(first: c_int, last: c_int, max: u32) -> DateUnit {
    if date_bins_span(first, last, DateUnit::Day) <= max {
        DateUnit::Day
    } else if date_bins_span(first / 100, last / 100, DateUnit::Month) <= max {
        DateUnit::Month
    } else {
        DateUnit::Year
    }
}

pub fn date_bins_key(day: c_int, unit: DateUnit) -> c_int {
    match unit {
        DateUnit::Day => day,
        DateUnit::Month => day / 100,
        _ => day / 10000,
    }
}

pub fn date_bins_next(key: c_int, unit: DateUnit) -> c_int {
    match unit {
        DateUnit::Day => match ymd(key) {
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
        DateUnit::Month => {
            if key % 100 >= 12 {
                (key / 100 + 1) * 100 + 1
            } else {
                key + 1
            }
        }
        _ => key + 1,
    }
}

/// The first and last days (YYYYMMDD) of the group key
pub fn date_bins_days(key: c_int, unit: DateUnit) -> (c_int, c_int) {
    match unit {
        DateUnit::Day => (key, key),
        DateUnit::Month => {
            let (y, m) = (key / 100, key % 100);
            let (gy, gm) = (y as u16 as u32, m);
            let n = if gy >= 1 && (1..=12).contains(&gm) { days_in_month(gm as u32, gy) as c_int } else { 31 };
            (key * 100 + 1, key * 100 + n)
        }
        _ => (key * 10000 + 101, key * 10000 + 1231),
    }
}

fn label(key: c_int, unit: DateUnit) -> String {
    match unit {
        DateUnit::Day => format!("{:02}-{:02}", key / 100 % 100, key % 100),
        DateUnit::Month => format!("{:04}-{:02}", key / 100, key % 100),
        _ => format!("{key}"),
    }
}

/// The short label of a group: "11-04", "2025-03", "2025"
pub fn date_bins_label(key: c_int, unit: DateUnit) -> String {
    label(key, unit)
}

/// The full name of a group: "2025-11-04", "2025-03", "2025"
pub fn date_bins_name(key: c_int, unit: DateUnit) -> String {
    if unit == DateUnit::Day {
        format!("{:04}-{:02}-{:02}", key / 10000, key / 100 % 100, key % 100)
    } else {
        label(key, unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn julian_matches_gdate() {
        assert_eq!(julian(1, 1, 1), 1);
        assert_eq!(julian(2000, 3, 1) - julian(2000, 2, 28), 2);
        assert_eq!(date_bins_span(20231231, 20240101, DateUnit::Day), 2);
        assert_eq!(date_bins_next(20240228, DateUnit::Day), 20240229);
        assert_eq!(date_bins_next(20231231, DateUnit::Day), 20240101);
        assert_eq!(date_bins_next(20230230, DateUnit::Day), 20230231); // invalid: key + 1
    }
}
