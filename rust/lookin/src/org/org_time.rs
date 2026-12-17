//! Org-mode timestamps: parsing, formatting, field arithmetic, repeaters
//! and the date prompt (src/org/org_time.h)

use crate::glib::{self, cstr, strdup, Gboolean, GDateTime};
use std::ffi::{c_char, c_int, c_uint, c_void};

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
    pub(crate) active: Gboolean,
    year: c_int,
    month: c_int,
    day: c_int,
    pub(crate) has_time: Gboolean,
    pub(crate) hour: c_int,
    pub(crate) minute: c_int,
    has_end: Gboolean,
    end_hour: c_int,
    end_minute: c_int,
    repeat_kind: [u8; 3],
    repeat_n: c_int,
    repeat_unit: u8,
    warn_kind: [u8; 3],
    warn_n: c_int,
    warn_unit: u8,
    off_year: c_int,
    off_month: c_int,
    off_day: c_int,
    off_dayname: c_int,
    off_hour: c_int,
    off_minute: c_int,
    off_end_hour: c_int,
    off_end_minute: c_int,
    off_repeat: c_int,
}

extern "C" {
    fn g_date_new() -> *mut c_void;
    fn g_date_free(d: *mut c_void);
    fn g_date_set_dmy(d: *mut c_void, day: u8, month: c_int, year: u16);
    fn g_date_valid_dmy(day: u8, month: c_int, year: u16) -> Gboolean;
    fn g_date_get_year(d: *const c_void) -> u16;
    fn g_date_get_month(d: *const c_void) -> c_int;
    fn g_date_get_day(d: *const c_void) -> u8;
    fn g_date_get_julian(d: *const c_void) -> u32;
    fn g_date_get_weekday(d: *const c_void) -> c_int;
    fn g_date_add_days(d: *mut c_void, n: c_uint);
    fn g_date_subtract_days(d: *mut c_void, n: c_uint);
    fn g_date_add_months(d: *mut c_void, n: c_uint);
    fn g_date_subtract_months(d: *mut c_void, n: c_uint);
    fn g_date_time_get_year(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_month(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_day_of_month(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_hour(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_minute(dt: *mut GDateTime) -> c_int;
}

/// A GDate of GLib, freed when dropped
struct Date(*mut c_void);

impl Date {
    /// The date of ts (GLib truncates the fields to its types)
    fn of(ts: &OrgTimestamp) -> Date {
        // SAFETY: a new GDate, set from plain values
        unsafe {
            let d = g_date_new();
            g_date_set_dmy(d, ts.day as u8, ts.month, ts.year as u16);
            Date(d)
        }
    }

    fn store(&self, ts: &mut OrgTimestamp) {
        // SAFETY: self.0 is a GDate
        unsafe {
            ts.year = g_date_get_year(self.0) as c_int;
            ts.month = g_date_get_month(self.0);
            ts.day = g_date_get_day(self.0) as c_int;
        }
    }
}

impl Drop for Date {
    fn drop(&mut self) {
        // SAFETY: a GDate of g_date_new()
        unsafe { g_date_free(self.0) }
    }
}

fn valid_dmy(day: c_int, month: c_int, year: c_int) -> bool {
    // SAFETY: plain values
    unsafe { g_date_valid_dmy(day as u8, month, year as u16) != 0 }
}

#[no_mangle]
pub extern "C" fn org_day_name(year: c_int, month: c_int, day: c_int) -> *const c_char {
    if !valid_dmy(day, month, year) {
        return c"???".as_ptr();
    }
    let d = Date::of(&OrgTimestamp { year, month, day, ..Default::default() });
    // SAFETY: a valid GDate: its weekday is 1..7
    DAY_NAMES[(unsafe { g_date_get_weekday(d.0) } - 1) as usize].as_ptr()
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
    OrgTimestamp { off_year: -1, off_month: -1, off_day: -1, off_dayname: -1, off_hour: -1, off_minute: -1, off_end_hour: -1, off_end_minute: -1, off_repeat: -1, ..Default::default() }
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

/// # Safety
/// `s` is NULL or len bytes; `ts` an OrgTimestamp.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_parse(s: *const u8, len: usize, ts: *mut OrgTimestamp) -> Gboolean {
    if s.is_null() {
        *ts = cleared();
        return 0;
    }
    parse(std::slice::from_raw_parts(s, len), &mut *ts) as Gboolean
}

/// The kind of a repeater or warning ("" when none)
fn kind_str(k: &[u8; 3]) -> &[u8] {
    glib::until_nul(k)
}

/// # Safety
/// `ts` points to an OrgTimestamp.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_format(ts: *const OrgTimestamp) -> *mut c_char {
    let ts = &*ts;
    let day = cstr(org_day_name(ts.year, ts.month, ts.day)).unwrap_or_default();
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
    strdup(glib::until_nul(&out))
}

/// # Safety
/// `line` is NULL or a C string; `start`, `end` and `ts` NULL or locations.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_find(line: *const c_char, col: c_int, start: *mut c_int, end: *mut c_int, ts: *mut OrgTimestamp) -> Gboolean {
    let Some(l) = cstr(line) else { return 0 };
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
            if !start.is_null() {
                *start = i as c_int;
            }
            if !end.is_null() {
                *end = e as c_int;
            }
            if !ts.is_null() {
                *ts = tmp;
            }
            return 1;
        }
    }
    0
}

