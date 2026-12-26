//! Org-mode timestamps: parsing, formatting, field arithmetic, repeaters
//! and the date prompt (org/org_time.rs)

#![forbid(unsafe_code)]

use crate::glib::{self};
use gtk4::glib::translate::IntoGlib;
use gtk4::glib::{Date, DateMonth};

/// The current time a timestamp is made from
pub type Now = gtk4::glib::DateTime;

// OrgTsField
/// A field of a timestamp
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StampField {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Repeat,
}

const DAY_NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// OrgTimestamp
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OrgTimestamp {
    pub active: bool,
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub has_time: bool,
    pub hour: i32,
    pub minute: i32,
    pub has_end: bool,
    pub end_hour: i32,
    pub end_minute: i32,
    pub repeat_kind: [u8; 3],
    pub repeat_n: i32,
    pub repeat_unit: u8,
    pub warn_kind: [u8; 3],
    pub warn_n: i32,
    pub warn_unit: u8,
    pub off_year: i32,
    pub off_month: i32,
    pub off_day: i32,
    pub off_dayname: i32,
    pub off_hour: i32,
    pub off_minute: i32,
    pub off_end_hour: i32,
    pub off_end_minute: i32,
    pub off_repeat: i32,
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

impl OrgTimestamp {
    /// The date of ts (the fields truncated to GDate's types), None when it is
    /// not valid
    fn date_of(&self) -> Option<Date> {
        let month = *MONTHS.get(usize::try_from(self.month).ok()?.checked_sub(1)?)?;
        Date::from_dmy(self.day as u8, month, self.year as u16).ok()
    }
}

fn store(d: &Date, ts: &mut OrgTimestamp) {
    ts.year = d.year() as i32;
    ts.month = d.month().into_glib();
    ts.day = d.day() as i32;
}

fn valid_dmy(day: i32, month: i32, year: i32) -> bool {
    (OrgTimestamp { year, month, day, ..Default::default() }).date_of().is_some()
}

impl OrgTimestamp {
    /// The weekday of ts from 0 (Monday), None for an invalid date
    fn weekday_of(&self) -> Option<i32> {
        Some(self.date_of()?.weekday().into_glib() - 1)
    }
}

/// The English day name of a date, "???" when it is invalid
pub fn org_day_name(year: i32, month: i32, day: i32) -> &'static [u8] {
    match (OrgTimestamp { year, month, day, ..Default::default() }).weekday_of() {
        Some(d) => DAY_NAMES[d as usize].as_bytes(),
        None => b"???",
    }
}

/// Read exactly n digits at s[*i] (*i moved past those read, also on failure)
fn read_digits(s: &[u8], len: usize, i: &mut usize, n: usize, out: &mut i32) -> bool {
    let mut v: i32 = 0;
    for _ in 0..n {
        if *i >= len || !s[*i].is_ascii_digit() {
            return false;
        }
        v = v.wrapping_mul(10).wrapping_add((s[*i] - b'0') as i32);
        *i += 1;
    }
    *out = v;
    true
}

