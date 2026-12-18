//! font_info: OpenType name table, WOFF. Uses the fonts installed on the
//! system when present.

use crate::support::utf8::utf8;
use crate::support::Suite;
use gtk4::gio::prelude::*;
use lookin::formats::font_info::{font_info_parse, font_info_read_file, font_info_weight_name, FontInfo};

pub const SUITE: Suite = Suite {
    name: "font_info",
    display: false,
    cases: &[("truetype", truetype), ("opentype", opentype), ("woff", woff), ("not_a_font", not_a_font)],
    ..Suite::BASE
};

fn s(v: &Option<Vec<u8>>) -> Option<&str> {
    utf8(v)
}

fn format(i: &FontInfo) -> &str {
    std::str::from_utf8(&i.format).unwrap()
}

fn first_existing(paths: &[&'static str]) -> Option<&'static str> {
    paths.iter().copied().find(|p| std::path::Path::new(p).exists())
}

fn read_file(path: &str) -> Result<FontInfo, gtk4::glib::Error> {
    font_info_read_file(&gtk4::gio::File::for_path(path))
}

fn truetype() {
    let Some(path) = first_existing(&["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]) else {
        crate::support::skip("DejaVu Sans Bold not installed");
        return;
    };
    let i = read_file(path).expect("a font");
    assert_eq!(format(&i), "TrueType");
    assert_eq!(s(&i.family), Some("DejaVu Sans"));
    assert_eq!(s(&i.style), Some("Bold"));
    assert_eq!(i.weight, 700);
    assert_eq!(font_info_weight_name(i.weight), Some(c"Bold"));
    assert!(i.n_glyphs > 1000);
    assert!(i.version.is_some());
    assert!(!s(&i.version).unwrap().starts_with("Version "));
}

fn opentype() {
    let Some(path) = first_existing(&["/usr/share/fonts/opentype/urw-base35/URWGothic-BookOblique.otf"]) else {
        crate::support::skip("URW Gothic not installed");
        return;
    };
    let info = read_file(path).expect("a font");
    assert_eq!(format(&info), "OpenType (CFF)");
    assert!(s(&info.style).unwrap().contains("Oblique"));
}

/// zlib of data (GZlibCompressor, level 6)
fn zlib(data: &[u8]) -> Vec<u8> {
    use gtk4::gio::{ConverterFlags, ZlibCompressor, ZlibCompressorFormat};
    let mut out = vec![0u8; data.len() + 1024];
    let c = ZlibCompressor::new(ZlibCompressorFormat::Zlib, 6);
    let (_, _, written) = c.convert(data, &mut out[..], ConverterFlags::INPUT_AT_END).expect("compressed");
    out.truncate(written);
    out
}

/// WOFF built from a TrueType font: every table zlib-compressed
fn woff() {
    let Some(path) = first_existing(&["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]) else {
        crate::support::skip("DejaVu Sans Bold not installed");
        return;
    };
    let d = std::fs::read(path).unwrap();
    let n = ((d[4] as usize) << 8) | d[5] as usize;
    let mut woff = vec![0u8; 44];
    woff[..8].copy_from_slice(&[b'w', b'O', b'F', b'F', 0, 1, 0, 0]);
    woff[12] = (n >> 8) as u8;
    woff[13] = n as u8;
    woff.resize(44 + n * 20, 0);
    let be = |p: &[u8]| u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
    for i in 0..n {
        let e = &d[12 + i * 16..12 + i * 16 + 16];
        let (off, tlen) = (be(&e[8..]) as usize, be(&e[12..]));
        let out = zlib(&d[off..off + tlen as usize]);
        let woff_off = woff.len() as u32;
        let we = 44 + i * 20;
        woff[we..we + 4].copy_from_slice(&e[..4]);
        for (k, v) in [woff_off, out.len() as u32, tlen, 0].iter().enumerate() {
            woff[we + 4 + k * 4..we + 8 + k * 4].copy_from_slice(&v.to_be_bytes());
        }
        woff.extend_from_slice(&out);
    }
    let info = font_info_parse(&woff).expect("a font");
    assert_eq!(format(&info), "WOFF");
    assert_eq!(s(&info.family), Some("DejaVu Sans"));
    assert_eq!(info.weight, 700);
}

fn not_a_font() {
    assert_eq!(font_info_parse(b"hello world, not a font").err().as_deref(), Some(&b"not a font file"[..]));
    // WOFF2: only the format is known
    let w2 = font_info_parse(b"wOF2\0\x01\0\0\0\0\0\0").expect("a font");
    assert_eq!(format(&w2), "WOFF2");
    assert!(w2.family.is_none());
    // Truncated table directory
    assert!(font_info_parse(b"\0\x01\0\0\0\x10\0\0\0\0\0\0").is_err());
    // A missing file: the GIO error
    assert!(read_file("/nonexistent/font.ttf").is_err_and(|e| e.matches(gtk4::gio::IOErrorEnum::NotFound)));
}
