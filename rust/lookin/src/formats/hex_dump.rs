//! Hex dump formatting for the preview of binary files (src/formats/hex_dump.h)

use crate::glib;
use std::ffi::c_char;

const BYTES_PER_LINE: usize = 16;
const LINE_WIDTH: usize = 78;

/// The dump of data, offsets from base_offset
pub fn format(data: &[u8], base_offset: u64) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(data.len().div_ceil(BYTES_PER_LINE) * (LINE_WIDTH + 1) + 1);
    for (n, line) in data.chunks(BYTES_PER_LINE).enumerate() {
        let offset = base_offset.wrapping_add((n * BYTES_PER_LINE) as u64);
        out.extend_from_slice(format!("{offset:08x}  ").as_bytes());
        for i in 0..BYTES_PER_LINE {
            if i == BYTES_PER_LINE / 2 {
                out.push(b' ');
            }
            match line.get(i) {
                Some(&b) => out.extend_from_slice(&[DIGITS[(b >> 4) as usize], DIGITS[(b & 0x0f) as usize], b' ']),
                None => out.extend_from_slice(b"   "),
            }
        }
        out.extend_from_slice(b" |");
        for i in 0..BYTES_PER_LINE {
            out.push(match line.get(i) {
                Some(&b) if (0x20..0x7f).contains(&b) => b,
                Some(_) => b'.',
                None => b' ',
            });
        }
        out.extend_from_slice(b"|\n");
    }
    out
}

/// # Safety
/// `data` holds `len` bytes (or `len` is 0).
#[no_mangle]
pub unsafe extern "C" fn hex_dump_format(data: *const u8, len: usize, base_offset: u64) -> *mut c_char {
    let data = if len == 0 || data.is_null() { &[][..] } else { std::slice::from_raw_parts(data, len) };
    glib::strdup(&format(data, base_offset))
}
