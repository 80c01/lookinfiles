//! Apache Parquet page decompression (formats/parquet_pages.rs:
//! parquet_decompress, parquet_codec_supported): uncompressed, Snappy,
//! GZIP (GIO's zlib), LZ4 (Hadoop frames or a bare block), LZ4_RAW, and
//! ZSTD with libzstd (have_zstd).

use crate::core::parse_error::ParseError;
use crate::formats::parquet_meta::parquet_codec_name;
use crate::gettext::tr;
use crate::glib;
use gtk4::gio::{IOErrorEnum, ZlibCompressorFormat};

pub(crate) const UNCOMPRESSED: i32 = 0;
const SNAPPY: i32 = 1;
const GZIP: i32 = 2;
const LZ4: i32 = 5;
#[cfg(have_zstd)]
const ZSTD: i32 = 6;
const LZ4_RAW: i32 = 7;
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
    lz4_block_at(input, out, 0)
}

/// One LZ4 block into out from start, what is before being its past: where
/// it ends
fn lz4_block_at(input: &[u8], out: &mut [u8], start: usize) -> Option<usize> {
    let end = input.len();
    let mut ip = 0usize;
    let mut op = start;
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

/// Inflates input into out: the bytes written, None when they do not fit
fn inflate(format: ZlibCompressorFormat, input: &[u8], out: &mut [u8]) -> Option<usize> {
    use gtk4::gio::prelude::ConverterExtManual;
    use gtk4::gio::{ConverterFlags, ConverterResult, ZlibDecompressor};
    let conv = ZlibDecompressor::new(format);
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    let mut spare = [0u8; 1]; // output once the page is full: anything written there is too much
    loop {
        let full = out_pos == out.len();
        let buf: &mut [u8] = if full { &mut spare[..] } else { &mut out[out_pos..] };
        let Ok((res, read, written)) = conv.convert(&input[in_pos..], buf, ConverterFlags::INPUT_AT_END) else {
            return None;
        };
        in_pos += read;
        if full && written > 0 {
            return None;
        }
        out_pos += written;
        if res == ConverterResult::Finished {
            return Some(out_pos);
        }
        if read == 0 && written == 0 {
            return None;
        }
    }
}

fn gzip_decompress(input: &[u8], out: &mut [u8]) -> bool {
    inflate(ZlibCompressorFormat::Gzip, input, out) == Some(out.len())
}

#[cfg(have_zstd)]
fn zstd_decompress(input: &[u8], out: &mut [u8]) -> Option<usize> {
    // SAFETY: out holds out.len() bytes of room, input input.len() bytes
    unsafe {
        let n = ZSTD_decompress(out.as_mut_ptr().cast(), out.len(), input.as_ptr().cast(), input.len());
        (ZSTD_isError(n) == 0).then_some(n)
    }
}

/// true if this build decompresses the codec
pub fn parquet_codec_supported(codec: i32) -> bool {
    match codec {
        UNCOMPRESSED | SNAPPY | GZIP | LZ4 | LZ4_RAW => true,
        #[cfg(have_zstd)]
        ZSTD => true,
        _ => false,
    }
}

/// Decompresses input into all of out, or says why it cannot
pub fn parquet_decompress(codec: i32, input: &[u8], out: &mut [u8]) -> Result<(), gtk4::glib::Error> {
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
        ZSTD => zstd_decompress(input, out) == Some(out.len()),
        _ => return Err(unsupported(codec)),
    };
    if ok {
        Ok(())
    } else {
        Err(corrupt_codec(codec))
    }
}

/// "%s compression is not supported"
pub(crate) fn unsupported(codec: i32) -> gtk4::glib::Error {
    io_error(
        IOErrorEnum::NotSupported,
        // TRANSLATORS: %s is a compression codec, e.g. "BROTLI"
        &glib::printf_s(&tr("%s compression is not supported"), parquet_codec_name(codec).as_bytes()),
    )
}

/// "corrupt %s data"
pub(crate) fn corrupt_codec(codec: i32) -> gtk4::glib::Error {
    io_error(IOErrorEnum::InvalidData, &glib::printf_s(&tr("corrupt %s data"), parquet_codec_name(codec).as_bytes()))
}

/// How the blocks of the other data files are packed
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockCodec {
    /// Deflate alone, without the header of zlib
    Deflate,
    Snappy,
    /// A block, its size told elsewhere
    Lz4Block,
    /// A frame, with its header
    Lz4Frame,
    Zstd,
}

impl BlockCodec {
    pub fn name(self) -> &'static str {
        match self {
            BlockCodec::Deflate => "DEFLATE",
            BlockCodec::Snappy => "SNAPPY",
            BlockCodec::Lz4Block | BlockCodec::Lz4Frame => "LZ4",
            BlockCodec::Zstd => "ZSTD",
        }
    }
}

/// An LZ4 frame into out: the bytes written
fn lz4_frame(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(input.get(at..at + 4)?.try_into().ok()?));
    if u32_at(0)? != 0x184D_2204 {
        return None;
    }
    let flags = *input.get(4)?;
    let (block_sums, sized, dictionary) = (flags & 0x10 != 0, flags & 8 != 0, flags & 1 != 0);
    let mut at = 7 + if sized { 8 } else { 0 } + if dictionary { 4 } else { 0 };
    let mut done = 0;
    loop {
        let size = u32_at(at)?;
        at += 4;
        if size == 0 {
            return Some(done);
        }
        let plain = size & 0x8000_0000 != 0;
        let block = input.get(at..at.checked_add((size & 0x7FFF_FFFF) as usize)?)?;
        at += block.len() + if block_sums { 4 } else { 0 };
        if plain {
            out.get_mut(done..done + block.len())?.copy_from_slice(block);
            done += block.len();
        } else {
            done = lz4_block_at(block, out, done)?;
        }
    }
}

/// The unpacked bytes of a block, at most max
pub fn unpack_block(codec: BlockCodec, input: &[u8], max: usize) -> Result<Vec<u8>, ParseError> {
    let mut out = Vec::new();
    let done = match codec {
        BlockCodec::Snappy => {
            // Its size is at its start, 7 bits a byte
            let mut size = 0usize;
            for (i, &b) in input.iter().take(5).enumerate() {
                size |= ((b & 0x7f) as usize) << (7 * i);
                if b & 0x80 == 0 {
                    break;
                }
            }
            if size <= max {
                out = vec![0; size];
            }
            (size <= max && snappy_decompress(input, &mut out)).then_some(size)
        }
        _ => {
            out = vec![0; max]; // (pages of zeroes: not written before they are used)
            match codec {
                BlockCodec::Deflate => inflate(ZlibCompressorFormat::Raw, input, &mut out),
                BlockCodec::Lz4Block => lz4_block(input, &mut out),
                BlockCodec::Lz4Frame => lz4_frame(input, &mut out),
                #[cfg(have_zstd)]
                BlockCodec::Zstd => zstd_decompress(input, &mut out),
                _ => {
                    return Err(glib::lossy(&glib::printf_s(
                        &tr("%s compression is not supported"),
                        codec.name().as_bytes(),
                    ))
                    .into())
                }
            }
        }
    };
    let done = done.ok_or_else(|| glib::lossy(&glib::printf_s(&tr("corrupt %s data"), codec.name().as_bytes())))?;
    out.truncate(done);
    Ok(out)
}