/// # Safety
/// `ts` points to an OrgTimestamp.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_field_at(ts: *const OrgTimestamp, rel: c_int) -> c_int {
    let ts = &*ts;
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
    let d = Date::of(ts);
    // SAFETY: d is a GDate
    unsafe {
        if n >= 0 {
            g_date_add_days(d.0, n as c_uint);
        } else {
            g_date_subtract_days(d.0, n.wrapping_neg() as c_uint);
        }
    }
    d.store(ts);
}

fn add_months(ts: &mut OrgTimestamp, n: c_int) {
    let d = Date::of(ts);
    // SAFETY: d is a GDate
    unsafe {
        if n >= 0 {
            g_date_add_months(d.0, n as c_uint);
        } else {
            g_date_subtract_months(d.0, n.wrapping_neg() as c_uint);
        }
    }
    d.store(ts);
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

/// # Safety
/// `ts` points to an OrgTimestamp.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_add(ts: *mut OrgTimestamp, field: c_int, n: c_int) {
    let ts = &mut *ts;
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

/// # Safety
/// `ts` points to an OrgTimestamp; `now` is a GDateTime.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_from_datetime(ts: *mut OrgTimestamp, now: *mut GDateTime, active: Gboolean, with_time: Gboolean) {
    let ts = &mut *ts;
    *ts = cleared();
    ts.active = active;
    ts.year = g_date_time_get_year(now);
    ts.month = g_date_time_get_month(now);
    ts.day = g_date_time_get_day_of_month(now);
    if with_time != 0 {
        ts.has_time = 1;
        ts.hour = g_date_time_get_hour(now);
        ts.minute = g_date_time_get_minute(now);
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
    let d = Date::of(ts);
    // SAFETY: d is a GDate
    let days = unsafe { g_date_get_julian(d.0) } as i64;
    days * 24 * 60 + if ts.has_time != 0 { (ts.hour * 60 + ts.minute) as i64 } else { 0 }
}

/// # Safety
/// `ts` points to an OrgTimestamp; `now` is a GDateTime.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_apply_repeater(ts: *mut OrgTimestamp, now: *mut GDateTime) -> Gboolean {
    let t = &mut *ts;
    if t.repeat_kind[0] == 0 || t.repeat_n <= 0 {
        return 0;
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
    1
}

/// # Safety
/// `a` and `b` point to OrgTimestamps.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_minutes_between(a: *const OrgTimestamp, b: *const OrgTimestamp) -> i64 {
    ts_key(&*b) - ts_key(&*a)
}

/// The date prompt; false when the input is not read
unsafe fn read(s: &[u8], now: *mut GDateTime, ts: &mut OrgTimestamp, active: Gboolean) -> bool {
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
            let gd = Date::of(ts);
            let today = g_date_get_weekday(gd.0) - 1;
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

/// # Safety
/// `input` is NULL or a C string; `now` a GDateTime; `ts` an OrgTimestamp.
#[no_mangle]
pub unsafe extern "C" fn org_timestamp_read(input: *const c_char, now: *mut GDateTime, ts: *mut OrgTimestamp) -> Gboolean {
    let ts = &mut *ts;
    let active = ts.active;
    org_timestamp_from_datetime(ts, now, active, 0);
    let lower = cstr(input).unwrap_or_default().to_ascii_lowercase();
    read(glib::strip(&lower), now, ts, active) as Gboolean
}
