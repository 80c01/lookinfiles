//! Org-mode timestamps: parsing, formatting, field arithmetic, repeaters
//! and the date prompt (org/org_time.rs)

#![forbid(unsafe_code)]

use crate::glib::{self, Gboolean};
use gtk4::glib::translate::IntoGlib;
use gtk4::glib::{Date, DateMonth};
use std::ffi::c_int;

/// The current time a timestamp is made from
pub type Now = gtk4::glib::DateTime;

/// OrgTsField
pub const ORG_TS_FIELD_DAY: c_int = 2;
pub const ORG_TS_FIELD_MINUTE: c_int = 4;

// OrgTsField
const FIELD_YEAR: c_int = 0;
const FIELD_MONTH: c_int = 1;
const FIELD_DAY: c_int = 2;
const FIELD_HOUR: c_int = 3;
const FIELD_MINUTE: c_int = 4;
const FIELD_REPEAT: c_int = 5;

const DAY_NAMES: [&std::ffi::CStr; 7] = [c"Mon", c"Tue", c"Wed", c"Thu", c"Fri", c"Sat", c"Sun"];

/// OrgTimestamp
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OrgTimestamp {
    pub active: Gboolean,
    pub year: c_int,
    pub month: c_int,
    pub day: c_int,
    pub has_time: Gboolean,
    pub hour: c_int,
    pub minute: c_int,
    pub has_end: Gboolean,
    pub end_hour: c_int,
    pub end_minute: c_int,
    pub repeat_kind: [u8; 3],
    pub repeat_n: c_int,
    pub repeat_unit: u8,
    pub warn_kind: [u8; 3],
    pub warn_n: c_int,
    pub warn_unit: u8,
    pub off_year: c_int,
    pub off_month: c_int,
    pub off_day: c_int,
    pub off_dayname: c_int,
    pub off_hour: c_int,
    pub off_minute: c_int,
    pub off_end_hour: c_int,
    pub off_end_minute: c_int,
    pub off_repeat: c_int,
}

const MONTHS: [DateMonth; 12] = [
    DateMonth::January,
    DateMonth::February,
    DateMonth::March,
    DateMonth::April,
    DateMonth::May,
    DateMonth::June,
    DateMonth::July,
    DateMonth::August,
    DateMonth::September,
    DateMonth::October,
    DateMonth::November,
    DateMonth::December,
];

/// The date of ts (the fields truncated to GDate's types), None when it is
/// not valid
fn date_of(ts: &OrgTimestamp) -> Option<Date> {
    let month = *MONTHS.get(usize::try_from(ts.month).ok()?.checked_sub(1)?)?;
    Date::from_dmy(ts.day as u8, month, ts.year as u16).ok()
}

fn store(d: &Date, ts: &mut OrgTimestamp) {
    ts.year = d.year() as c_int;
    ts.month = d.month().into_glib();
    ts.day = d.day() as c_int;
}

fn valid_dmy(day: c_int, month: c_int, year: c_int) -> bool {
    date_of(&OrgTimestamp { year, month, day, ..Default::default() }).is_some()
}

/// The weekday of ts from 0 (Monday), None for an invalid date
fn weekday_of(ts: &OrgTimestamp) -> Option<c_int> {
    Some(date_of(ts)?.weekday().into_glib() - 1)
}

/// The English day name of a date, "???" when it is invalid
pub fn org_day_name(year: c_int, month: c_int, day: c_int) -> &'static [u8] {
    match weekday_of(&OrgTimestamp { year, month, day, ..Default::default() }) {
        Some(d) => DAY_NAMES[d as usize].to_bytes(),
        None => b"???",
    }
}

/// Read exactly n digits at s[*i] (*i moved past those read, also on failure)
fn read_digits(s: &[u8], len: usize, i: &mut usize, n: usize, out: &mut c_int) -> bool {
    let mut v: c_int = 0;
    for _ in 0..n {
        if *i >= len || !s[*i].is_ascii_digit() {
            return false;
        }
        v = v.wrapping_mul(10).wrapping_add((s[*i] - b'0') as c_int);
        *i += 1;
    }
    *out = v;
    true
}

