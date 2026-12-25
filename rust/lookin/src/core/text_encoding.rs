//! Text encoding detection and conversion (core/text_encoding.rs)

use crate::glib;
use gtk4::glib::translate::FromGlibPtrFull;
use gtk4::glib::GString;
use std::ffi::c_char;
use std::ptr::null_mut;

const UTF8: &str = "UTF-8";

/// UTF-16 without a byte order mark: mostly NUL bytes at odd (LE) or even
/// (BE) positions, as ASCII text gives
fn utf16_without_bom(d: &[u8]) -> Option<&'static str> {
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
        Some("UTF-16LE")
    } else if even * 10 >= pairs * 6 && odd * 20 <= pairs {
        Some("UTF-16BE")
    } else {
        None
    }
}

/// The encoding of d: UTF-32, UTF-16 (byte order mark or not), UTF-8
/// (with its byte order mark or not) or Windows-1252
pub fn detect(d: &[u8]) -> &'static str {
    if d.starts_with(b"\xFF\xFE\0\0") {
        return "UTF-32LE";
    }
    if d.starts_with(b"\0\0\xFE\xFF") {
        return "UTF-32BE";
    }
    if d.starts_with(b"\xEF\xBB\xBF") {
        return "UTF-8 BOM";
    }
    if d.starts_with(b"\xFF\xFE") {
        return "UTF-16LE";
    }
    if d.starts_with(b"\xFE\xFF") {
        return "UTF-16BE";
    }
    if let Some(e) = utf16_without_bom(d) {
        return e;
    }
    // Where the valid text ends (GLib's rules: a NUL is not valid)
    let text = glib::until_nul(d);
    let end = std::str::from_utf8(text).map_or_else(|e| e.valid_up_to(), str::len);
    if end + 4 > d.len() {
        UTF8 // valid, or only the last character is cut
    } else {
        "Windows-1252"
    }
}

/// A GLib string, valid UTF-8, taken over
fn utf8_of(p: *mut c_char) -> GString {
    // SAFETY: a new non-NULL string of GLib, valid UTF-8, handed over
    unsafe { GString::from_glib_full(p) }
}

/// g_utf8_make_valid() of d
fn make_valid(d: &[u8]) -> GString {
    GString::from(String::from_utf8_lossy(&glib::make_valid(d)).into_owned())
}

/// d converted to UTF-8 from the encoding from (fallback: "?" for the
/// characters UTF-8 lacks; to_latin1: Latin-1 conversion, no fallback);
/// None when it fails
fn convert(d: &[u8], from: &str, fallback: bool) -> Option<GString> {
    let (to, from) = (glib::cstring(UTF8.as_bytes()), glib::cstring(from.as_bytes()));
    // SAFETY: d holds d.len() bytes; C strings
    let out = unsafe {
        if fallback {
            glib::g_convert_with_fallback(
                d.as_ptr().cast(),
                d.len() as isize,
                to.as_ptr(),
                from.as_ptr(),
                c"?".as_ptr(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        } else {
            glib::g_convert(
                d.as_ptr().cast(),
                d.len() as isize,
                to.as_ptr(),
                from.as_ptr(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        }
    };
    (!out.is_null()).then(|| utf8_of(out))
}

/// The text of d in UTF-8 (cut at its first NUL), and the encoding
/// detect() found
pub fn to_utf8(d: &[u8]) -> (GString, &'static str) {
    let enc = detect(d);
    let (skip, from, unit): (usize, Option<&str>, usize) = match enc.as_bytes() {
        b"UTF-32LE" | b"UTF-32BE" => (4, Some(enc), 4),
        b"UTF-16LE" | b"UTF-16BE" => {
            ((d.starts_with(b"\xFF\xFE") || d.starts_with(b"\xFE\xFF")) as usize * 2, Some(enc), 2)
        }
        b"UTF-8 BOM" => (3, None, 1),
        b"Windows-1252" => (0, Some("WINDOWS-1252"), 1),
        _ => (0, None, 1),
    };
    let Some(from) = from else { return (make_valid(&d[skip..]), enc) };
    let rest = &d[skip..];
    let n = rest.len() / unit * unit;
    let mut out = convert(&rest[..n], from, true);
    if out.is_none() && unit == 1 {
        // Bytes Windows-1252 leaves undefined (0x81...): Latin-1 maps every byte
        out = convert(d, "ISO-8859-1", false);
    }
    if out.is_none() && unit == 2 && n >= 2 {
        // A cut surrogate pair at the end: drop the last unit
        out = convert(&rest[..n - 2], from, true);
    }
    (out.unwrap_or_else(|| make_valid(d)), enc)
}

/// The line ending most used in d: "Windows (CRLF)", "Mac (CR)" or "Unix (LF)"
pub fn line_ending_detect(d: &[u8]) -> &'static str {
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
        "Windows (CRLF)"
    } else if cr > lf && cr > crlf {
        "Mac (CR)"
    } else {
        "Unix (LF)"
    }
}

/// The line break d ends with ("" for none)
pub fn final_break(d: &[u8]) -> &'static str {
    match d {
        [.., b'\r', b'\n'] => "\r\n",
        [.., b'\n'] => "\n",
        [.., b'\r'] => "\r",
        _ => "",
    }
}

/// The line break of a line ending of line_ending_detect() ("\n" for None)
pub fn line_break(line_ending: Option<&[u8]>) -> &'static str {
    match line_ending {
        Some(b"Windows (CRLF)") => "\r\n",
        Some(b"Mac (CR)") => "\r",
        _ => "\n",
    }
}