/// Read a 1 or 2 digit hour then ":MM"
fn read_time(s: &[u8], len: usize, i: &mut usize, h: &mut i32, m: &mut i32) -> bool {
    let mut j = *i;
    let (mut v, mut nd) = (0, 0);
    while j < len && s[j].is_ascii_digit() && nd < 2 {
        v = v * 10 + (s[j] - b'0') as i32;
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
fn read_number(s: &[u8], end: usize, k: &mut usize) -> (i32, usize) {
    let (mut n, mut nd): (i32, usize) = (0, 0);
    while *k < end && s[*k].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add((s[*k] - b'0') as i32);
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

/// Parse a whole timestamp ("<2026-10-28 Wed 10:00 +1w>"); on failure ts
/// keeps what was read before the error
pub fn org_timestamp_parse(s: &[u8], ts: &mut OrgTimestamp) -> bool {
    *ts = cleared();
    let len = s.len();
    if len < 12 {
        return false;
    }
    match s[0] {
        b'<' if s[len - 1] == b'>' => ts.active = true,
        b'[' if s[len - 1] == b']' => ts.active = false,
        _ => return false,
    }
    let end = len - 1;
    let mut i = 1;
    ts.off_year = i as i32;
    if !read_digits(s, end, &mut i, 4, &mut ts.year) || i >= end || s[i] != b'-' {
        return false;
    }
    i += 1;
    ts.off_month = i as i32;
    if !read_digits(s, end, &mut i, 2, &mut ts.month) || i >= end || s[i] != b'-' {
        return false;
    }
    i += 1;
    ts.off_day = i as i32;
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
            if ts.has_time {
                return false;
            }
            ts.has_time = true;
            ts.hour = h;
            ts.minute = m;
            ts.off_hour = tok as i32;
            ts.off_minute = i as i32 - 2;
            if i < end && s[i] == b'-' {
                let mut t2 = i + 1;
                if read_time(s, end, &mut t2, &mut h, &mut m) {
                    ts.has_end = true;
                    ts.end_hour = h;
                    ts.end_minute = m;
                    ts.off_end_hour = i as i32 + 1;
                    ts.off_end_minute = t2 as i32 - 2;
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
            ts.off_repeat = tok as i32;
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
                ts.off_dayname = i as i32;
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

impl OrgTimestamp {
    /// The text of ts, its day name recomputed
    pub fn format(&self) -> Vec<u8> {
        let day = org_day_name(self.year, self.month, self.day);
        let mut out = vec![if self.active { b'<' } else { b'[' }];
        out.extend(format!("{:04}-{:02}-{:02} ", self.year, self.month, self.day).bytes());
        out.extend_from_slice(day);
        if self.has_time {
            out.extend(format!(" {:02}:{:02}", self.hour, self.minute).bytes());
            if self.has_end {
                out.extend(format!("-{:02}:{:02}", self.end_hour, self.end_minute).bytes());
            }
        }
        for (kind, n, unit) in
            [(&self.repeat_kind, self.repeat_n, self.repeat_unit), (&self.warn_kind, self.warn_n, self.warn_unit)]
        {
            if kind[0] != 0 {
                out.push(b' ');
                out.extend_from_slice(glib::until_nul(kind));
                out.extend(n.to_string().bytes());
                out.push(unit);
            }
        }
        out.push(if self.active { b'>' } else { b']' });
        glib::until_nul(&out).to_vec()
    }
}

/// The timestamp of line (up to a NUL) around byte col: (start, end, ts)
pub fn org_timestamp_find(line: &[u8], col: i32) -> Option<(i32, i32, OrgTimestamp)> {
    let l = glib::until_nul(line);
    for i in 0..l.len() {
        let close = match l[i] {
            b'<' => b'>',
            b'[' => b']',
            _ => continue,
        };
        if i as i32 > col {
            break;
        }
        let Some(c) = l[i + 1..].iter().position(|&x| x == close) else { continue };
        let e = i + 1 + c + 1;
        if col > e as i32 {
            continue;
        }
        let mut tmp = cleared();
        if org_timestamp_parse(&l[i..e], &mut tmp) {
            return Some((i as i32, e as i32, tmp));
        }
    }
    None
}

impl OrgTimestamp {
    /// The field (OrgTsField) at byte rel of the timestamp's text
    pub fn field_at(&self, rel: i32) -> StampField {
        let after = |off: i32| off >= 0 && rel >= off;
        if after(self.off_repeat) {
            StampField::Repeat
        } else if after(self.off_end_minute) {
            StampField::Minute
        } else if after(self.off_end_hour) {
            StampField::Hour
        } else if after(self.off_minute) {
            StampField::Minute
        } else if after(self.off_hour) {
            StampField::Hour
        } else if rel >= self.off_day {
            StampField::Day
        } else if rel >= self.off_month {
            StampField::Month
        } else if rel >= self.off_year && rel < self.off_month {
            StampField::Year
        } else {
            StampField::Day
        }
    }

    fn add_days(&mut self, n: i32) {
        let Some(mut d) = self.date_of() else { return };
        let moved = if n >= 0 { d.add_days(n as u32) } else { d.subtract_days(n.unsigned_abs()) };
        if moved.is_ok() {
            store(&d, self);
        }
    }

    fn add_months(&mut self, n: i32) {
        let Some(mut d) = self.date_of() else { return };
        let moved = if n >= 0 { d.add_months(n as u32) } else { d.subtract_months(n.unsigned_abs()) };
        if moved.is_ok() {
            store(&d, self);
        }
    }

    /// Add minutes to the start time (and the end time), carrying into days
    fn add_minutes(&mut self, n: i32) {
        const DAY: i32 = 24 * 60;
        let mut total = (self.hour * 60 + self.minute).wrapping_add(n);
        let days = total.div_euclid(DAY);
        total = total.rem_euclid(DAY);
        if self.has_end {
            let e = (self.end_hour * 60 + self.end_minute).wrapping_add(n).rem_euclid(DAY);
            self.end_hour = e / 60;
            self.end_minute = e % 60;
        }
        self.hour = total / 60;
        self.minute = total % 60;
        if days != 0 {
            self.add_days(days);
        }
    }

    /// Add n to a field (OrgTsField) of ts
    pub fn add(&mut self, field: StampField, n: i32) {
        match field {
            StampField::Year => self.add_months(n.wrapping_mul(12)),
            StampField::Month => self.add_months(n),
            StampField::Day => self.add_days(n),
            StampField::Hour if self.has_time => self.add_minutes(n.wrapping_mul(60)),
            StampField::Minute if self.has_time => self.add_minutes(n),
            StampField::Hour | StampField::Minute => self.add_days(n),
            StampField::Repeat if self.repeat_kind[0] != 0 => self.repeat_n = self.repeat_n.wrapping_add(n).max(0),
            _ => {}
        }
    }

    /// The timestamp of now (with its time of day when with_time)
    pub fn set_now(&mut self, now: &Now, active: bool, with_time: bool) {
        *self = cleared();
        self.active = active;
        self.year = now.year();
        self.month = now.month();
        self.day = now.day_of_month();
        if with_time {
            self.has_time = true;
            self.hour = now.hour();
            self.minute = now.minute();
        }
    }

    /// Add the repeater interval once
    fn add_interval(&mut self, n: i32, unit: u8) {
        match unit {
            b'h' if self.has_time => self.add_minutes(n.wrapping_mul(60)),
            b'h' => self.add_days(n.wrapping_add(23) / 24),
            b'd' => self.add_days(n),
            b'w' => self.add_days(n.wrapping_mul(7)),
            b'm' => self.add_months(n),
            b'y' => self.add_months(n.wrapping_mul(12)),
            _ => {}
        }
    }

    /// Comparable key of a timestamp (minutes since year 0, roughly ordered)
    fn key(&self) -> i64 {
        let days = self.date_of().map_or(0, |d| d.julian()) as i64;
        days * 24 * 60 + if self.has_time { (self.hour * 60 + self.minute) as i64 } else { 0 }
    }

    /// Move ts by its repeater (from now for ".+" and "++"); false without one
    pub fn apply_repeater(&mut self, now: &Now) -> bool {
        if self.repeat_kind[0] == 0 || self.repeat_n <= 0 {
            return false;
        }
        let mut cur = cleared();
        cur.set_now(now, self.active, true);
        let (n, unit) = (self.repeat_n, self.repeat_unit);
        match glib::until_nul(&self.repeat_kind) {
            b".+" => {
                // From today, keeping the time of day
                self.year = cur.year;
                self.month = cur.month;
                self.day = cur.day;
                self.add_interval(n, unit);
            }
            b"++" => {
                let mut guard = 0;
                loop {
                    self.add_interval(n, unit);
                    guard += 1;
                    if self.key() > cur.key() || guard >= 100000 {
                        break;
                    }
                }
            }
            _ => self.add_interval(n, unit),
        }
        true
    }

    /// Minutes from a to b
    pub fn minutes_between(&self, b: &OrgTimestamp) -> i64 {
        b.key() - self.key()
    }
}

/// The date prompt; false when the input is not read
fn read(s: &[u8], now: &Now, ts: &mut OrgTimestamp, active: bool) -> bool {
    let len = s.len();
    if len == 0 || s == b"today" || s == b"." {
        return true;
    }
    if s == b"now" {
        ts.set_now(now, active, true);
        return true;
    }
    if s == b"tomorrow" {
        ts.add_days(1);
        return true;
    }
    if s == b"yesterday" {
        ts.add_days(-1);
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
        ts.add_interval(n.wrapping_mul(sign), unit);
        return true;
    }
    // Day name: next such day (today excluded)
    for (d, name) in DAY_NAMES.iter().enumerate() {
        let low = name.as_bytes().to_ascii_lowercase();
        if s.starts_with(&low) && len <= 9 && s[len - 1].is_ascii_alphabetic() {
            let today = ts.weekday_of().unwrap_or(0);
            let delta = (d as i32 - today + 7) % 7;
            ts.add_days(if delta == 0 { 7 } else { delta });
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
            ts.has_time = true;
            ts.hour = h;
            ts.minute = mi;
            if j < len && s[j] == b'-' {
                let mut k = j + 1;
                if read_time(s, len, &mut k, &mut h, &mut mi) {
                    ts.has_end = true;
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
    ts.set_now(now, active, false);
    let lower = glib::until_nul(input.unwrap_or_default()).to_ascii_lowercase();
    read(glib::strip(&lower), now, ts, active)
}
