//! PNG encoding of an RGB picture (src/formats/png_encode.h)

use crate::glib;
use std::ffi::{c_int, c_void};
use std::sync::OnceLock;

/// Level for pictures that only live until they are shown: fast, a bit larger
pub const PNG_ENCODE_FAST: c_int = 1;

/// CRC-32 of PNG chunks (ISO 3309, as zlib's crc32)
fn crc_table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, e) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *e = c;
        }
        t
    })
}

fn crc(buf: &[u8]) -> u32 {
    let t = crc_table();
    !buf.iter().fold(0xFFFF_FFFFu32, |c, &b| t[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
}

/// One chunk: length, type, data, CRC of type and data
fn put_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let c = crc(&out[start..]);
    out.extend_from_slice(&c.to_be_bytes());
}

const ZLIB_FORMAT_ZLIB: c_int = 0;
const CONVERTER_NO_FLAGS: c_int = gtk4::gio::ffi::G_CONVERTER_NO_FLAGS as c_int;
const CONVERTER_INPUT_AT_END: c_int = gtk4::gio::ffi::G_CONVERTER_INPUT_AT_END as c_int;
use gtk4::gio::ffi::G_CONVERTER_ERROR as CONVERTER_ERROR;
use gtk4::gio::ffi::G_CONVERTER_FINISHED as CONVERTER_FINISHED;

extern "C" {
    fn g_zlib_compressor_new(format: c_int, level: c_int) -> *mut c_void;
    fn g_converter_convert(
        conv: *mut c_void,
        inbuf: *const c_void,
        inbuf_size: usize,
        outbuf: *mut c_void,
        outbuf_size: usize,
        flags: c_int,
        read: *mut usize,
        written: *mut usize,
        error: *mut *mut c_void,
    ) -> c_int;
}

/// zlib stream of the raw scanlines (filter byte 0, then R G B per pixel)
///
/// # Safety
/// `data` holds height rows of stride bytes, each with width pixels.
unsafe fn deflate_rows(data: *const u8, width: usize, height: usize, stride: usize, level: c_int) -> Option<Vec<u8>> {
    let conv = g_zlib_compressor_new(ZLIB_FORMAT_ZLIB, level.clamp(0, 9));
    let mut z = Vec::new();
    let mut row = vec![0u8; 1 + width * 3];
    let mut buf = vec![0u8; 64 * 1024];
    let mut ok = true;
    for y in 0..=height {
        let last = y == height;
        let mut in_len = 0;
        if !last {
            let src = data.add(y * stride);
            for x in 0..width {
                let p = (src.add(x * 4) as *const u32).read_unaligned();
                row[1 + x * 3..4 + x * 3].copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            }
            in_len = row.len();
        }
        let mut pos = 0;
        loop {
            let (mut read, mut written) = (0, 0);
            let mut error = std::ptr::null_mut();
            let flags = if last { CONVERTER_INPUT_AT_END } else { CONVERTER_NO_FLAGS };
            let res = g_converter_convert(conv, row.as_ptr().add(pos).cast(), in_len - pos, buf.as_mut_ptr().cast(), buf.len(), flags, &mut read, &mut written, &mut error);
            if res == CONVERTER_ERROR {
                if !error.is_null() {
                    glib::g_error_free(error);
                }
                ok = false;
                break;
            }
            z.extend_from_slice(&buf[..written]);
            pos += read;
            // zlib keeps what it could not write yet: the next row (or the end) gets it out
            if res == CONVERTER_FINISHED || (!last && pos >= in_len) {
                break;
            }
        }
        if !ok {
            break;
        }
    }
    glib::g_object_unref(conv);
    ok.then_some(z)
}

/// # Safety
/// `data` is NULL or holds height rows of stride bytes.
pub unsafe extern "C" fn png_encode_xrgb32(data: *const u8, width: c_int, height: c_int, stride: c_int, level: c_int) -> *mut c_void {
    if data.is_null() || width <= 0 || height <= 0 || (stride as i64) < width as i64 * 4 {
        return std::ptr::null_mut();
    }
    let Some(z) = deflate_rows(data, width as usize, height as usize, stride as usize, level) else { return std::ptr::null_mut() };
    let mut out = Vec::with_capacity(z.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n']);
    let mut ihdr = [0u8; 13];
    ihdr[..4].copy_from_slice(&(width as u32).to_be_bytes());
    ihdr[4..8].copy_from_slice(&(height as u32).to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 2; // RGB; deflate, adaptive filtering, not interlaced: 0
    put_chunk(&mut out, b"IHDR", &ihdr);
    put_chunk(&mut out, b"IDAT", &z);
    put_chunk(&mut out, b"IEND", &[]);
    glib::bytes_new(&out)
}
