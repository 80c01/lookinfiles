//! font_info: OpenType name table, WOFF. Uses the fonts installed on the
//! system when present.

use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::formats::font_info::{font_info_free, font_info_parse, font_info_read_file, font_info_weight_name, FontInfo};
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "font_info",
    display: false,
    cases: &[("truetype", truetype), ("opentype", opentype), ("woff", woff), ("not_a_font", not_a_font)],
    ..Suite::BASE
};

/// A font read, freed with it
struct Info(*mut FontInfo);

impl Drop for Info {
    fn drop(&mut self) {
        // SAFETY: an info of font_info_parse() / _read_file(), freed once
        unsafe { font_info_free(self.0) };
    }
}

impl Info {
    fn get(&self) -> &FontInfo {
        assert!(!self.0.is_null());
        // SAFETY: a live info
        unsafe { &*self.0 }
    }
}

fn s<'a>(p: *mut std::ffi::c_char) -> Option<&'a str> {
    // SAFETY: a string of a live info
    unsafe { borrowed(p) }
}

fn first_existing(paths: &[&'static str]) -> Option<&'static str> {
    paths.iter().copied().find(|p| std::path::Path::new(p).exists())
}

fn read_file(path: &str, error: Option<&mut *mut GError>) -> Info {
    let p = cstr(path);
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: a C string; e NULL or a GError* to fill
    Info(unsafe { font_info_read_file(p.as_ptr(), e) })
}

fn parse(data: &[u8], error: Option<&mut *mut GError>) -> Info {
    let e = error.map_or(std::ptr::null_mut(), |e| e as *mut *mut GError as *mut *mut c_void);
    // SAFETY: data holds len bytes; e NULL or a GError* to fill
    Info(unsafe { font_info_parse(data.as_ptr(), data.len(), e) })
}

fn truetype() {
    let Some(path) = first_existing(&["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]) else {
        crate::support::skip("DejaVu Sans Bold not installed");
        return;
    };
    let mut error: *mut GError = std::ptr::null_mut();
    let info = read_file(path, Some(&mut error));
    assert!(error.is_null());
    let i = info.get();
    assert_eq!(s(i.format), Some("TrueType"));
    assert_eq!(s(i.family), Some("DejaVu Sans"));
    assert_eq!(s(i.style), Some("Bold"));
    assert_eq!(i.weight, 700);
    // SAFETY: a static string
    assert_eq!(unsafe { borrowed(font_info_weight_name(i.weight)) }, Some("Bold"));
    assert!(i.n_glyphs > 1000);
    assert!(!i.version.is_null());
    assert!(!s(i.version).unwrap().starts_with("Version "));
}

fn opentype() {
    let Some(path) = first_existing(&["/usr/share/fonts/opentype/urw-base35/URWGothic-BookOblique.otf"]) else {
        crate::support::skip("URW Gothic not installed");
        return;
    };
    let info = read_file(path, None);
    assert!(!info.0.is_null());
    assert_eq!(s(info.get().format), Some("OpenType (CFF)"));
    assert!(s(info.get().style).unwrap().contains("Oblique"));
}

/// zlib of data (GZlibCompressor, level 6)
fn zlib(data: &[u8]) -> Vec<u8> {
    extern "C" {
        fn g_zlib_compressor_new(format: i32, level: i32) -> *mut c_void;
        fn g_converter_convert(
            conv: *mut c_void,
            inbuf: *const c_void,
            inbuf_size: usize,
            outbuf: *mut c_void,
            outbuf_size: usize,
            flags: i32,
            read: *mut usize,
            written: *mut usize,
            error: *mut *mut c_void,
        ) -> i32;
    }
    use gtk4::gio::ffi::G_ZLIB_COMPRESSOR_FORMAT_ZLIB;
    const G_CONVERTER_INPUT_AT_END: i32 = gtk4::gio::ffi::G_CONVERTER_INPUT_AT_END as i32;
    let mut out = vec![0u8; data.len() + 1024];
    let (mut read, mut written) = (0usize, 0usize);
    // SAFETY: a compressor of our own; buffers of the sizes given
    unsafe {
        let c = g_zlib_compressor_new(G_ZLIB_COMPRESSOR_FORMAT_ZLIB, 6);
        g_converter_convert(
            c,
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            G_CONVERTER_INPUT_AT_END,
            &mut read,
            &mut written,
            std::ptr::null_mut(),
        );
        glib::gobject_ffi::g_object_unref(c.cast());
    }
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
    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(&woff, Some(&mut error));
    assert!(error.is_null());
    assert_eq!(s(info.get().format), Some("WOFF"));
    assert_eq!(s(info.get().family), Some("DejaVu Sans"));
    assert_eq!(info.get().weight, 700);
}

fn not_a_font() {
    let mut error: *mut GError = std::ptr::null_mut();
    let bad = parse(b"hello world, not a font", Some(&mut error));
    assert!(bad.0.is_null());
    assert!(!error.is_null());
    // SAFETY: the error set
    unsafe { g_error_free(error) };
    // WOFF2: only the format is known
    let w2 = parse(b"wOF2\0\x01\0\0\0\0\0\0", None);
    assert_eq!(s(w2.get().format), Some("WOFF2"));
    assert!(w2.get().family.is_null());
    // Truncated table directory
    assert!(parse(b"\0\x01\0\0\0\x10\0\0\0\0\0\0", None).0.is_null());
}