/// Read a 1 or 2 digit hour then ":MM"
fn read_time(s: &[u8], len: usize, i: &mut usize, h: &mut c_int, m: &mut c_int) -> bool {
    let mut j = *i;
    let (mut v, mut nd) = (0, 0);
    while j < len && s[j].is_ascii_digit() && nd < 2 {
        v = v * 10 + (s[j] - b'0') as c_int;
        j += 1;
        nd += 1;
    }
    if nd == 0 || j >= len || s[j] != b':' {
        return false;
    }
    j += 1;
    let mut mm = 0;
    if !read_digits(s, len, &mut j, 2, &mut mm) || v > 24 || mm > 59 {
        return false;
    }
    *h = v;
    *m = mm;
    *i = j;
    true
}

fn is_unit(c: u8) -> bool {
    matches!(c, b'h' | b'd' | b'w' | b'm' | b'y')
}

/// A number of digits at s[*k..end] (wrapping as the int of C) and how many
fn read_number(s: &[u8], end: usize, k: &mut usize) -> (c_int, usize) {
    let (mut n, mut nd): (c_int, usize) = (0, 0);
    while *k < end && s[*k].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add((s[*k] - b'0') as c_int);
        *k += 1;
        nd += 1;
    }
    (n, nd)
}

fn cleared() -> OrgTimestamp {
    OrgTimestamp {
        off_year: -1,
        off_month: -1,
        off_day: -1,
        off_dayname: -1,
        off_hour: -1,
        off_minute: -1,
        off_end_hour: -1,
        off_end_minute: -1,
        off_repeat: -1,
        ..Default::default()
    }
}

fn parse(s: &[u8], ts: &mut OrgTimestamp) -> bool {
    *ts = cleared();
    let len = s.len();
    if len < 12 {
        return false;
    }
    match s[0] {
        b'<' if s[len - 1] == b'>' => ts.active = 1,
        b'[' if s[len - 1] == b']' => ts.active = 0,
        _ => return false,
    }
    let end = len - 1;
    let mut i = 1;
    ts.off_year = i as c_int;
    if !read_digits(s, end, &mut i, 4, &mut ts.year) || i >= end || s[i] != b'-' {
        return false;
    }
    i += 1;
    ts.off_month = i as c_int;
    if !read_digits(s, end, &mut i, 2, &mut ts.month) || i >= end || s[i] != b'-' {
        return false;
    }
    i += 1;
    ts.off_day = i as c_int;
    if !read_digits(s, end, &mut i, 2, &mut ts.day) || !valid_dmy(ts.day, ts.month, ts.year) {
        return false;
    }
    while i < end {
        let c = s[i];
        if c == b' ' {
            i += 1;
            continue;
        }
        let tok = i;
        let (mut h, mut m) = (0, 0);
        if c.is_ascii_digit() && read_time(s, end, &mut i, &mut h, &mut m) {
            if ts.has_time != 0 {
                return false;
            }
            ts.has_time = 1;
            ts.hour = h;
            ts.minute = m;
            ts.off_hour = tok as c_int;
            ts.off_minute = i as c_int - 2;
            if i < end && s[i] == b'-' {
                let mut t2 = i + 1;
                if read_time(s, end, &mut t2, &mut h, &mut m) {
                    ts.has_end = 1;
                    ts.end_hour = h;
                    ts.end_minute = m;
                    ts.off_end_hour = i as c_int + 1;
                    ts.off_end_minute = t2 as c_int - 2;
                    i = t2;
                }
            }
        } else if c == b'+' || (c == b'.' && i + 1 < end && s[i + 1] == b'+') {
            let mut k = i;
            let kind: [u8; 3] = if c == b'.' {
                k += 2;
                *b".+\0"
            } else if k + 1 < end && s[k + 1] == b'+' {
                k += 2;
                *b"++\0"
            } else {
                k += 1;
                *b"+\0\0"
            };
            let (n, nd) = read_number(s, end, &mut k);
            if nd == 0 || k >= end || !is_unit(s[k]) {
                return false;
            }
            ts.repeat_kind = kind;
            ts.repeat_n = n;
            ts.repeat_unit = s[k];
            ts.off_repeat = tok as c_int;
            i = k + 1;
        } else if c == b'-' {
            let mut k = i + 1;
            let mut kind = *b"-\0\0";
            if k < end && s[k] == b'-' {
                kind[1] = b'-';
                k += 1;
            }
            let (n, nd) = read_number(s, end, &mut k);
            if nd == 0 || k >= end || !is_unit(s[k]) {
                return false;
            }
            ts.warn_kind = kind;
            ts.warn_n = n;
            ts.warn_unit = s[k];
            i = k + 1;
        } else if c.is_ascii_alphabetic() || c >= 0x80 {
            // Day name (any language): skipped, recomputed when formatting
            if ts.off_dayname < 0 {
                ts.off_dayname = i as c_int;
            }
            while i < end && s[i] != b' ' && s[i] != b'>' && s[i] != b']' {
                i += 1;
            }
        } else {
            return false;
        }
    }
    true
}

