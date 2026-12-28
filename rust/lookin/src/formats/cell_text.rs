//! The values of a data file as the text of a cell (formats/cell_text.rs):
//! dates, times, decimals, numbers, strings and bytes, as Parquet, Avro,
//! Arrow and ORC store them

#![forbid(unsafe_code)]

use crate::glib;

/// Characters kept of a cell: the table cuts them shorter
pub const CELL_MAX_CHARS: usize = 200;
// Time units
pub const MILLIS: i32 = 0;
pub const MICROS: i32 = 1;
pub const NANOS: i32 = 2;

fn format_decimal(magnitude: u128, negative: bool, scale: i32) -> Vec<u8> {
    let digits = magnitude.to_string().into_bytes();
    let mut s: Vec<u8> = if negative { b"-".to_vec() } else { Vec::new() };
    if scale <= 0 {
        s.extend_from_slice(&digits);
        return s;
    }
    if scale as usize > CELL_MAX_CHARS {
        // No file has such a scale, but a damaged one: gigabytes of zeroes
        s.extend_from_slice(format!("{magnitude}e-{scale}").as_bytes());
        return s;
    }
    let (nd, scale) = (digits.len(), scale as usize);
    if nd <= scale {
        s.extend_from_slice(b"0.");
        s.resize(s.len() + (scale - nd), b'0');
        s.extend_from_slice(&digits);
    } else {
        s.extend_from_slice(&digits[..nd - scale]);
        s.push(b'.');
        s.extend_from_slice(&digits[nd - scale..]);
    }
    s
}

/// v with scale digits after the point
pub fn format_signed_decimal(v: i64, scale: i32) -> Vec<u8> {
    format_decimal(v.unsigned_abs().into(), v < 0, scale)
}

/// "0x00ff…"
pub fn format_hex(b: &[u8]) -> Vec<u8> {
    let mut s = String::from("0x");
    for x in &b[..b.len().min(32)] {
        s.push_str(&format!("{x:02x}"));
    }
    if b.len() > 32 {
        s.push('…');
    }
    s.into_bytes()
}

/// Units per second of a time unit
fn unit_scale(unit: i32) -> i64 {
    match unit {
        MILLIS => 1000,
        MICROS => 1_000_000,
        _ => 1_000_000_000,
    }
}

/// ".250", ".000250"... (nothing for 0)
fn append_fraction(s: &mut Vec<u8>, frac: i64, unit: i32) {
    if frac == 0 {
        return;
    }
    let digits = match unit {
        MILLIS => 3,
        MICROS => 6,
        _ => 9,
    };
    s.extend_from_slice(format!(".{frac:0digits$}").as_bytes());
}

/// g_date_time_format() of a UTC time, None out of GDateTime's range
fn utc_format(secs: i64, format: &str) -> Option<Vec<u8>> {
    let dt = gtk4::glib::DateTime::from_unix_utc(secs).ok()?;
    Some(dt.format(format).ok()?.as_bytes().to_vec())
}

/// "2025-06-01 08:00:00.250": v units since 1970, in UTC
pub fn format_timestamp(v: i64, unit: i32) -> Vec<u8> {
    let scale = unit_scale(unit);
    let (mut secs, mut frac) = (v / scale, v % scale);
    if frac < 0 {
        frac += scale;
        secs -= 1;
    }
    match utc_format(secs, "%Y-%m-%d %H:%M:%S") {
        Some(mut s) => {
            append_fraction(&mut s, frac, unit);
            s
        }
        None => v.to_string().into_bytes(),
    }
}

/// "08:00:00.250": v units since midnight
pub fn format_time(v: i64, unit: i32) -> Vec<u8> {
    let scale = unit_scale(unit);
    if v < 0 {
        return v.to_string().into_bytes();
    }
    let secs = v / scale;
    let mut s =
        format!("{:02}:{:02}:{:02}", (secs / 3600) as i32, (secs / 60 % 60) as i32, (secs % 60) as i32).into_bytes();
    append_fraction(&mut s, v % scale, unit);
    s
}

/// "2025-06-01": days since 1970
pub fn format_date(days: i64) -> Vec<u8> {
    utc_format(days.wrapping_mul(86400), "%Y-%m-%d").unwrap_or_else(|| days.to_string().into_bytes())
}

fn shortest(d: f64, from: i32, to: i32, same: impl Fn(&str) -> bool) -> Vec<u8> {
    let mut buf = String::new();
    for digits in from..=to {
        let format = format!("%.{digits}g");
        buf = glib::ascii_formatd(&format, d);
        if same(&buf) {
            break;
        }
    }
    buf.into_bytes()
}

/// The shortest text that reads back as d
pub fn format_double(d: f64) -> Vec<u8> {
    if d.is_nan() {
        return b"NaN".to_vec();
    }
    if d.is_infinite() {
        return if d > 0.0 { b"inf".to_vec() } else { b"-inf".to_vec() };
    }
    // The shortest form that reads back as the same number
    shortest(d, 15, 17, |s| glib::ascii_strtod(s.as_bytes()).0 == d)
}

/// The shortest text that reads back as f
pub fn format_float(f: f32) -> Vec<u8> {
    if f.is_nan() {
        return b"NaN".to_vec();
    }
    if f.is_infinite() {
        return if f > 0.0 { b"inf".to_vec() } else { b"-inf".to_vec() };
    }
    shortest(f as f64, 6, 9, |s| glib::ascii_strtod(s.as_bytes()).0 as f32 == f)
}

/// A number of 16 bits
pub fn half_to_float(h: u16) -> f32 {
    let exp = ((h >> 10) & 0x1F) as i32;
    let mant = (h & 0x3FF) as i32;
    let v = if exp == 0 {
        mant as f32 * 2f32.powi(-24)
    } else if exp == 31 {
        if mant != 0 {
            f32::NAN
        } else {
            f32::INFINITY
        }
    } else {
        (mant | 0x400) as f32 * 2f32.powi(exp - 25)
    };
    if h & 0x8000 != 0 {
        -v
    } else {
        v
    }
}

/// Text of a string value: valid UTF-8, control characters as spaces
pub fn format_text(b: &[u8]) -> Vec<u8> {
    let n = b.len().min(CELL_MAX_CHARS * 4);
    let mut text = glib::make_valid(&b[..n]);
    for c in text.iter_mut() {
        if *c < 0x20 || *c == 0x7F {
            *c = b' ';
        }
    }
    let s = String::from_utf8_lossy(&text).into_owned();
    let chars = s.chars().count();
    if chars > CELL_MAX_CHARS || n < b.len() {
        let mut cut: String = s.chars().take(CELL_MAX_CHARS).collect();
        cut.push('…');
        return cut.into_bytes();
    }
    s.into_bytes()
}

/// A big-endian two's complement decimal of up to 16 significant bytes
pub fn format_be_decimal(b: &[u8], scale: i32) -> Vec<u8> {
    let negative = !b.is_empty() && b[0] & 0x80 != 0;
    let mut skip = 0;
    while skip + 16 < b.len() && b[skip] == if negative { 0xFF } else { 0x00 } {
        skip += 1;
    }
    if b.len() - skip > 16 || (skip > 0 && (b[skip] & 0x80 != 0) != negative) {
        return format_hex(b); // more than an i128 holds
    }
    let mut v = if negative { u128::MAX } else { 0 };
    for &x in &b[skip..] {
        v = (v << 8) | u128::from(x);
    }
    let v = v as i128;
    format_decimal(v.unsigned_abs(), v < 0, scale)
}
