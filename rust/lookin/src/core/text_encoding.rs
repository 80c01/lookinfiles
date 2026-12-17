//! Text encoding detection and conversion (src/core/text_encoding.h)

use crate::glib;
use std::ffi::{c_char, CStr};
use std::ptr::null_mut;

const UTF8: &CStr = c"UTF-8";

/// UTF-16 without a byte order mark: mostly NUL bytes at odd (LE) or even
/// (BE) positions, as ASCII text gives
fn utf16_without_bom(d: &[u8]) -> Option<&'static CStr> {
    if d.len() < 8 {
        return None;
    }
    let n = d.len().min(4096) & !1;
    let (mut even, mut odd) = (0, 0);
    for pair in d[..n].chunks_exact(2) {
        even += (pair[0] == 0) as usize;
        odd += (pair[1] == 0) as usize;
    }
    let pairs = n / 2;
    if odd * 10 >= pairs * 6 && even * 20 <= pairs {
        Some(c"UTF-16LE")
    } else if even * 10 >= pairs * 6 && odd * 20 <= pairs {
        Some(c"UTF-16BE")
    } else {
        None
    }
}

pub fn detect(d: &[u8]) -> &'static CStr {
    if d.starts_with(b"\xFF\xFE\0\0") {
        return c"UTF-32LE";
    }
    if d.starts_with(b"\0\0\xFE\xFF") {
        return c"UTF-32BE";
    }
    if d.starts_with(b"\xEF\xBB\xBF") {
        return c"UTF-8 BOM";
    }
    if d.starts_with(b"\xFF\xFE") {
        return c"UTF-16LE";
    }
    if d.starts_with(b"\xFE\xFF") {
        return c"UTF-16BE";
    }
    if let Some(e) = utf16_without_bom(d) {
        return e;
    }
    let mut end: *const c_char = std::ptr::null();
    // SAFETY: d holds d.len() bytes
    let valid = unsafe { glib::g_utf8_validate(d.as_ptr().cast(), d.len() as isize, &mut end) } != 0;
    if valid || end as usize - d.as_ptr() as usize + 4 > d.len() {
        UTF8 // valid, or only the last character is cut
    } else {
        c"Windows-1252"
    }
}

/// # Safety
/// `data` holds `len` bytes.
unsafe fn make_valid(data: *const c_char, len: usize) -> *mut c_char {
    glib::g_utf8_make_valid(data, len as isize)
}

/// # Safety
/// `data` holds `len` bytes.
unsafe fn convert(data: *const c_char, len: usize, from: &CStr) -> *mut c_char {
    glib::g_convert_with_fallback(data, len as isize, UTF8.as_ptr(), from.as_ptr(), c"?".as_ptr(), null_mut(), null_mut(), null_mut())
}

/// # Safety
/// `d` holds `len` bytes (or `len` is 0).
#[no_mangle]
pub unsafe extern "C" fn text_encoding_detect(d: *const u8, len: usize) -> *const c_char {
    detect(bytes(d.cast(), len)).as_ptr()
}

unsafe fn bytes<'a>(data: *const c_char, len: usize) -> &'a [u8] {
    if data.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data.cast(), len)
    }
}

/// # Safety
/// `data` holds `len` bytes; `encoding` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn text_encoding_to_utf8(data: *const c_char, len: usize, encoding: *mut *const c_char) -> *mut c_char {
    let d = bytes(data, len);
    let enc = detect(d);
    if !encoding.is_null() {
        *encoding = enc.as_ptr();
    }
    let (skip, from, unit): (usize, Option<&CStr>, usize) = match enc.to_bytes() {
        b"UTF-32LE" | b"UTF-32BE" => (4, Some(enc), 4),
        b"UTF-16LE" | b"UTF-16BE" => ((d.starts_with(b"\xFF\xFE") || d.starts_with(b"\xFE\xFF")) as usize * 2, Some(enc), 2),
        b"UTF-8 BOM" => (3, None, 1),
        b"Windows-1252" => (0, Some(c"WINDOWS-1252"), 1),
        _ => (0, None, 1),
    };
    let Some(from) = from else { return make_valid(data.add(skip), len - skip) };
    let n = (len - skip) / unit * unit;
    let mut out = convert(data.add(skip), n, from);
    if out.is_null() && unit == 1 {
        // Bytes Windows-1252 leaves undefined (0x81...): Latin-1 maps every byte
        out = glib::g_convert(data, len as isize, UTF8.as_ptr(), c"ISO-8859-1".as_ptr(), null_mut(), null_mut(), null_mut());
    }
    if out.is_null() && unit == 2 && n >= 2 {
        // A cut surrogate pair at the end: drop the last unit
        out = convert(data.add(skip), n - 2, from);
    }
    if out.is_null() {
        make_valid(data, len)
    } else {
        out
    }
}

/// # Safety
/// `data` is NULL or holds `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn text_line_ending_detect(data: *const c_char, len: usize) -> *const c_char {
    let d = bytes(data, len);
    let (mut lf, mut crlf, mut cr) = (0usize, 0usize, 0usize);
    let mut i = 0;
    while i < d.len() {
        if d[i] == b'\n' {
            lf += 1;
        } else if d[i] == b'\r' {
            if d.get(i + 1) == Some(&b'\n') {
                crlf += 1;
                i += 1;
            } else {
                cr += 1;
            }
        }
        i += 1;
    }
    if crlf > lf && crlf >= cr {
        c"Windows (CRLF)"
    } else if cr > lf && cr > crlf {
        c"Mac (CR)"
    } else {
        c"Unix (LF)"
    }
    .as_ptr()
}

/// # Safety
/// `data` is NULL or holds `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn text_final_break(data: *const c_char, len: usize) -> *const c_char {
    let d = bytes(data, len);
    match d {
        [.., b'\r', b'\n'] => c"\r\n",
        [.., b'\n'] => c"\n",
        [.., b'\r'] => c"\r",
        _ => c"",
    }
    .as_ptr()
}

/// # Safety
/// `line_ending` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn text_line_break(line_ending: *const c_char) -> *const c_char {
    match glib::cstr(line_ending) {
        Some(b"Windows (CRLF)") => c"\r\n",
        Some(b"Mac (CR)") => c"\r",
        _ => c"\n",
    }
    .as_ptr()
}