/// Parse a whole timestamp ("<2026-10-28 Wed 10:00 +1w>"); on failure ts
/// keeps what was read before the error
pub fn org_timestamp_parse(s: &[u8], ts: &mut OrgTimestamp) -> bool {
    parse(s, ts)
}

/// The kind of a repeater or warning ("" when none)
fn kind_str(k: &[u8; 3]) -> &[u8] {
    glib::until_nul(k)
}

/// The text of ts, its day name recomputed
pub fn org_timestamp_format(ts: &OrgTimestamp) -> Vec<u8> {
    let day = org_day_name(ts.year, ts.month, ts.day);
    let mut out = vec![if ts.active != 0 { b'<' } else { b'[' }];
    out.extend(format!("{:04}-{:02}-{:02} ", ts.year, ts.month, ts.day).bytes());
    out.extend_from_slice(day);
    if ts.has_time != 0 {
        out.extend(format!(" {:02}:{:02}", ts.hour, ts.minute).bytes());
        if ts.has_end != 0 {
            out.extend(format!("-{:02}:{:02}", ts.end_hour, ts.end_minute).bytes());
        }
    }
    for (kind, n, unit) in [(&ts.repeat_kind, ts.repeat_n, ts.repeat_unit), (&ts.warn_kind, ts.warn_n, ts.warn_unit)] {
        if kind[0] != 0 {
            out.push(b' ');
            out.extend_from_slice(kind_str(kind));
            out.extend(n.to_string().bytes());
            out.push(unit);
        }
    }
    out.push(if ts.active != 0 { b'>' } else { b']' });
    glib::until_nul(&out).to_vec()
}

/// The timestamp of line (up to a NUL) around byte col: (start, end, ts)
pub fn org_timestamp_find(line: &[u8], col: c_int) -> Option<(c_int, c_int, OrgTimestamp)> {
    let l = glib::until_nul(line);
    for i in 0..l.len() {
        let close = match l[i] {
            b'<' => b'>',
            b'[' => b']',
            _ => continue,
        };
        if i as c_int > col {
            break;
        }
        let Some(c) = l[i + 1..].iter().position(|&x| x == close) else { continue };
        let e = i + 1 + c + 1;
        if col > e as c_int {
            continue;
        }
        let mut tmp = cleared();
        if parse(&l[i..e], &mut tmp) {
            return Some((i as c_int, e as c_int, tmp));
        }
    }
    None
}

/// The field (OrgTsField) at byte rel of the timestamp's text
pub fn org_timestamp_field_at(ts: &OrgTimestamp, rel: c_int) -> c_int {
    let after = |off: c_int| off >= 0 && rel >= off;
    if after(ts.off_repeat) {
        FIELD_REPEAT
    } else if after(ts.off_end_minute) {
        FIELD_MINUTE
    } else if after(ts.off_end_hour) {
        FIELD_HOUR
    } else if after(ts.off_minute) {
        FIELD_MINUTE
    } else if after(ts.off_hour) {
        FIELD_HOUR
    } else if rel >= ts.off_day {
        FIELD_DAY
    } else if rel >= ts.off_month {
        FIELD_MONTH
    } else if rel >= ts.off_year && rel < ts.off_month {
        FIELD_YEAR
    } else {
        FIELD_DAY
    }
}

