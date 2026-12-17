//! text_encoding: the encoding and line endings of a text.

use crate::support::{borrowed, Suite};
use lookin::core::text_encoding::{text_encoding_detect, text_encoding_to_utf8, text_final_break, text_line_break, text_line_ending_detect};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "text_encoding",
    display: false,
    cases: &[
        ("utf8", utf8),
        ("utf16", utf16),
        ("legacy", legacy),
        ("line_ending", line_ending),
        ("final_break", final_break),
        ("line_break", line_break),
    ],
    ..Suite::BASE
};

/// The text as UTF-8 and its encoding
fn decode(data: &[u8]) -> (Vec<u8>, String) {
    let mut enc: *const c_char = std::ptr::null();
    // SAFETY: data holds len bytes; the text handed over, the encoding static
    unsafe {
        let p = text_encoding_to_utf8(data.as_ptr().cast(), data.len(), &mut enc);
        let s = std::ffi::CStr::from_ptr(p).to_bytes().to_vec();
        glib::ffi::g_free(p.cast());
        (s, borrowed(enc).unwrap().to_string())
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: a static string
    unsafe { borrowed(p) }
}

fn ending(data: Option<&[u8]>, len: usize) -> Option<&'static str> {
    // SAFETY: NULL or len bytes
    s(unsafe { text_line_ending_detect(data.map_or(std::ptr::null(), |d| d.as_ptr().cast()), len) })
}

fn final_of(data: Option<&[u8]>, len: usize) -> Option<&'static str> {
    // SAFETY: NULL or len bytes
    s(unsafe { text_final_break(data.map_or(std::ptr::null(), |d| d.as_ptr().cast()), len) })
}

fn utf8() {
    let (t, enc) = decode(b"caf\xC3\xA9");
    assert_eq!(enc, "UTF-8");
    assert_eq!(t, "café".as_bytes());
    let (t, enc) = decode(b"\xEF\xBB\xBFhi");
    assert_eq!(enc, "UTF-8 BOM");
    assert_eq!(t, b"hi");
    // A character cut by the end of the data is still UTF-8
    // SAFETY: 4 bytes
    assert_eq!(s(unsafe { text_encoding_detect(b"abc\xC3".as_ptr(), 4) }), Some("UTF-8"));
}

fn utf16() {
    let (t, enc) = decode(b"\xFF\xFEh\0\xE9\0");
    assert_eq!(enc, "UTF-16LE");
    assert_eq!(t, "hé".as_bytes());
    let (t, enc) = decode(b"\xFE\xFF\0h\0i");
    assert_eq!(enc, "UTF-16BE");
    assert_eq!(t, b"hi");
    // Without a mark
    let (t, enc) = decode(b"h\0e\0l\0l\0o\0 \0w\0o\0r\0l\0d\0");
    assert_eq!(enc, "UTF-16LE");
    assert_eq!(t, b"hello world");
    // Odd length: the cut unit is dropped
    let (t, _) = decode(b"\xFF\xFEh\0i\0x");
    assert_eq!(t, b"hi");
}

fn legacy() {
    let (t, enc) = decode(b"caf\xE9 \x80 \x93q\x94");
    assert_eq!(enc, "Windows-1252");
    assert_eq!(t, "café € “q”".as_bytes());
    // Undefined in Windows-1252: Latin-1
    let (t, _) = decode(b"a\x81\xE9");
    assert!(std::str::from_utf8(&t).is_ok());
}

fn line_ending() {
    assert_eq!(ending(Some(b"a\nb\n"), 4), Some("Unix (LF)"));
    assert_eq!(ending(Some(b"a\r\nb\r\n"), 6), Some("Windows (CRLF)"));
    assert_eq!(ending(Some(b"a\rb\r"), 4), Some("Mac (CR)"));
    assert_eq!(ending(Some(b"no break"), 8), Some("Unix (LF)"));
    assert_eq!(ending(Some(b""), 0), Some("Unix (LF)"));
    assert_eq!(ending(None, 0), Some("Unix (LF)"));
    // Mixed: the most frequent wins, ties go to LF
    assert_eq!(ending(Some(b"a\r\nb\r\nc\n"), 9), Some("Windows (CRLF)"));
    assert_eq!(ending(Some(b"a\r\nb\n"), 5), Some("Unix (LF)"));
    // A CR LF pair cut by the end of the data counts as CR
    assert_eq!(ending(Some(b"a\r\n"), 2), Some("Mac (CR)"));
}

fn final_break() {
    assert_eq!(final_of(Some(b"a\nb\n"), 4), Some("\n"));
    assert_eq!(final_of(Some(b"a\r\n"), 3), Some("\r\n"));
    assert_eq!(final_of(Some(b"a\r"), 2), Some("\r"));
    assert_eq!(final_of(Some(b"\n"), 1), Some("\n"));
    assert_eq!(final_of(Some(b"a\n\n"), 3), Some("\n"));
    assert_eq!(final_of(Some(b"a"), 1), Some(""));
    assert_eq!(final_of(Some(b""), 0), Some(""));
    assert_eq!(final_of(None, 0), Some(""));
}

fn line_break() {
    // SAFETY: C strings or NULL
    unsafe {
        assert_eq!(s(text_line_break(c"Windows (CRLF)".as_ptr())), Some("\r\n"));
        assert_eq!(s(text_line_break(c"Mac (CR)".as_ptr())), Some("\r"));
        assert_eq!(s(text_line_break(c"Unix (LF)".as_ptr())), Some("\n"));
        assert_eq!(s(text_line_break(std::ptr::null())), Some("\n"));
    }
}
