//! Apache Parquet pages (src/formats/parquet_pages.h): the first rows of a
//! column as text. Decodes the levels and the values (PLAIN, dictionary,
//! RLE, DELTA_*, BYTE_STREAM_SPLIT) of the pages read through a callback
//! and formats them by their logical type; parquet_codec.rs decompresses.

use crate::formats::parquet_codec::{corrupt_codec, decompress, set_error, unsupported, UNCOMPRESSED};
use crate::formats::parquet_meta::{parquet_encoding_name, parquet_page_header_parse, ParquetChunk, ParquetLeaf, ParquetMeta, ParquetNode, ParquetPageHeader, MAX_REP};
use crate::gettext::tr;
use crate::glib::{self, GDateTime, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

/// Read len bytes at offset; FALSE if they cannot be read
pub type ParquetReadFunc = unsafe extern "C" fn(source: *mut c_void, offset: u64, buf: *mut u8, len: usize) -> Gboolean;

/// Largest page read (compressed or not)
const PAGE_MAX: i32 = 64 * 1024 * 1024;
/// Level entries decoded from one page (a repeated column decodes them all)
const LEVELS_MAX: usize = 4 * 1024 * 1024;
/// Characters kept of a cell: the table cuts them shorter
const CELL_MAX_CHARS: usize = 200;
/// A page header larger than this is not one
const HEADER_MAX: usize = 1024 * 1024;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;

// Physical types
const BOOLEAN: c_int = 0;
const INT32: c_int = 1;
const INT64: c_int = 2;
const INT96: c_int = 3;
const FLOAT: c_int = 4;
const DOUBLE: c_int = 5;
const BYTE_ARRAY: c_int = 6;
const FIXED_LEN_BYTE_ARRAY: c_int = 7;
// Logical types
const L_NONE: c_int = 0;
const L_STRING: c_int = 1;
const L_ENUM: c_int = 4;
const L_DECIMAL: c_int = 5;
const L_DATE: c_int = 6;
const L_TIME: c_int = 7;
const L_TIMESTAMP: c_int = 8;
const L_INTEGER: c_int = 10;
const L_JSON: c_int = 12;
const L_UUID: c_int = 14;
const L_FLOAT16: c_int = 15;
// Time units
const MILLIS: c_int = 0;
const MICROS: c_int = 1;
const NANOS: c_int = 2;
// Encodings
const PLAIN: c_int = 0;
const PLAIN_DICTIONARY: c_int = 2;
const RLE: c_int = 3;
const BIT_PACKED: c_int = 4;
const DELTA_BINARY_PACKED: c_int = 5;
const DELTA_LENGTH_BYTE_ARRAY: c_int = 6;
const DELTA_BYTE_ARRAY: c_int = 7;
const RLE_DICTIONARY: c_int = 8;
const BYTE_STREAM_SPLIT: c_int = 9;
// Page types
const PAGE_DATA: c_int = 0;
const PAGE_DICTIONARY: c_int = 2;
const PAGE_DATA_V2: c_int = 3;

extern "C" {
    fn g_date_time_new_from_unix_utc(t: i64) -> *mut GDateTime;
    fn g_date_time_format(dt: *mut GDateTime, format: *const c_char) -> *mut c_char;
}

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn le64(p: &[u8]) -> u64 {
    le32(p) as u64 | (le32(&p[4..]) as u64) << 32
}

unsafe fn corrupt(error: *mut *mut c_void) -> bool {
    set_error(error, IO_ERROR_INVALID_DATA, tr("corrupt page").as_bytes());
    false
}

unsafe fn encoding_unsupported(encoding: c_int, error: *mut *mut c_void) -> bool {
    let name = CStr::from_ptr(parquet_encoding_name(encoding)).to_bytes();
    // TRANSLATORS: %s is a Parquet encoding, e.g. "BIT_PACKED"
    set_error(error, IO_ERROR_NOT_SUPPORTED, &glib::printf_s(&tr("%s encoding is not supported"), name));
    false
}

// --- Bit-level decoding ---

fn bit_width(mut max: u64) -> u32 {
    let mut bits = 0;
    while max != 0 {
        bits += 1;
        max >>= 1;
    }
    bits
}

/// Value i of width bits packed LSB first (0 for bits past p: the C read
/// past them where a size wrapped)
fn unpack(p: &[u8], i: u64, width: u32) -> u64 {
    let mut bit = i.wrapping_mul(width as u64);
    let mut v = 0u64;
    let mut got = 0;
    while got < width {
        let shift = (bit & 7) as u32;
        let take = (8 - shift).min(width - got);
        let byte = usize::try_from(bit >> 3).ok().and_then(|k| p.get(k)).copied().unwrap_or(0);
        v |= (((byte as u32 >> shift) & ((1u32 << take) - 1)) as u64) << got;
        got += take;
        bit = bit.wrapping_add(take as u64);
    }
    v
}

fn read_uleb(p: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    while shift < 64 {
        let (&b, rest) = p.split_first()?;
        *p = rest;
        v |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
    }
    None
}

fn read_zigzag(p: &mut &[u8]) -> Option<i64> {
    let u = read_uleb(p)?;
    Some((u >> 1) as i64 ^ -((u & 1) as i64))
}

/// RLE / bit-packed hybrid: up to n values of width bits; the count decoded
fn hybrid_decode(mut p: &[u8], width: u32, out: &mut [u32], n: usize) -> usize {
    let mut count = 0;
    if width > 32 {
        return 0;
    }
    while count < n && !p.is_empty() {
        let Some(header) = read_uleb(&mut p) else { break };
        if header & 1 != 0 {
            let mut values = (header >> 1).wrapping_mul(8);
            let mut bytes = (header >> 1).wrapping_mul(width as u64);
            if bytes > p.len() as u64 {
                // A last group cut short: keep the whole values it holds
                values = if width > 0 { p.len() as u64 * 8 / width as u64 } else { values };
                bytes = p.len() as u64;
            }
            let mut i = 0;
            while i < values && count < n {
                out[count] = if width > 0 { unpack(p, i, width) as u32 } else { 0 };
                count += 1;
                i += 1;
            }
            p = &p[bytes as usize..];
        } else {
            let run = header >> 1;
            let nb = width.div_ceil(8) as usize;
            if p.len() < nb {
                break;
            }
            let mut v = 0u32;
            for (i, &b) in p[..nb].iter().enumerate() {
                v |= (b as u32) << (8 * i);
            }
            p = &p[nb..];
            let mut i = 0;
            while i < run && count < n {
                out[count] = v;
                count += 1;
                i += 1;
            }
        }
    }
    count
}

/// DELTA_BINARY_PACKED: the first out.len() values in out and the values
/// of the section; the rest after the section, None if it is corrupt
fn delta_decode<'a>(mut p: &'a [u8], out: &mut [i64]) -> Option<(&'a [u8], usize)> {
    let max_out = out.len();
    let block = read_uleb(&mut p)?;
    let minis = read_uleb(&mut p)?;
    let count = read_uleb(&mut p)?;
    let mut value = read_zigzag(&mut p)?;
    if block == 0 || minis == 0 || block % minis != 0 || (block / minis) % 8 != 0 || count > i32::MAX as u64 {
        return None;
    }
    let per_mini = block / minis;
    let mut got = 0u64;
    if count > 0 {
        if max_out > 0 {
            out[0] = value;
        }
        got = 1;
    }
    while got < count {
        let min_delta = read_zigzag(&mut p)?;
        if (p.len() as u64) < minis {
            return None;
        }
        let (widths, rest) = p.split_at(minis as usize);
        p = rest;
        let mut m = 0;
        while m < minis && got < count {
            let w = widths[m as usize] as u32;
            if w > 64 {
                return None;
            }
            let bytes = per_mini.wrapping_mul(w as u64) / 8;
            let n = per_mini.min(count - got);
            // The last miniblock may be cut after its last value
            if bytes > p.len() as u64 && (n * w as u64).div_ceil(8) > p.len() as u64 {
                return None;
            }
            let mut j = 0;
            while j < n {
                if got >= max_out as u64 {
                    got += n - j;
                    break;
                }
                value = (value as u64).wrapping_add(min_delta as u64).wrapping_add(unpack(p, j, w)) as i64;
                out[got as usize] = value;
                j += 1;
                got += 1;
            }
            p = &p[bytes.min(p.len() as u64) as usize..];
            m += 1;
        }
    }
    Some((p, count as usize))
}

