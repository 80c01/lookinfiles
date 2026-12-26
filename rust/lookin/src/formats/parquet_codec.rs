//! Apache Parquet page decompression (formats/parquet_pages.rs:
//! parquet_decompress, parquet_codec_supported): uncompressed, Snappy,
//! GZIP (GIO's zlib), LZ4 (Hadoop frames or a bare block), LZ4_RAW, and
//! ZSTD with libzstd (have_zstd).

use crate::formats::parquet_meta::parquet_codec_name;
use crate::gettext::tr;
use crate::glib;
use gtk4::gio::IOErrorEnum;
use std::ffi::c_int;

pub(crate) const UNCOMPRESSED: c_int = 0;
const SNAPPY: c_int = 1;
const GZIP: c_int = 2;
const LZ4: c_int = 5;
#[cfg(have_zstd)]
const ZSTD: c_int = 6;
const LZ4_RAW: c_int = 7;
#[cfg(have_zstd)]
extern "C" {
    fn ZSTD_decompress(
        dst: *mut std::ffi::c_void,
        dst_capacity: usize,
        src: *const std::ffi::c_void,
        src_size: usize,
    ) -> usize;
    fn ZSTD_isError(code: usize) -> std::ffi::c_uint;
}

/// A GIO error of a code and a message (bytes of UTF-8)
pub(crate) fn io_error(code: IOErrorEnum, message: &[u8]) -> gtk4::glib::Error {
    gtk4::glib::Error::new(code, &String::from_utf8_lossy(glib::until_nul(message)))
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
            off = (((tag >> 5) as usize) << 8) | input[ip] as usize;
            ip += 1;
        } else if tag & 3 == 2 {
            if left < 2 {
                return false;
            }
            len = (tag >> 2) as usize + 1;
            off = input[ip] as usize | ((input[ip + 1] as usize) << 8);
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
        let off = input[ip] as usize | ((input[ip + 1] as usize) << 8);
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

fn gzip_decompress(input: &[u8], out: &mut [u8]) -> bool {
    use gtk4::gio::prelude::ConverterExtManual;
    use gtk4::gio::{ConverterFlags, ConverterResult, ZlibCompressorFormat, ZlibDecompressor};
    let conv = ZlibDecompressor::new(ZlibCompressorFormat::Gzip);
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    let mut spare = [0u8; 1]; // output once the page is full: anything written there is too much
    loop {
        let full = out_pos == out.len();
        let buf: &mut [u8] = if full { &mut spare[..] } else { &mut out[out_pos..] };
        let Ok((res, read, written)) = conv.convert(&input[in_pos..], buf, ConverterFlags::INPUT_AT_END) else {
            return false;
        };
        in_pos += read;
        if full && written > 0 {
            return false;
        }
        out_pos += written;
        if res == ConverterResult::Finished {
            return out_pos == out.len();
        }
        if read == 0 && written == 0 {
            return false;
        }
    }
}

#[cfg(have_zstd)]
fn zstd_decompress(input: &[u8], out: &mut [u8]) -> bool {
    // SAFETY: out holds out.len() bytes of room, input input.len() bytes
    unsafe {
        let n = ZSTD_decompress(out.as_mut_ptr().cast(), out.len(), input.as_ptr().cast(), input.len());
        ZSTD_isError(n) == 0 && n == out.len()
    }
}

/// TRUE if this build decompresses the codec
pub fn parquet_codec_supported(codec: c_int) -> bool {
    match codec {
        UNCOMPRESSED | SNAPPY | GZIP | LZ4 | LZ4_RAW => true,
        #[cfg(have_zstd)]
        ZSTD => true,
        _ => false,
    }
}

/// Decompresses input into all of out, or says why it cannot
pub fn parquet_decompress(codec: c_int, input: &[u8], out: &mut [u8]) -> Result<(), gtk4::glib::Error> {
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
        ZSTD => zstd_decompress(input, out),
        _ => return Err(unsupported(codec)),
    };
    if ok {
        Ok(())
    } else {
        Err(corrupt_codec(codec))
    }
}

/// "%s compression is not supported"
pub(crate) fn unsupported(codec: c_int) -> gtk4::glib::Error {
    io_error(
        IOErrorEnum::NotSupported,
        // TRANSLATORS: %s is a compression codec, e.g. "BROTLI"
        &glib::printf_s(&tr("%s compression is not supported"), parquet_codec_name(codec).to_bytes()),
    )
}

/// "corrupt %s data"
pub(crate) fn corrupt_codec(codec: c_int) -> gtk4::glib::Error {
    io_error(IOErrorEnum::InvalidData, &glib::printf_s(&tr("corrupt %s data"), parquet_codec_name(codec).to_bytes()))
}
