//! Font file details for the preview: TrueType / OpenType, collections,
//! WOFF and WOFF2 (formats/font_info.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use gtk4::gio::prelude::*;
use std::borrow::Cow;
use std::ffi::{c_uint, CStr, CString};

const MAX_FONT_FILE: usize = 32 * 1024 * 1024;
const OTTO: u32 = 0x4F54544F;

/// The details of a font file
#[derive(Default)]
pub struct FontInfo {
    pub format: Vec<u8>,
    pub family: Option<Vec<u8>>,
    pub style: Option<Vec<u8>>,
    pub full_name: Option<Vec<u8>>,
    pub version: Option<Vec<u8>>,
    pub designer: Option<Vec<u8>>,
    pub manufacturer: Option<Vec<u8>>,
    pub copyright: Option<Vec<u8>>,
    pub license: Option<Vec<u8>>,
    pub license_url: Option<Vec<u8>>,
    pub n_glyphs: c_uint,
    pub n_fonts: c_uint,
    pub weight: c_uint,
}

fn be16(p: &[u8]) -> u32 {
    u16::from_be_bytes([p[0], p[1]]) as u32
}

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

/// A zlib-compressed WOFF table of out_len bytes
fn inflate_table(src: &[u8], out_len: usize) -> Option<Vec<u8>> {
    use gtk4::gio::{ConverterFlags, ZlibCompressorFormat, ZlibDecompressor};
    let mut buf = vec![0u8; out_len + 1];
    let dec = ZlibDecompressor::new(ZlibCompressorFormat::Zlib);
    // One call, as C: converted or finished, else an error
    let (_, _, written) = dec.convert(src, &mut buf[..], ConverterFlags::INPUT_AT_END).ok()?;
    if written != out_len {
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
            let (off, comp, orig) =
                (be32(&data[e + 4..]) as usize, be32(&data[e + 8..]) as usize, be32(&data[e + 12..]) as usize);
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
            info.format =
                if flavor == OTTO { tr("OpenType collection") } else { tr("TrueType collection") }.into_bytes();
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
    info.names = [
        get(16).or_else(|| get(1)),
        get(17).or_else(|| get(2)),
        get(4),
        version,
        get(9),
        get(8),
        get(0),
        get(13),
        get(14),
    ];
    if let Some(maxp) = find_table(data, base, woff, b"maxp").filter(|t| t.len() >= 6) {
        info.n_glyphs = be16(&maxp[4..]);
    }
    if let Some(os2) = find_table(data, base, woff, b"OS/2").filter(|t| t.len() >= 6) {
        info.weight = be16(&os2[4..]);
    }
    Ok(info)
}

/// The details of a font in memory, or why there are none
pub fn font_info_parse(bytes: &[u8]) -> Result<FontInfo, Vec<u8>> {
    let p = parse(bytes).map_err(CString::into_bytes)?;
    let [family, style, full_name, version, designer, manufacturer, copyright, license, license_url] = p.names;
    Ok(FontInfo {
        format: p.format,
        family,
        style,
        full_name,
        version,
        designer,
        manufacturer,
        copyright,
        license,
        license_url,
        n_glyphs: p.n_glyphs,
        n_fonts: p.n_fonts,
        weight: p.weight,
    })
}

/// The details of a font file (32 MiB at most), or why there are none
pub fn font_info_read_file(file: &gtk4::gio::File) -> Result<FontInfo, gtk4::glib::Error> {
    let invalid = |message: CString| {
        gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::InvalidData, message.to_str().unwrap_or_default())
    };
    let info = file.query_info("standard::size", gtk4::gio::FileQueryInfoFlags::NONE, gtk4::gio::Cancellable::NONE)?;
    if info.size() > MAX_FONT_FILE as i64 {
        return Err(invalid(tr("font file too large")));
    }
    let (data, _) = file.load_contents(gtk4::gio::Cancellable::NONE)?;
    font_info_parse(&data).map_err(|m| invalid(CString::new(m).unwrap_or_default()))
}

/// The name of an OS/2 weight class ("Semi Bold"), None for 0
pub fn font_info_weight_name(weight: c_uint) -> Option<&'static CStr> {
    match weight {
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
    }
}