// --- Values ---

/// Decoded values: bytes in the PLAIN layout (see parquet_format_value)
#[derive(Default)]
struct Values {
    data: Vec<u8>,
    spans: Vec<(usize, usize)>,
}

impl Values {
    fn add(&mut self, bytes: &[u8]) {
        self.spans.push((self.data.len(), bytes.len()));
        self.data.extend_from_slice(bytes);
    }

    fn get(&self, i: usize) -> &[u8] {
        let (start, len) = self.spans[i];
        &self.data[start..start + len]
    }
}

/// Bytes of a fixed-width value, 0 for BYTE_ARRAY
fn type_width(node: &ParquetNode) -> usize {
    match node.kind {
        BOOLEAN => 1,
        INT32 | FLOAT => 4,
        INT64 | DOUBLE => 8,
        INT96 => 12,
        FIXED_LEN_BYTE_ARRAY if node.type_length > 0 => node.type_length as usize,
        _ => 0,
    }
}

fn decode_plain(node: &ParquetNode, mut p: &[u8], n: usize, out: &mut Values) -> bool {
    if node.kind == BOOLEAN {
        if n > p.len() * 8 {
            return false;
        }
        for i in 0..n {
            out.add(&[(p[i / 8] >> (i % 8)) & 1]);
        }
        return true;
    }
    if node.kind == BYTE_ARRAY {
        for _ in 0..n {
            if p.len() < 4 {
                return false;
            }
            let l = le32(p) as usize;
            p = &p[4..];
            if l > p.len() {
                return false;
            }
            out.add(&p[..l]);
            p = &p[l..];
        }
        return true;
    }
    let w = type_width(node);
    if w == 0 || n > p.len() / w {
        return false;
    }
    for i in 0..n {
        out.add(&p[i * w..(i + 1) * w]);
    }
    true
}

