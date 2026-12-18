//! exif: EXIF in JPEG / TIFF, summary lines.

use crate::support::{borrowed, strv, Suite};
use lookin::media::exif::{exif_find_preview, exif_info_free, exif_parse, exif_read_file, exif_summary_lines};
use std::ffi::{c_char, c_int};

pub const SUITE: Suite = Suite {
    name: "exif",
    display: false,
    cases: &[("jpeg", jpeg), ("big_endian_tiff", big_endian_tiff), ("no_exif", no_exif), ("raw_preview", raw_preview)],
    ..Suite::BASE
};

/// ExifInfo as src/media/exif.h declares it (the Rust keeps most fields
/// private)
#[repr(C)]
struct ExifInfo {
    make: *mut c_char,
    model: *mut c_char,
    lens: *mut c_char,
    software: *mut c_char,
    artist: *mut c_char,
    copyright: *mut c_char,
    date_taken: *mut c_char,
    orientation: c_int,
    exposure_time: f64,
    f_number: f64,
    focal_length: f64,
    focal_length_35mm: c_int,
    iso: c_int,
    flash: c_int,
    has_gps: c_int,
    latitude: f64,
    longitude: f64,
    has_altitude: c_int,
    altitude: f64,
}

/// An ExifInfo freed when dropped (g_autoptr)
struct Info(*mut ExifInfo);

impl Drop for Info {
    fn drop(&mut self) {
        // SAFETY: NULL or an info of exif_parse()
        unsafe { exif_info_free(self.0.cast()) };
    }
}

impl std::ops::Deref for Info {
    type Target = ExifInfo;
    fn deref(&self) -> &ExifInfo {
        assert!(!self.0.is_null());
        // SAFETY: a live info of the header's layout
        unsafe { &*self.0 }
    }
}

impl Info {
    fn lines(&self) -> Vec<String> {
        // SAFETY: a live info; the lines are a strv
        unsafe { strv(exif_summary_lines(self.0.cast())) }
    }
}

fn parse(data: &[u8]) -> Info {
    // SAFETY: data holds len bytes
    Info(unsafe { exif_parse(data.as_ptr(), data.len()) }.cast())
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of an info alive while compared
    unsafe { borrowed(p) }
}

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn jpeg() {
    // SAFETY: a C string
    let info = Info(unsafe { exif_read_file(c"tests/fixtures/preview/photo.jpg".as_ptr()) }.cast());
    assert!(!info.0.is_null());
    assert_eq!(s(info.make), Some("Canon"));
    assert_eq!(s(info.model), Some("Canon EOS R5"));
    assert_eq!(s(info.lens), Some("RF24-105mm F4 L IS USM"));
    assert_eq!(info.orientation, 6);
    assert!(close(info.exposure_time, 1.0 / 250.0, 1e-9));
    assert!(close(info.f_number, 4.0, 1e-9));
    assert_eq!(info.iso, 200);
    assert_eq!(info.focal_length_35mm, 75);
    assert!(info.has_gps != 0);
    assert!(close(info.latitude, 48.0 + 51.0 / 60.0 + 30.24 / 3600.0, 1e-6));
    assert!(close(info.longitude, 2.0 + 17.0 / 60.0 + 40.2 / 3600.0, 1e-6));
    assert!(info.has_altitude != 0);
    assert!(close(info.altitude, 35.0, 1e-9));

    let lines = info.lines();
    assert_eq!(lines[0], "Canon EOS R5 · RF24-105mm F4 L IS USM");
    assert_eq!(lines[1], "1/250 s · f/4 · ISO 200 · 50 mm (75 mm equiv.) · flash");
    assert_eq!(lines[2], "Taken 2026-10-29 10:00");
    assert_eq!(lines[3], "48.85840° N, 2.29450° E · 35 m");
    assert_eq!(lines[4], "Edited with GIMP 2.10");
    assert_eq!(lines.len(), 5);
}

fn big_endian_tiff() {
    // MM header, IFD0 with Orientation = 3 and a southern / western GPS IFD
    #[rustfmt::skip]
    static TIFF: &[u8] = &[
        b'M', b'M', 0, 42, 0, 0, 0, 8,
        0, 2,
        0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 3, 0, 0,
        0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 38,
        0, 0, 0, 0,
        // GPS IFD at 38: 4 entries
        0, 4,
        0, 1, 0, 2, 0, 0, 0, 2, b'S', 0, 0, 0,
        0, 2, 0, 5, 0, 0, 0, 3, 0, 0, 0, 92,
        0, 3, 0, 2, 0, 0, 0, 2, b'W', 0, 0, 0,
        0, 4, 0, 5, 0, 0, 0, 3, 0, 0, 0, 116,
        0, 0, 0, 0,
        // rationals at 92: 10/1 30/1 0/1, at 116: 20/1 0/1 0/1
        0, 0, 0, 10, 0, 0, 0, 1, 0, 0, 0, 30, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1,
        0, 0, 0, 20, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1,
    ];
    let info = parse(TIFF);
    assert!(!info.0.is_null());
    assert_eq!(info.orientation, 3);
    assert!(info.has_gps != 0);
    assert!(close(info.latitude, -10.5, 1e-9));
    assert!(close(info.longitude, -20.0, 1e-9));
    let lines = info.lines();
    assert_eq!(lines[0], "10.50000° S, 20.00000° W");
}

fn no_exif() {
    assert!(parse(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").0.is_null());
    assert!(parse(b"hello").0.is_null());
    assert!(parse(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 4, 0, 0]).0.is_null());
    // Damaged offsets are ignored, not read past the end
    let info = parse(&[b'I', b'I', 42, 0, 0xF0, 0xFF, 0, 0]);
    assert!(!info.0.is_null());
    assert_eq!(info.orientation, 0);
}

fn find_preview(data: &[u8], off: &mut usize, n: &mut usize) -> bool {
    // SAFETY: data holds len bytes; two out pointers
    unsafe { exif_find_preview(data.as_ptr(), data.len(), off, n) != 0 }
}

fn raw_preview() {
    let data = std::fs::read("tests/fixtures/preview/photo.dng").expect("photo.dng");
    let (mut off, mut n) = (0usize, 0usize);
    assert!(find_preview(&data, &mut off, &mut n));
    let jpeg = std::fs::read("tests/fixtures/preview/photo.jpg").expect("photo.jpg");
    assert_eq!(n, jpeg.len());
    assert_eq!(&data[off..off + n], &jpeg[..]);
    let info = parse(&data);
    assert_eq!(s(info.model), Some("Z 9"));
    assert_eq!(info.orientation, 1);
    // No preview in a plain JPEG or a truncated file
    assert!(!find_preview(&jpeg, &mut off, &mut n));
    assert!(!find_preview(&data[..40], &mut off, &mut n));
}