fn add_days(ts: &mut OrgTimestamp, n: c_int) {
    let Some(mut d) = date_of(ts) else { return };
    let moved = if n >= 0 { d.add_days(n as u32) } else { d.subtract_days(n.unsigned_abs()) };
    if moved.is_ok() {
        store(&d, ts);
    }
}

fn add_months(ts: &mut OrgTimestamp, n: c_int) {
    let Some(mut d) = date_of(ts) else { return };
    let moved = if n >= 0 { d.add_months(n as u32) } else { d.subtract_months(n.unsigned_abs()) };
    if moved.is_ok() {
        store(&d, ts);
    }
}

/// Add minutes to the start time (and the end time), carrying into days
fn add_minutes(ts: &mut OrgTimestamp, n: c_int) {
    const DAY: c_int = 24 * 60;
    let mut total = (ts.hour * 60 + ts.minute).wrapping_add(n);
    let days = total.div_euclid(DAY);
    total = total.rem_euclid(DAY);
    if ts.has_end != 0 {
        let e = (ts.end_hour * 60 + ts.end_minute).wrapping_add(n).rem_euclid(DAY);
        ts.end_hour = e / 60;
        ts.end_minute = e % 60;
    }
    ts.hour = total / 60;
    ts.minute = total % 60;
    if days != 0 {
        add_days(ts, days);
    }
}

/// Add n to a field (OrgTsField) of ts
pub fn org_timestamp_add(ts: &mut OrgTimestamp, field: c_int, n: c_int) {
    match field {
        FIELD_YEAR => add_months(ts, n.wrapping_mul(12)),
        FIELD_MONTH => add_months(ts, n),
        FIELD_DAY => add_days(ts, n),
        FIELD_HOUR if ts.has_time != 0 => add_minutes(ts, n.wrapping_mul(60)),
        FIELD_MINUTE if ts.has_time != 0 => add_minutes(ts, n),
        FIELD_HOUR | FIELD_MINUTE => add_days(ts, n),
        FIELD_REPEAT if ts.repeat_kind[0] != 0 => ts.repeat_n = ts.repeat_n.wrapping_add(n).max(0),
        _ => {}
    }
}

/// The timestamp of now (with its time of day when with_time)
pub fn org_timestamp_from_datetime(ts: &mut OrgTimestamp, now: &Now, active: Gboolean, with_time: Gboolean) {
    *ts = cleared();
    ts.active = active;
    ts.year = now.year();
    ts.month = now.month();
    ts.day = now.day_of_month();
    if with_time != 0 {
        ts.has_time = 1;
        ts.hour = now.hour();
        ts.minute = now.minute();
    }
}

/// Add the repeater interval once
fn add_interval(ts: &mut OrgTimestamp, n: c_int, unit: u8) {
    match unit {
        b'h' if ts.has_time != 0 => add_minutes(ts, n.wrapping_mul(60)),
        b'h' => add_days(ts, n.wrapping_add(23) / 24),
        b'd' => add_days(ts, n),
        b'w' => add_days(ts, n.wrapping_mul(7)),
        b'm' => add_months(ts, n),
        b'y' => add_months(ts, n.wrapping_mul(12)),
        _ => {}
    }
}

/// Comparable key of a timestamp (minutes since year 0, roughly ordered)
fn ts_key(ts: &OrgTimestamp) -> i64 {
    let days = date_of(ts).map_or(0, |d| d.julian()) as i64;
    days * 24 * 60 + if ts.has_time != 0 { (ts.hour * 60 + ts.minute) as i64 } else { 0 }
}

/// Move ts by its repeater (from now for ".+" and "++"); false without one
pub fn org_timestamp_apply_repeater(t: &mut OrgTimestamp, now: &Now) -> bool {
    if t.repeat_kind[0] == 0 || t.repeat_n <= 0 {
        return false;
    }
    let mut cur = cleared();
    org_timestamp_from_datetime(&mut cur, now, t.active, 1);
    let (n, unit) = (t.repeat_n, t.repeat_unit);
    match kind_str(&t.repeat_kind) {
        b".+" => {
            // From today, keeping the time of day
            t.year = cur.year;
            t.month = cur.month;
            t.day = cur.day;
            add_interval(t, n, unit);
        }
        b"++" => {
            let mut guard = 0;
            loop {
                add_interval(t, n, unit);
                guard += 1;
                if ts_key(t) > ts_key(&cur) || guard >= 100000 {
                    break;
                }
            }
        }
        _ => add_interval(t, n, unit),
    }
    true
}