fn decode_byte_stream_split(node: &ParquetNode, p: &[u8], n: usize, out: &mut Values) -> bool {
    let w = type_width(node);
    if w == 0 || node.kind == BOOLEAN || w > 32 {
        return false;
    }
    let total = p.len() / w;
    if n > total {
        return false;
    }
    let mut value = [0u8; 32];
    for i in 0..n {
        for (b, v) in value[..w].iter_mut().enumerate() {
            *v = p[b * total + i];
        }
        out.add(&value[..w]);
    }
    true
}

fn decode_delta(node: &ParquetNode, p: &[u8], n: usize, out: &mut Values) -> bool {
    if node.kind != INT32 && node.kind != INT64 {
        return false;
    }
    let mut v = vec![0i64; n];
    let ok = matches!(delta_decode(p, &mut v), Some((_, total)) if total >= n);
    if ok {
        for x in v {
            out.add(&x.to_le_bytes()[..if node.kind == INT32 { 4 } else { 8 }]);
        }
    }
    ok
}

fn decode_delta_length(p: &[u8], n: usize, out: &mut Values) -> bool {
    let mut lens = vec![0i64; n];
    let Some((mut data, total)) = delta_decode(p, &mut lens).filter(|&(_, total)| total >= n) else {
        return false;
    };
    let _ = total;
    for &l in &lens {
        if l < 0 || l as u64 > data.len() as u64 {
            return false;
        }
        out.add(&data[..l as usize]);
        data = &data[l as usize..];
    }
    true
}

fn decode_delta_strings(p: &[u8], n: usize, out: &mut Values) -> bool {
    let mut prefix = vec![0i64; n];
    let mut suffix = vec![0i64; n];
    let Some((q, n_prefix)) = delta_decode(p, &mut prefix) else { return false };
    let Some((mut data, n_suffix)) = delta_decode(q, &mut suffix) else { return false };
    if n_prefix < n || n_suffix < n {
        return false;
    }
    let mut prev: Vec<u8> = Vec::new();
    for i in 0..n {
        let (pre, suf) = (prefix[i], suffix[i]);
        if pre < 0 || pre as u64 > prev.len() as u64 || suf < 0 || suf as u64 > data.len() as u64 {
            return false;
        }
        prev.truncate(pre as usize);
        prev.extend_from_slice(&data[..suf as usize]);
        data = &data[suf as usize..];
        out.add(&prev);
    }
    true
}

