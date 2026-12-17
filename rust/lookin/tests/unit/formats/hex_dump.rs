//! hex_dump: hex dump of binary content.

use crate::support::{owned, Suite};
use lookin::formats::hex_dump::hex_dump_format;

pub const SUITE: Suite = Suite {
    name: "hex_dump",
    display: false,
    cases: &[
        ("empty", empty),
        ("full_line", full_line),
        ("partial_last_line_is_padded", partial_last_line_is_padded),
        ("base_offset", base_offset),
        ("non_ascii_is_valid_utf8", non_ascii_is_valid_utf8),
    ],
    ..Suite::BASE
};

// src/formats/hex_dump.h
const HEX_DUMP_ASCII_COLUMN: usize = 60; // character index of the opening '|'
const HEX_DUMP_LINE_WIDTH: usize = 78; // characters per line, without '\n'

fn dump(data: &[u8], base: u64) -> String {
    let p = if data.is_empty() { std::ptr::null() } else { data.as_ptr() };
    // SAFETY: p is NULL (len 0) or holds len bytes; the result is handed over
    unsafe { owned(hex_dump_format(p, data.len(), base)) }.unwrap()
}

/// The dump as bytes, for those that may not be UTF-8
fn dump_bytes(data: &[u8], base: u64) -> Vec<u8> {
    // SAFETY: data holds len bytes; the result is a g_malloc'd C string
    unsafe {
        let p = hex_dump_format(data.as_ptr(), data.len(), base);
        let v = std::ffi::CStr::from_ptr(p).to_bytes().to_vec();
        glib::ffi::g_free(p.cast());
        v
    }
}

fn empty() {
    assert_eq!(dump(&[], 0), "");
}

fn full_line() {
    let data: [u8; 16] = [0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let s = dump(&data, 0);
    assert_eq!(s, "00000000  7f 45 4c 46 02 01 01 00  00 00 00 00 00 00 00 00  |.ELF............|\n");
    assert_eq!(s.len(), HEX_DUMP_LINE_WIDTH + 1);
    assert_eq!(s.as_bytes()[HEX_DUMP_ASCII_COLUMN], b'|');
}

fn partial_last_line_is_padded() {
    let s = dump(b"0123456789abcdefXYZ", 0); // without the NUL
    assert_eq!(
        s,
        "00000000  30 31 32 33 34 35 36 37  38 39 61 62 63 64 65 66  |0123456789abcdef|\n\
         00000010  58 59 5a                                          |XYZ             |\n"
    );
    let lines: Vec<&str> = s.split('\n').collect();
    assert_eq!(lines[0].len(), HEX_DUMP_LINE_WIDTH);
    assert_eq!(lines[1].len(), HEX_DUMP_LINE_WIDTH);
    assert_eq!(lines[1].as_bytes()[HEX_DUMP_ASCII_COLUMN], b'|');
}

fn base_offset() {
    assert!(dump(&[0xff], 0x12345670).starts_with("12345670  ff "));
}

fn non_ascii_is_valid_utf8() {
    let data: Vec<u8> = (0..=255u8).collect();
    let s = dump_bytes(&data, 0);
    let s = std::str::from_utf8(&s).expect("valid UTF-8");
    // Line 0x80..0x8f: only dots in the ASCII column
    let lines: Vec<&str> = s.split('\n').collect();
    assert!(lines[8].ends_with("|................|"));
    assert!(lines[4].ends_with("|@ABCDEFGHIJKLMNO|"));
}
