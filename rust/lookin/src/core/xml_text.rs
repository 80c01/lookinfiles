//! The visible text of an XML line (src/core/xml_text.h)

use crate::glib::strdup;
use std::ffi::{c_char, c_int};

/// g_unichar_validate()
fn valid_char(v: u64) -> bool {
    v < 0xD800 || (0xE000..0x110000).contains(&v)
}

/// g_ascii_strtoull(): the value and the bytes read (0 when no digit)
fn strtoull(s: &[u8], base: u32) -> (u64, usize) {
    let mut i = 0;
    while i < s.len() && crate::glib::is_space(s[i]) {
        i += 1;
    }
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    if base == 16 && s.get(i) == Some(&b'0') && matches!(s.get(i + 1), Some(b'x' | b'X')) && s.get(i + 2).is_some_and(|c| c.is_ascii_hexdigit()) {
        i += 2;
    }
    let start = i;
    let mut v: u64 = 0;
    let mut overflow = false;
    while let Some(d) = s.get(i).and_then(|&c| (c as char).to_digit(base)) {
        match v.checked_mul(base as u64).and_then(|x| x.checked_add(d as u64)) {
            Some(x) => v = x,
            None => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    if overflow {
        return (u64::MAX, i);
    }
    (if negative { v.wrapping_neg() } else { v }, i)
}

/// The character of the entity at s[0] ('&') and its length; None when not one
fn entity_at(s: &[u8]) -> Option<(char, usize)> {
    const NAMED: [(&[u8], char); 5] = [(b"&lt;", '<'), (b"&gt;", '>'), (b"&amp;", '&'), (b"&quot;", '"'), (b"&apos;", '\'')];
    for (name, c) in NAMED {
        if s.starts_with(name) {
            return Some((c, name.len()));
        }
    }
    if s.get(1) != Some(&b'#') {
        return None;
    }
    let hex = matches!(s.get(2), Some(b'x' | b'X'));
    let digits = if hex { 3 } else { 2 };
    let rest = s.get(digits..).unwrap_or_default();
    let (v, n) = strtoull(rest, if hex { 16 } else { 10 });
    if n == 0 || rest.get(n) != Some(&b';') || v == 0 || !valid_char(v) {
        return None;
    }
    Some((char::from_u32(v as u32)?, digits + n + 1))
}

/// The visible text of line, with the match moved onto it
pub fn text_line(line: &[u8], column: i32, length: i32) -> Option<(Vec<u8>, i32, i32)> {
    let from = column as i64;
    let to = column as i64 + length.max(0) as i64;
    let len = line.len() as i64;
    if from < 0 || to > len {
        return None;
    }
    // A '>' before any '<' ends a tag begun on the previous line
    let lt = line.iter().position(|&c| c == b'<');
    let gt = line.iter().position(|&c| c == b'>');
    let mut in_tag = gt.is_some_and(|g| lt.map_or(true, |l| g < l));
    let mut out = Vec::with_capacity(line.len());
    let (mut new_from, mut new_to) = (-1i64, -1i64);
    let mut p = 0usize;
    loop {
        let at = p as i64;
        if at == from && !in_tag {
            new_from = out.len() as i64;
        }
        if at == to && !in_tag {
            new_to = out.len() as i64;
        }
        if p >= line.len() {
            break;
        }
        let c = line[p];
        let mut next = p + 1;
        let mut markup = true;
        if in_tag {
            if c == b'>' {
                in_tag = false;
            }
        } else if c == b'<' {
            in_tag = true;
        } else if let Some((ch, n)) = (c == b'&').then(|| entity_at(&line[p..])).flatten() {
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            next = p + n;
        } else {
            out.push(c);
            markup = false;
        }
        // The match may not cover markup, nor begin or end inside it
        if markup && at < to && next as i64 > from {
            return None;
        }
        p = next;
    }
    if new_from < 0 || new_to < 0 {
        return None;
    }
    Some((out, new_from as i32, (new_to - new_from) as i32))
}

/// # Safety
/// `line` is NULL or a C string; `column` and `length` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn xml_text_line(line: *const c_char, column: *mut c_int, length: *mut c_int) -> *mut c_char {
    let Some(text) = crate::glib::cstr(line) else { return std::ptr::null_mut() };
    if column.is_null() || length.is_null() {
        return std::ptr::null_mut();
    }
    match text_line(text, *column, *length) {
        Some((out, c, l)) => {
            *column = c;
            *length = l;
            strdup(&out)
        }
        None => std::ptr::null_mut(),
    }
}