/// Minutes from a to b
pub fn org_timestamp_minutes_between(a: &OrgTimestamp, b: &OrgTimestamp) -> i64 {
    ts_key(b) - ts_key(a)
}

/// The date prompt; false when the input is not read
fn read(s: &[u8], now: &Now, ts: &mut OrgTimestamp, active: Gboolean) -> bool {
    let len = s.len();
    if len == 0 || s == b"today" || s == b"." {
        return true;
    }
    if s == b"now" {
        org_timestamp_from_datetime(ts, now, active, 1);
        return true;
    }
    if s == b"tomorrow" {
        add_days(ts, 1);
        return true;
    }
    if s == b"yesterday" {
        add_days(ts, -1);
        return true;
    }
    // Relative: +3, -2, +2w, ++1m
    if s[0] == b'+' || s[0] == b'-' {
        let sign = if s[0] == b'-' { -1 } else { 1 };
        let mut i = 1;
        if i < len && (s[i] == b'+' || s[i] == b'-') {
            i += 1;
        }
        let (mut n, nd) = read_number(s, len, &mut i);
        if nd == 0 {
            n = 1;
        }
        let unit = if i < len { s[i] } else { b'd' };
        if !is_unit(unit) || (i < len && i + 1 != len) {
            return false;
        }
        add_interval(ts, n.wrapping_mul(sign), unit);
        return true;
    }
    // Day name: next such day (today excluded)
    for (d, name) in DAY_NAMES.iter().enumerate() {
        let low = name.to_bytes().to_ascii_lowercase();
        if s.starts_with(&low) && len <= 9 && s[len - 1].is_ascii_alphabetic() {
            let today = weekday_of(ts).unwrap_or(0);
            let delta = (d as c_int - today + 7) % 7;
            add_days(ts, if delta == 0 { 7 } else { delta });
            return true;
        }
    }
    let mut i = 0;
    // Date: YYYY-MM-DD or MM-DD, then optional HH:MM
    if len >= 4 && s[0].is_ascii_digit() {
        let (mut y, mut m, mut d) = (ts.year, 0, 0);
        let mut j = 0;
        if len >= 10 && s[4] == b'-' && read_digits(s, len, &mut j, 4, &mut y) {
            j += 1;
        } else {
            j = 0;
        }
        let mark = j;
        if read_digits(s, len, &mut j, 2, &mut m) && j < len && s[j] == b'-' {
            j += 1;
            if !read_digits(s, len, &mut j, 2, &mut d) || !valid_dmy(d, m, y) {
                return false;
            }
            ts.year = y;
            ts.month = m;
            ts.day = d;
            i = j;
        } else {
            i = mark;
        }
    }
    while i < len && s[i] == b' ' {
        i += 1;
    }
    if i < len {
        let (mut h, mut mi) = (0, 0);
        let mut j = i;
        if read_time(s, len, &mut j, &mut h, &mut mi) {
            ts.has_time = 1;
            ts.hour = h;
            ts.minute = mi;
            if j < len && s[j] == b'-' {
                let mut k = j + 1;
                if read_time(s, len, &mut k, &mut h, &mut mi) {
                    ts.has_end = 1;
                    ts.end_hour = h;
                    ts.end_minute = mi;
                    j = k;
                }
            }
            i = j;
        }
        while i < len && s[i] == b' ' {
            i += 1;
        }
        if i < len {
            return false;
        }
    }
    true
}

/// The date prompt: input (up to a NUL; None as "") read from now into ts,
/// keeping its active flag; false when it is not read
pub fn org_timestamp_read(input: Option<&[u8]>, now: &Now, ts: &mut OrgTimestamp) -> bool {
    let active = ts.active;
    org_timestamp_from_datetime(ts, now, active, 0);
    let lower = glib::until_nul(input.unwrap_or_default()).to_ascii_lowercase();
    read(glib::strip(&lower), now, ts, active)
}
