//! Apache Parquet page decompression (src/formats/parquet_pages.h:
//! parquet_decompress, parquet_codec_supported): uncompressed, Snappy,
//! GZIP (GIO's zlib), LZ4 (Hadoop frames or a bare block), LZ4_RAW, and
//! ZSTD with libzstd (have_zstd).

use crate::formats::parquet_meta::parquet_codec_name;
use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

pub(crate) const UNCOMPRESSED: c_int = 0;
const SNAPPY: c_int = 1;
const GZIP: c_int = 2;
const LZ4: c_int = 5;
#[cfg(have_zstd)]
const ZSTD: c_int = 6;
const LZ4_RAW: c_int = 7;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
const ZLIB_FORMAT_GZIP: c_int = 1;
const CONVERTER_INPUT_AT_END: c_int = gtk4::gio::ffi::G_CONVERTER_INPUT_AT_END as c_int;
use gtk4::gio::ffi::G_CONVERTER_ERROR as CONVERTER_ERROR;
use gtk4::gio::ffi::G_CONVERTER_FINISHED as CONVERTER_FINISHED;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_zlib_decompressor_new(format: c_int) -> *mut c_void;
    fn g_converter_convert(converter: *mut c_void, inbuf: *const c_void, inbuf_size: usize, outbuf: *mut c_void, outbuf_size: usize, flags: c_int, bytes_read: *mut usize, bytes_written: *mut usize, error: *mut *mut c_void) -> c_int;
}

#[cfg(have_zstd)]
extern "C" {
    fn ZSTD_decompress(dst: *mut c_void, dst_capacity: usize, src: *const c_void, src_size: usize) -> usize;
    fn ZSTD_isError(code: usize) -> std::ffi::c_uint;
}

pub(crate) unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &[u8]) {
    let m = glib::cstring(message);
    g_set_error_literal(error, g_io_error_quark(), code, m.as_ptr());
}

fn snappy_decompress(input: &[u8], out: &mut [u8]) -> bool {
    let mut ip = 0usize;
    let mut ulen = 0u64;
    let mut shift = 0u32;
    loop {
        if ip >= input.len() || shift > 35 {
            return false;
        }
        let b = input[ip];
        ip += 1;
        ulen |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    if ulen != out.len() as u64 {
        return false;
    }
    let mut op = 0usize;
    while ip < input.len() {
        let tag = input[ip];
        ip += 1;
        let left = input.len() - ip;
        let (len, off);
        if tag & 3 == 0 {
            let mut len = (tag >> 2) as usize + 1;
            if len > 60 {
                let nb = len - 60;
                if left < nb {
                    return false;
                }
                len = 0;
                for i in 0..nb {
                    len |= (input[ip + i] as usize) << (8 * i);
                }
                len += 1;
                ip += nb;
            }
            if input.len() - ip < len || out.len() - op < len {
                return false;
            }
            out[op..op + len].copy_from_slice(&input[ip..ip + len]);
            ip += len;
            op += len;
            continue;
        }
        if tag & 3 == 1 {
            if left < 1 {
                return false;
            }
            len = ((tag >> 2) & 7) as usize + 4;
            off = ((tag >> 5) as usize) << 8 | input[ip] as usize;
            ip += 1;
        } else if tag & 3 == 2 {
            if left < 2 {
                return false;
            }
            len = (tag >> 2) as usize + 1;
            off = input[ip] as usize | (input[ip + 1] as usize) << 8;
            ip += 2;
        } else {
            if left < 4 {
                return false;
            }
            len = (tag >> 2) as usize + 1;
            off = u32::from_le_bytes([input[ip], input[ip + 1], input[ip + 2], input[ip + 3]]) as usize;
            ip += 4;
        }
        if off == 0 || off > op || out.len() - op < len {
            return false;
        }
        for _ in 0..len {
            out[op] = out[op - off]; // copies may overlap
            op += 1;
        }
    }
    op == out.len()
}

/// One LZ4 block into out: the bytes written
fn lz4_block(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let end = input.len();
    let mut ip = 0usize;
    let mut op = 0usize;
    let more = |ip: &mut usize, n: &mut usize| -> Option<()> {
        loop {
            if *ip >= end {
                return None;
            }
            let b = input[*ip];
            *ip += 1;
            *n += b as usize;
            if b != 255 {
                return Some(());
            }
        }
    };
    while ip < end {
        let token = input[ip];
        ip += 1;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            more(&mut ip, &mut lit)?;
        }
        if end - ip < lit || out.len() - op < lit {
            return None;
        }
        out[op..op + lit].copy_from_slice(&input[ip..ip + lit]);
        ip += lit;
        op += lit;
        if ip == end {
            break; // the last sequence has only literals
        }
        if end - ip < 2 {
            return None;
        }
        let off = input[ip] as usize | (input[ip + 1] as usize) << 8;
        ip += 2;
        let mut matched = (token & 15) as usize;
        if matched == 15 {
            more(&mut ip, &mut matched)?;
        }
        matched += 4;
        if off == 0 || off > op || out.len() - op < matched {
            return None;
        }
        for _ in 0..matched {
            out[op] = out[op - off];
            op += 1;
        }
    }
    Some(op)
}

