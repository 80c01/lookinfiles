//! Font file details for the preview: TrueType / OpenType, collections,
//! WOFF and WOFF2 (src/formats/font_info.h)

use crate::gettext::tr;
use crate::glib::{self, strdup};
use std::borrow::Cow;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const MAX_FONT_FILE: usize = 32 * 1024 * 1024;
const IO_ERROR_INVALID_DATA: c_int = 35;
const OTTO: u32 = 0x4F54544F;

/// FontInfo
#[repr(C)]
pub struct FontInfo {
    pub format: *mut c_char,
    pub family: *mut c_char,
    pub style: *mut c_char,
    pub full_name: *mut c_char,
    pub version: *mut c_char,
    pub designer: *mut c_char,
    pub manufacturer: *mut c_char,
    pub copyright: *mut c_char,
    pub license: *mut c_char,
    pub license_url: *mut c_char,
    pub n_glyphs: c_uint,
    pub n_fonts: c_uint,
    pub weight: c_uint,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_zlib_decompressor_new(format: c_int) -> *mut c_void;
    fn g_converter_convert(
        converter: *mut c_void,
        inbuf: *const c_void,
        inbuf_size: usize,
        outbuf: *mut c_void,
        outbuf_size: usize,
        flags: c_int,
        bytes_read: *mut usize,
        bytes_written: *mut usize,
        error: *mut *mut c_void,
    ) -> c_int;
    fn g_object_unref(object: *mut c_void);
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_query_info(file: *mut c_void, attributes: *const c_char, flags: c_int, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_file_info_get_size(info: *mut c_void) -> i64;
    fn g_file_load_contents(
        file: *mut c_void,
        cancellable: *mut c_void,
        contents: *mut *mut c_char,
        length: *mut usize,
        etag_out: *mut *mut c_char,
        error: *mut *mut c_void,
    ) -> glib::Gboolean;
}

fn be16(p: &[u8]) -> u32 {
    u16::from_be_bytes([p[0], p[1]]) as u32
}

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

/// A zlib-compressed WOFF table of out_len bytes
fn inflate_table(src: &[u8], out_len: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; out_len + 1];
    let (mut read, mut written) = (0usize, 0usize);
    // SAFETY: a new decompressor; the buffers hold the sizes given
    let r = unsafe {
        let dec = g_zlib_decompressor_new(0); // G_ZLIB_COMPRESSOR_FORMAT_ZLIB
        let r = g_converter_convert(dec, src.as_ptr().cast(), src.len(), buf.as_mut_ptr().cast(), buf.len(), 1, &mut read, &mut written, null_mut());
        g_object_unref(dec);
        r
    };
    // G_CONVERTER_CONVERTED, G_CONVERTER_FINISHED
    if !(r == 1 || r == 2) || written != out_len {
        return None;
    }
    buf.truncate(written);
    Some(buf)
}

/// A table of the font at offset base (sfnt) or of a WOFF file
fn find_table<'a>(data: &'a [u8], base: usize, woff: bool, tag: &[u8; 4]) -> Option<Cow<'a, [u8]>> {
    let len = data.len();
    if woff {
        if len < 44 {
            return None;
        }
        for i in 0..be16(&data[12..]) as usize {
            let e = 44 + i * 20;
            if e + 20 > len {
                return None;
            }
            if &data[e..e + 4] != tag {
                continue;
            }
            let (off, comp, orig) = (be32(&data[e + 4..]) as usize, be32(&data[e + 8..]) as usize, be32(&data[e + 12..]) as usize);
            if off + comp > len || orig > MAX_FONT_FILE {
                return None;
            }
            if comp == orig {
                return data.get(off..off + orig).map(Cow::Borrowed);
            }
            return inflate_table(&data[off..off + comp], orig).map(Cow::Owned);
        }
        return None;
    }
    if base + 12 > len {
        return None;
    }
    for i in 0..be16(&data[base + 4..]) as usize {
        let e = base + 12 + i * 16;
        if e + 16 > len {
            return None;
        }
        if &data[e..e + 4] == tag {
            let (off, tlen) = (be32(&data[e + 8..]) as usize, be32(&data[e + 12..]) as usize);
            if off + tlen > len {
                return None;
            }
            return Some(Cow::Borrowed(&data[off..off + tlen]));
        }
    }
    None
}