/// The values of a page section in an encoding (not the dictionary ones)
unsafe fn decode_values(node: &ParquetNode, encoding: c_int, p: &[u8], n: usize, out: &mut Values, error: *mut *mut c_void) -> bool {
    let ok = match encoding {
        PLAIN => decode_plain(node, p, n, out),
        BYTE_STREAM_SPLIT => decode_byte_stream_split(node, p, n, out),
        DELTA_BINARY_PACKED => decode_delta(node, p, n, out),
        DELTA_LENGTH_BYTE_ARRAY => decode_delta_length(p, n, out),
        DELTA_BYTE_ARRAY => decode_delta_strings(p, n, out),
        RLE => {
            // Booleans: a length, then a hybrid run of 1-bit values
            if node.kind != BOOLEAN || p.len() < 4 || le32(p) as usize > p.len() - 4 {
                return corrupt(error);
            }
            let mut bits = vec![0u32; n];
            let ok = hybrid_decode(&p[4..4 + le32(p) as usize], 1, &mut bits, n) == n;
            if ok {
                for b in bits {
                    out.add(&[(b != 0) as u8]);
                }
            }
            ok
        }
        _ => return encoding_unsupported(encoding, error),
    };
    ok || corrupt(error)
}

// --- Formatting ---

fn format_decimal(magnitude: u64, negative: bool, scale: i32) -> Vec<u8> {
    let digits = magnitude.to_string().into_bytes();
    let mut s: Vec<u8> = if negative { b"-".to_vec() } else { Vec::new() };
    if scale <= 0 {
        s.extend_from_slice(&digits);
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

fn format_signed_decimal(v: i64, scale: i32) -> Vec<u8> {
    format_decimal(v.unsigned_abs(), v < 0, scale)
}

fn format_hex(b: &[u8]) -> Vec<u8> {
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
fn unit_scale(unit: c_int) -> i64 {
    match unit {
        MILLIS => 1000,
        MICROS => 1_000_000,
        _ => 1_000_000_000,
    }
}

/// ".250", ".000250"... (nothing for 0)
fn append_fraction(s: &mut Vec<u8>, frac: i64, unit: c_int) {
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
unsafe fn utc_format(secs: i64, format: &CStr) -> Option<Vec<u8>> {
    let dt = g_date_time_new_from_unix_utc(secs);
    if dt.is_null() {
        return None;
    }
    let text = glib::take(g_date_time_format(dt, format.as_ptr()));
    glib::g_date_time_unref(dt);
    text
}

unsafe fn format_timestamp(v: i64, unit: c_int) -> Vec<u8> {
    let scale = unit_scale(unit);
    let (mut secs, mut frac) = (v / scale, v % scale);
    if frac < 0 {
        frac += scale;
        secs -= 1;
    }
    match utc_format(secs, c"%Y-%m-%d %H:%M:%S") {
        Some(mut s) => {
            append_fraction(&mut s, frac, unit);
            s
        }
        None => v.to_string().into_bytes(),
    }
}

fn format_time(v: i64, unit: c_int) -> Vec<u8> {
    let scale = unit_scale(unit);
    if v < 0 {
        return v.to_string().into_bytes();
    }
    let secs = v / scale;
    let mut s = format!("{:02}:{:02}:{:02}", (secs / 3600) as i32, (secs / 60 % 60) as i32, (secs % 60) as i32).into_bytes();
    append_fraction(&mut s, v % scale, unit);
    s
}

unsafe fn format_date(days: i64) -> Vec<u8> {
    utc_format(days.wrapping_mul(86400), c"%Y-%m-%d").unwrap_or_else(|| days.to_string().into_bytes())
}

fn shortest(d: f64, from: i32, to: i32, same: impl Fn(&str) -> bool) -> Vec<u8> {
    let mut buf = String::new();
    for digits in from..=to {
        let format = glib::cstring(format!("%.{digits}g").as_bytes());
        buf = glib::ascii_formatd(&format, d);
        if same(&buf) {
            break;
        }
    }
    buf.into_bytes()
}

fn format_double(d: f64) -> Vec<u8> {
    if d.is_nan() {
        return b"NaN".to_vec();
    }
    if d.is_infinite() {
        return if d > 0.0 { b"inf".to_vec() } else { b"-inf".to_vec() };
    }
    // The shortest form that reads back as the same number
    shortest(d, 15, 17, |s| glib::ascii_strtod(s.as_bytes()).0 == d)
}

fn format_float(f: f32) -> Vec<u8> {
    if f.is_nan() {
        return b"NaN".to_vec();
    }
    if f.is_infinite() {
        return if f > 0.0 { b"inf".to_vec() } else { b"-inf".to_vec() };
    }
    shortest(f as f64, 6, 9, |s| glib::ascii_strtod(s.as_bytes()).0 as f32 == f)
}

fn half_to_float(h: u16) -> f32 {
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
fn format_text(b: &[u8]) -> Vec<u8> {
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

/// A big-endian two's complement decimal of up to 8 significant bytes
fn format_be_decimal(b: &[u8], scale: i32) -> Vec<u8> {
    let negative = !b.is_empty() && b[0] & 0x80 != 0;
    let mut skip = 0;
    while skip + 8 < b.len() && b[skip] == if negative { 0xFF } else { 0x00 } {
        skip += 1;
    }
    if b.len() - skip > 8 {
        return format_hex(b);
    }
    let mut v = if negative { u64::MAX } else { 0 };
    for &x in &b[skip..] {
        v = (v << 8) | x as u64;
    }
    format_signed_decimal(v as i64, scale)
}

fn format_bytes(node: &ParquetNode, b: &[u8]) -> Vec<u8> {
    match node.logical {
        L_DECIMAL => return format_be_decimal(b, node.scale),
        L_UUID if b.len() == 16 => {
            let h = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
            return format!("{}-{}-{}-{}-{}", h(0..4), h(4..6), h(6..8), h(8..10), h(10..16)).into_bytes();
        }
        L_FLOAT16 if b.len() == 2 => {
            let f = half_to_float(u16::from_le_bytes([b[0], b[1]]));
            if f.is_nan() || f.is_infinite() {
                return format_float(f);
            }
            return glib::ascii_formatd(c"%.4g", f as f64).into_bytes(); // a half has ~3.3 digits
        }
        L_STRING | L_ENUM | L_JSON => return format_text(b),
        _ => {}
    }
    // Plain binary: text when it is text
    if node.logical == L_NONE && !b.is_empty() && !b.contains(&0) && glib::utf8_valid(&b[..b.len().min(CELL_MAX_CHARS * 4)]) {
        return format_text(b);
    }
    format_hex(b)
}

unsafe fn format_integer(node: &ParquetNode, v: i64, is64: bool) -> Vec<u8> {
    match node.logical {
        L_DATE => return format_date(v),
        L_DECIMAL => return format_signed_decimal(v, node.scale),
        L_TIME => return format_time(v, node.unit),
        L_TIMESTAMP => return format_timestamp(v, node.unit),
        L_INTEGER if node.int_signed == 0 => {
            return if is64 { (v as u64).to_string() } else { (v as u32).to_string() }.into_bytes();
        }
        _ => {}
    }
    v.to_string().into_bytes()
}

unsafe fn format_value(node: &ParquetNode, b: &[u8]) -> Vec<u8> {
    let len = b.len();
    match node.kind {
        BOOLEAN => return if len > 0 && b[0] != 0 { b"true".to_vec() } else { b"false".to_vec() },
        INT32 if len >= 4 => return format_integer(node, le32(b) as i32 as i64, false),
        INT64 if len >= 8 => return format_integer(node, le64(b) as i64, true),
        INT96 if len >= 12 => {
            // Impala timestamps: nanoseconds of the day, then the Julian day
            let nanos = le64(b) as i64;
            let days = le32(&b[8..]) as i64 - 2440588;
            if (-1_000_000..=1_000_000).contains(&days) && (0..86400 * 1_000_000_000).contains(&nanos) {
                return format_timestamp(days * 86400 * 1_000_000_000 + nanos, NANOS);
            }
        }
        FLOAT if len >= 4 => return format_float(f32::from_bits(le32(b))),
        DOUBLE if len >= 8 => return format_double(f64::from_bits(le64(b))),
        BYTE_ARRAY | FIXED_LEN_BYTE_ARRAY => return format_bytes(node, b),
        _ => {}
    }
    format_hex(b)
}

/// # Safety
/// `node` is a ParquetNode; `bytes` holds len bytes.
pub unsafe extern "C" fn parquet_format_value(node: *const ParquetNode, bytes: *const u8, len: usize) -> *mut c_char {
    let b = if len == 0 { &[][..] } else { std::slice::from_raw_parts(bytes, len) };
    glib::strdup(&format_value(&*node, b))
}

// --- Columns ---

struct Column<'a> {
    leaf: &'a ParquetLeaf,
    node: &'a ParquetNode,
    dict: Values,
    has_dict: bool,
    cells: *mut GPtrArray,
    max_rows: u32,
    // A list being assembled (repeated columns)
    row: Option<Vec<u8>>,
    row_null: bool,
    row_depth: i32, // lists open
    row_cut: bool,  // "…" added: the other elements are skipped
}

impl Column<'_> {
    unsafe fn len(&self) -> u32 {
        (*self.cells).len
    }

    unsafe fn full(&self) -> bool {
        self.len() >= self.max_rows
    }

    unsafe fn push(&mut self, cell: Option<&[u8]>) {
        glib::g_ptr_array_add(self.cells, cell.map_or(null_mut(), |c| glib::strdup(c).cast()));
    }

    unsafe fn finish_row(&mut self) {
        let Some(mut row) = self.row.take() else { return };
        if self.row_null {
            self.push(None);
        } else {
            if !self.row_cut {
                row.resize(row.len() + self.row_depth.max(0) as usize, b']');
            }
            self.push(Some(&row));
        }
    }

    fn row_append(&mut self, text: &[u8]) {
        if self.row_cut {
            return;
        }
        let Some(row) = self.row.as_mut() else { return };
        if row.len() >= CELL_MAX_CHARS {
            row.extend_from_slice("…".as_bytes());
            self.row_cut = true;
            return;
        }
        row.extend_from_slice(text);
    }

    /// One level entry of a repeated column: rep says at which level it
    /// starts a new element, def how deep it is defined
    fn emit_repeated(&mut self, rep: u32, def: u32, value: Option<&[u8]>) {
        let levels = self.leaf.max_rep.min(MAX_REP as c_int);
        let def = def as i32;
        if rep == 0 {
            self.row = Some(Vec::new());
            self.row_cut = false;
            self.row_depth = 0;
            // No list at all: a null one
            self.row_null = def < self.leaf.rep_def[0] - 1;
            if self.row_null {
                return;
            }
        } else {
            while self.row_depth > (rep as i32).min(levels) {
                self.row_append(b"]");
                self.row_depth -= 1;
            }
            self.row_append(b", ");
        }
        // Open the lists the entry is in; an empty or null one ends it
        while self.row_depth < levels {
            let k = self.row_depth as usize;
            if def >= self.leaf.rep_def[k] {
                self.row_append(b"[");
                self.row_depth += 1;
                continue;
            }
            self.row_append(if def >= self.leaf.rep_def[k] - 1 { b"[]" } else { b"null" });
            return;
        }
        let text: &[u8] = if self.leaf.max_rep > MAX_REP as c_int { "…".as_bytes() } else { value.unwrap_or(b"null") };
        self.row_append(text);
    }

    /// The text of value k: from the dictionary (indices) or values
    unsafe fn value_text(&self, vals: &Values, indices: Option<&[u32]>, k: usize) -> Vec<u8> {
        match indices {
            Some(ix) => {
                let i = ix[k] as usize;
                if i >= self.dict.spans.len() {
                    return b"?".to_vec();
                }
                format_value(self.node, self.dict.get(i))
            }
            None => format_value(self.node, vals.get(k)),
        }
    }

    /// Turn the level entries and values of a page into cells
    unsafe fn emit(&mut self, rep: Option<&[u32]>, def: Option<&[u32]>, n_entries: usize, vals: &Values, indices: Option<&[u32]>) {
        let mut k = 0;
        for i in 0..n_entries {
            let present = def.is_none_or(|d| d[i] as i32 == self.leaf.max_def);
            if self.leaf.max_rep == 0 {
                if self.full() {
                    return;
                }
                if present {
                    let text = self.value_text(vals, indices, k);
                    self.push(Some(&text));
                    k += 1;
                } else {
                    self.push(None);
                }
                continue;
            }
            let rep = rep.expect("levels of a repeated column");
            if rep[i] == 0 {
                self.finish_row();
                if self.full() {
                    return;
                }
            }
            if rep[i] == 0 || self.row.is_some() {
                // else a row started before the chunk
                let text = if present && !self.row_cut { Some(self.value_text(vals, indices, k)) } else { None };
                let d = def.map_or(self.leaf.max_def as u32, |d| d[i]);
                self.emit_repeated(rep[i], d, text.as_deref());
            }
            if present {
                k += 1;
            }
        }
    }
}

/// Levels of a section: hybrid runs (v1 RLE levels have a length first);
/// Ok(None) when the column has none
unsafe fn read_levels(p: &mut &[u8], prefixed: bool, section: usize, max: c_int, n: usize, error: *mut *mut c_void) -> Result<Option<Vec<u32>>, ()> {
    if max == 0 {
        return Ok(None);
    }
    let mut len = section;
    if prefixed {
        if p.len() < 4 || le32(p) as usize > p.len() - 4 {
            corrupt(error);
            return Err(());
        }
        len = le32(p) as usize;
        *p = &p[4..];
    } else if len > p.len() {
        corrupt(error);
        return Err(());
    }
    let mut out = vec![0u32; n];
    let got = hybrid_decode(&p[..len], bit_width(max as u64), &mut out, n);
    *p = &p[len..];
    if got < n || out.iter().any(|&v| v > max as u32) {
        corrupt(error);
        return Err(());
    }
    Ok(Some(out))
}

unsafe fn data_page(c: &mut Column, h: &ParquetPageHeader, mut p: &[u8], error: *mut *mut c_void) -> bool {
    let v2 = h.kind == PAGE_DATA_V2;
    if !v2 && ((c.leaf.max_rep > 0 && h.rep_encoding != RLE) || (c.leaf.max_def > 0 && h.def_encoding != RLE)) {
        return encoding_unsupported(BIT_PACKED, error);
    }
    let mut n = h.num_values as usize;
    if c.leaf.max_rep == 0 {
        n = n.min(c.max_rows.wrapping_sub(c.len()) as usize);
    }
    if n > LEVELS_MAX {
        return corrupt(error);
    }
    let Ok(rep) = read_levels(&mut p, !v2, h.rep_length as usize, c.leaf.max_rep, n, error) else { return false };
    let Ok(def) = read_levels(&mut p, !v2, h.def_length as usize, c.leaf.max_def, n, error) else { return false };
    // The values of the entries kept
    let n_values = def.as_ref().map_or(n, |d| d.iter().filter(|&&v| v as i32 == c.leaf.max_def).count());
    let mut vals = Values::default();
    let mut indices = None;
    if h.encoding == PLAIN_DICTIONARY || h.encoding == RLE_DICTIONARY {
        if !c.has_dict {
            return corrupt(error);
        }
        if n_values > 0 {
            let mut ix = vec![0u32; n_values];
            if p.is_empty() || hybrid_decode(&p[1..], p[0] as u32, &mut ix, n_values) != n_values {
                return corrupt(error);
            }
            indices = Some(ix);
        }
    } else if !decode_values(c.node, h.encoding, p, n_values, &mut vals, error) {
        return false;
    }
    c.emit(rep.as_deref(), def.as_deref(), n, &vals, indices.as_deref());
    true
}

unsafe fn dictionary_page(c: &mut Column, h: &ParquetPageHeader, p: &[u8], error: *mut *mut c_void) -> bool {
    if h.encoding != PLAIN && h.encoding != PLAIN_DICTIONARY {
        return encoding_unsupported(h.encoding, error);
    }
    c.dict = Values::default();
    c.has_dict = decode_plain(c.node, p, h.num_values as usize, &mut c.dict);
    c.has_dict || corrupt(error)
}

/// One page after its header: decompressed and decoded
unsafe fn read_page(c: &mut Column, chunk: &ParquetChunk, h: &ParquetPageHeader, raw: Vec<u8>, error: *mut *mut c_void) -> bool {
    // v2 levels come first, never compressed
    let levels = if h.kind == PAGE_DATA_V2 { (h.rep_length as usize).wrapping_add(h.def_length as usize) } else { 0 };
    if levels > h.compressed_size as usize || levels > h.uncompressed_size as usize {
        return corrupt(error);
    }
    let compressed = chunk.codec != UNCOMPRESSED && (h.kind != PAGE_DATA_V2 || h.is_compressed != 0);
    let page = if compressed {
        if h.uncompressed_size < 0 {
            // Not from parquet_page_header_parse(), which refuses negative
            // sizes (the C would write past a one-byte buffer, then fail)
            if crate::formats::parquet_codec::parquet_codec_supported(chunk.codec) == 0 {
                unsupported(chunk.codec, error);
            } else {
                corrupt_codec(chunk.codec, error);
            }
            return false;
        }
        let mut page = vec![0u8; h.uncompressed_size as usize];
        page[..levels].copy_from_slice(&raw[..levels]);
        if !decompress(chunk.codec, &raw[levels..], &mut page[levels..], error) {
            return false;
        }
        page
    } else {
        raw
    };
    if h.kind == PAGE_DICTIONARY {
        dictionary_page(c, h, &page, error)
    } else {
        data_page(c, h, &page, error)
    }
}

/// Read the pages of a chunk until the column has its rows
unsafe fn read_chunk(c: &mut Column, chunk: &ParquetChunk, read: ParquetReadFunc, source: *mut c_void, file_size: u64, error: *mut *mut c_void) -> bool {
    if chunk.external != 0 {
        set_error(error, IO_ERROR_NOT_SUPPORTED, tr("the column is in another file").as_bytes());
        return false;
    }
    let mut start = chunk.data_page_offset;
    if chunk.dictionary_page_offset > 0 && chunk.dictionary_page_offset < start {
        start = chunk.dictionary_page_offset;
    }
    if start < 4 || chunk.compressed_size <= 0 || start as u64 >= file_size {
        return corrupt(error);
    }
    let end = (start as u64 + chunk.compressed_size as u64).min(file_size);
    let mut off = start as u64;
    let mut head = vec![0u8; 64 * 1024];
    let mut ok = true;
    c.has_dict = false;
    while ok && off < end && !c.full() {
        let n = (head.len() as u64).min(end - off) as usize;
        if read(source, off, head.as_mut_ptr(), n) == 0 {
            ok = corrupt(error);
            break;
        }
        let mut h: ParquetPageHeader = std::mem::zeroed();
        let hlen = parquet_page_header_parse(head.as_ptr(), n, &mut h);
        if hlen == 0 && n == head.len() && head.len() < HEADER_MAX {
            head.resize(HEADER_MAX, 0); // large statistics: try again with more
            continue;
        }
        if hlen == 0 || h.compressed_size > PAGE_MAX || h.uncompressed_size > PAGE_MAX || h.compressed_size as u64 > end - off - hlen as u64 {
            ok = corrupt(error);
            break;
        }
        off += hlen as u64;
        if h.kind != PAGE_DATA && h.kind != PAGE_DATA_V2 && h.kind != PAGE_DICTIONARY {
            off += h.compressed_size as u64; // index pages
            continue;
        }
        let mut raw = vec![0u8; h.compressed_size as usize];
        if read(source, off, raw.as_mut_ptr(), raw.len()) == 0 {
            ok = corrupt(error);
            break;
        }
        off += h.compressed_size as u64;
        ok = read_page(c, chunk, &h, std::mem::take(&mut raw), error);
    }
    c.finish_row();
    ok
}

/// # Safety
/// `meta` is a ParquetMeta; `read` reads from `source`; `cells` a
/// GPtrArray of strings; `error` NULL or a GError location.
pub unsafe extern "C" fn parquet_column_read(meta: *const ParquetMeta, leaf: c_uint, read: ParquetReadFunc, source: *mut c_void, file_size: u64, max_rows: c_uint, cells: *mut GPtrArray, error: *mut *mut c_void) -> Gboolean {
    let meta = &*meta;
    if leaf >= meta.n_leaves {
        glib::return_if_fail_warning(c"parquet_column_read", c"leaf < meta->n_leaves");
        return 0;
    }
    let lf = &*meta.leaves.add(leaf as usize);
    let node = &*meta.nodes.add(lf.node as usize);
    let mut c = Column { leaf: lf, node, dict: Values::default(), has_dict: false, cells, max_rows: (*cells).len.wrapping_add(max_rows), row: None, row_null: false, row_depth: 0, row_cut: false };
    if node.kind == FIXED_LEN_BYTE_ARRAY && node.type_length <= 0 {
        return corrupt(error) as Gboolean;
    }
    let mut ok = true;
    for g in 0..meta.n_row_groups as usize {
        if !ok || c.full() {
            break;
        }
        let rg = &*meta.row_groups.add(g);
        if rg.num_rows == 0 {
            continue;
        }
        if rg.chunks.is_null() {
            ok = corrupt(error);
            break;
        }
        let before = (*cells).len;
        ok = read_chunk(&mut c, &*rg.chunks.add(leaf as usize), read, source, file_size, error);
        // A chunk with fewer rows than its row group: keep the columns aligned
        let rows = rg.num_rows.min(u32::MAX as i64) as u32;
        while ok && (*cells).len.wrapping_sub(before) < rows && !c.full() {
            c.push(None);
        }
    }
    ok as Gboolean
}