/// The old LZ4 codec: Hadoop frames (big-endian sizes before each block),
/// or a bare block from writers that did not frame it
fn lz4_hadoop(input: &[u8], out: &mut [u8]) -> bool {
    let mut ip = 0usize;
    let mut op = 0usize;
    while input.len() - ip >= 8 && op < out.len() {
        let ulen = u32::from_be_bytes([input[ip], input[ip + 1], input[ip + 2], input[ip + 3]]) as usize;
        let clen = u32::from_be_bytes([input[ip + 4], input[ip + 5], input[ip + 6], input[ip + 7]]) as usize;
        ip += 8;
        if clen > input.len() - ip || ulen > out.len() - op {
            op = usize::MAX;
            break;
        }
        match lz4_block(&input[ip..ip + clen], &mut out[op..op + ulen]) {
            Some(got) if got == ulen => {}
            _ => {
                op = usize::MAX;
                break;
            }
        }
        ip += clen;
        op += ulen;
    }
    if op == out.len() && ip == input.len() {
        return true;
    }
    lz4_block(input, out) == Some(out.len())
}

unsafe fn gzip_decompress(input: &[u8], out: &mut [u8]) -> bool {
    let conv = g_zlib_decompressor_new(ZLIB_FORMAT_GZIP);
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    let mut ok = false;
    let mut spare = 0u8; // output once the page is full: anything written there is too much
    loop {
        let (mut read, mut written) = (0usize, 0usize);
        let full = out_pos == out.len();
        let (buf, cap) = if full { (&mut spare as *mut u8, 1) } else { (out.as_mut_ptr().add(out_pos), out.len() - out_pos) };
        let res = g_converter_convert(conv, input.as_ptr().add(in_pos).cast(), input.len() - in_pos, buf.cast(), cap, CONVERTER_INPUT_AT_END, &mut read, &mut written, null_mut());
        in_pos += read;
        if full && written > 0 {
            break;
        }
        out_pos += written;
        if res == CONVERTER_FINISHED {
            ok = out_pos == out.len();
            break;
        }
        if res == CONVERTER_ERROR || (read == 0 && written == 0) {
            break;
        }
    }
    glib::g_object_unref(conv);
    ok
}

/// TRUE if this build decompresses the codec
pub extern "C" fn parquet_codec_supported(codec: c_int) -> Gboolean {
    match codec {
        UNCOMPRESSED | SNAPPY | GZIP | LZ4 | LZ4_RAW => 1,
        #[cfg(have_zstd)]
        ZSTD => 1,
        _ => 0,
    }
}

/// Decompresses input into all of out; false with error set otherwise
pub(crate) unsafe fn decompress(codec: c_int, input: &[u8], out: &mut [u8], error: *mut *mut c_void) -> bool {
    let ok = match codec {
        UNCOMPRESSED => {
            let ok = input.len() == out.len();
            if ok {
                out.copy_from_slice(input);
            }
            ok
        }
        SNAPPY => snappy_decompress(input, out),
        GZIP => gzip_decompress(input, out),
        LZ4 => lz4_hadoop(input, out),
        LZ4_RAW => lz4_block(input, out) == Some(out.len()),
        #[cfg(have_zstd)]
        ZSTD => {
            let n = ZSTD_decompress(out.as_mut_ptr().cast(), out.len(), input.as_ptr().cast(), input.len());
            ZSTD_isError(n) == 0 && n == out.len()
        }
        _ => {
            unsupported(codec, error);
            return false;
        }
    };
    if !ok {
        corrupt_codec(codec, error);
    }
    ok
}

unsafe fn codec_name(codec: c_int) -> &'static [u8] {
    CStr::from_ptr(parquet_codec_name(codec)).to_bytes()
}

/// "%s compression is not supported"
pub(crate) unsafe fn unsupported(codec: c_int, error: *mut *mut c_void) {
    // TRANSLATORS: %s is a compression codec, e.g. "BROTLI"
    set_error(error, IO_ERROR_NOT_SUPPORTED, &glib::printf_s(&tr("%s compression is not supported"), codec_name(codec)));
}

/// "corrupt %s data"
pub(crate) unsafe fn corrupt_codec(codec: c_int, error: *mut *mut c_void) {
    set_error(error, IO_ERROR_INVALID_DATA, &glib::printf_s(&tr("corrupt %s data"), codec_name(codec)));
}

/// # Safety
/// `input` holds in_len bytes, `out` out_len; `error` NULL or a GError
/// location.
pub unsafe extern "C" fn parquet_decompress(codec: c_int, input: *const u8, in_len: usize, out: *mut u8, out_len: usize, error: *mut *mut c_void) -> Gboolean {
    let input = if in_len == 0 { &[][..] } else { std::slice::from_raw_parts(input, in_len) };
    let out = if out_len == 0 { &mut [][..] } else { std::slice::from_raw_parts_mut(out, out_len) };
    decompress(codec, input, out, error) as Gboolean
}