/// A name record as UTF-8: Windows (UTF-16BE) or Macintosh Roman (ASCII part)
fn decode_name(platform: u32, p: &[u8]) -> Vec<u8> {
    if platform == 3 || platform == 0 {
        let mut s = String::new();
        let n = p.len();
        let mut i = 0;
        while i + 1 < n {
            let mut c = be16(&p[i..]);
            if (0xD800..=0xDBFF).contains(&c) && i + 3 < n {
                let lo = be16(&p[i + 2..]);
                c = 0x10000u32.wrapping_add((c - 0xD800) << 10).wrapping_add(lo.wrapping_sub(0xDC00));
                i += 2;
            }
            if let Some(ch) = char::from_u32(c) {
                s.push(ch);
            }
            i += 2;
        }
        return s.into_bytes();
    }
    glib::make_valid(p)
}

/// Name ID from the 'name' table: Windows English first, then any Unicode
/// or Macintosh English record
fn get_name(t: &[u8], id: u32) -> Option<Vec<u8>> {
    if t.len() < 6 {
        return None;
    }
    let (count, strings) = (be16(&t[2..]) as usize, be16(&t[4..]) as usize);
    let mut best = None;
    let mut best_score = 0;
    for i in 0..count {
        let r = 6 + i * 12;
        if r + 12 > t.len() {
            break;
        }
        let (platform, language, name_id) = (be16(&t[r..]), be16(&t[r + 4..]), be16(&t[r + 6..]));
        if name_id != id {
            continue;
        }
        let score = match (platform, language) {
            (3, 0x0409) => 3,
            (3 | 0, _) => 2,
            (1, 0) => 1,
            _ => 0,
        };
        if score > best_score {
            best_score = score;
            best = Some(r);
        }
    }
    let r = best?;
    let n = be16(&t[r + 8..]) as usize;
    let off = strings + be16(&t[r + 10..]) as usize;
    let raw = t.get(off..off + n)?;
    let s = decode_name(be16(&t[r..]), raw);
    // g_strstrip() of a C string: the text up to a NUL
    let s = glib::strip(glib::until_nul(&s));
    (!s.is_empty()).then(|| s.to_vec())
}

#[derive(Default)]
struct Parsed {
    format: Vec<u8>,
    names: [Option<Vec<u8>>; 9],
    n_glyphs: u32,
    n_fonts: u32,
    weight: u32,
}

fn parse(data: &[u8]) -> Result<Parsed, std::ffi::CString> {
    let len = data.len();
    if len < 12 {
        return Err(tr("not a font file"));
    }
    let mut info = Parsed { n_fonts: 1, ..Default::default() };
    let mut base = 0usize;
    let mut woff = false;
    let mut flavor = be32(data);
    match &data[..4] {
        b"wOF2" => {
            info.format = b"WOFF2".to_vec();
            return Ok(info); // Brotli-compressed tables
        }
        b"wOFF" => {
            woff = true;
            flavor = be32(&data[4..]);
            info.format = if flavor == OTTO { b"WOFF (CFF)".to_vec() } else { b"WOFF".to_vec() };
        }
        b"ttcf" => {
            info.n_fonts = be32(&data[8..]);
            base = if len >= 16 { be32(&data[12..]) as usize } else { len };
            flavor = if base + 4 <= len { be32(&data[base..]) } else { 0 };
            info.format = if flavor == OTTO { tr("OpenType collection") } else { tr("TrueType collection") }.into_bytes();
        }
        b"true" => info.format = b"TrueType".to_vec(),
        _ if flavor == 0x00010000 => info.format = b"TrueType".to_vec(),
        b"OTTO" => info.format = b"OpenType (CFF)".to_vec(),
        _ => return Err(tr("not a font file")),
    }
    let Some(name) = find_table(data, base, woff, b"name") else { return Err(tr("font without a name table")) };
    let get = |id| get_name(&name, id);
    let mut version = get(5);
    if let Some(v) = &mut version {
        if v.starts_with(b"Version ") {
            v.drain(..8);
        }
    }
    info.names = [get(16).or_else(|| get(1)), get(17).or_else(|| get(2)), get(4), version, get(9), get(8), get(0), get(13), get(14)];
    if let Some(maxp) = find_table(data, base, woff, b"maxp").filter(|t| t.len() >= 6) {
        info.n_glyphs = be16(&maxp[4..]);
    }
    if let Some(os2) = find_table(data, base, woff, b"OS/2").filter(|t| t.len() >= 6) {
        info.weight = be16(&os2[4..]);
    }
    Ok(info)
}

