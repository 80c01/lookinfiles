//! PNG encoding of an RGB picture (formats/png_encode.rs)

#![forbid(unsafe_code)]

use std::ffi::c_int;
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

/// zlib stream of the raw scanlines (filter byte 0, then R G B per pixel);
/// `data` holds height rows of stride bytes, each with width pixels
fn deflate_rows(data: &[u8], width: usize, height: usize, stride: usize, level: c_int) -> Option<Vec<u8>> {
    use gtk4::gio::prelude::ConverterExtManual;
    use gtk4::gio::{ConverterFlags, ConverterResult, ZlibCompressor, ZlibCompressorFormat};
    let conv = ZlibCompressor::new(ZlibCompressorFormat::Zlib, level.clamp(0, 9));
    let mut z = Vec::new();
    let mut row = vec![0u8; 1 + width * 3];
    let mut buf = vec![0u8; 64 * 1024];
    for y in 0..=height {
        let last = y == height;
        let mut in_len = 0;
        if !last {
            let src = &data[y * stride..];
            for x in 0..width {
                let p = u32::from_ne_bytes([src[x * 4], src[x * 4 + 1], src[x * 4 + 2], src[x * 4 + 3]]);
                row[1 + x * 3..4 + x * 3].copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            }
            in_len = row.len();
        }
        let mut pos = 0;
        loop {
            let flags = if last { ConverterFlags::INPUT_AT_END } else { ConverterFlags::NONE };
            let (res, read, written) = conv.convert(&row[pos..in_len], &mut buf[..], flags).ok()?;
            z.extend_from_slice(&buf[..written]);
            pos += read;
            // zlib keeps what it could not write yet: the next row (or the end) gets it out
            if res == ConverterResult::Finished || (!last && pos >= in_len) {
                break;
            }
        }
    }
    Some(z)
}

/// The PNG of an XRGB32 picture (cairo's RGB24: height rows of stride bytes),
/// None when the sizes do not fit the data
pub fn png_encode_xrgb32(data: &[u8], width: c_int, height: c_int, stride: c_int, level: c_int) -> Option<Vec<u8>> {
    if width <= 0 || height <= 0 || (stride as i64) < width as i64 * 4 {
        return None;
    }
    let (w, h, stride) = (width as usize, height as usize, stride as usize);
    if data.len() < (h - 1) * stride + w * 4 {
        return None;
    }
    let z = deflate_rows(data, w, h, stride, level)?;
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
    Some(out)
}