unsafe fn set_error(error: *mut *mut c_void, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
}

/// # Safety
/// `data` holds len bytes; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn font_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut FontInfo {
    let bytes = if data.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(data, len) };
    let p = match parse(bytes) {
        Ok(p) => p,
        Err(message) => {
            set_error(error, &message);
            return null_mut();
        }
    };
    let dup = |v: &Option<Vec<u8>>| v.as_ref().map_or(null_mut(), |v| strdup(v));
    let n = &p.names;
    let info = glib::g_malloc0(std::mem::size_of::<FontInfo>()) as *mut FontInfo;
    info.write(FontInfo {
        format: strdup(&p.format),
        family: dup(&n[0]),
        style: dup(&n[1]),
        full_name: dup(&n[2]),
        version: dup(&n[3]),
        designer: dup(&n[4]),
        manufacturer: dup(&n[5]),
        copyright: dup(&n[6]),
        license: dup(&n[7]),
        license_url: dup(&n[8]),
        n_glyphs: p.n_glyphs,
        n_fonts: p.n_fonts,
        weight: p.weight,
    });
    info
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn font_info_read_file(path: *const c_char, error: *mut *mut c_void) -> *mut FontInfo {
    let file = g_file_new_for_path(path);
    let finfo = g_file_query_info(file, c"standard::size".as_ptr(), 0, null_mut(), error);
    if finfo.is_null() {
        g_object_unref(file);
        return null_mut();
    }
    let size = g_file_info_get_size(finfo);
    g_object_unref(finfo);
    if size > MAX_FONT_FILE as i64 {
        g_object_unref(file);
        set_error(error, &tr("font file too large"));
        return null_mut();
    }
    let (mut data, mut len): (*mut c_char, usize) = (null_mut(), 0);
    let ok = g_file_load_contents(file, null_mut(), &mut data, &mut len, null_mut(), error);
    g_object_unref(file);
    if ok == 0 {
        return null_mut();
    }
    let info = font_info_parse(data as *const u8, len, error);
    glib::g_free(data.cast());
    info
}

/// # Safety
/// `info` is NULL or from font_info_parse().
#[no_mangle]
pub unsafe extern "C" fn font_info_free(info: *mut FontInfo) {
    let Some(i) = info.as_ref() else { return };
    for p in [i.format, i.family, i.style, i.full_name, i.version, i.designer, i.manufacturer, i.copyright, i.license, i.license_url] {
        glib::g_free(p.cast());
    }
    glib::g_free(info.cast());
}

#[no_mangle]
pub extern "C" fn font_info_weight_name(weight: c_uint) -> *const c_char {
    let name: Option<&CStr> = match weight {
        0 => None,
        1..=149 => Some(c"Thin"),
        150..=249 => Some(c"Extra Light"),
        250..=349 => Some(c"Light"),
        350..=449 => Some(c"Regular"),
        450..=549 => Some(c"Medium"),
        550..=649 => Some(c"Semi Bold"),
        650..=749 => Some(c"Bold"),
        750..=849 => Some(c"Extra Bold"),
        _ => Some(c"Black"),
    };
    name.map_or(std::ptr::null(), CStr::as_ptr)
}

