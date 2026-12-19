//! exif: EXIF in JPEG / TIFF, summary lines.

use crate::support::Suite;
use lookin::media::exif::{exif_find_preview, exif_parse, exif_read_file, exif_summary_lines, ExifInfo};

pub const SUITE: Suite = Suite {
    name: "exif",
    display: false,
    cases: &[("jpeg", jpeg), ("big_endian_tiff", big_endian_tiff), ("no_exif", no_exif), ("raw_preview", raw_preview)],
    ..Suite::BASE
};

fn lines(info: &ExifInfo) -> Vec<String> {
    exif_summary_lines(info).into_iter().map(|l| String::from_utf8(l).unwrap()).collect()
}

fn parse(data: &[u8]) -> Option<ExifInfo> {
    exif_parse(data)
}

fn s(p: &Option<String>) -> Option<&str> {
    p.as_deref()
}

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

fn jpeg() {
    let info = exif_read_file(b"tests/fixtures/preview/photo.jpg").expect("EXIF");
    assert_eq!(s(&info.make), Some("Canon"));
    assert_eq!(s(&info.model), Some("Canon EOS R5"));
    assert_eq!(s(&info.lens), Some("RF24-105mm F4 L IS USM"));
    assert_eq!(info.orientation, 6);
    assert!(close(info.exposure_time, 1.0 / 250.0, 1e-9));
    assert!(close(info.f_number, 4.0, 1e-9));
    assert_eq!(info.iso, 200);
    assert_eq!(info.focal_length_35mm, 75);
    assert!(info.has_gps);
    assert!(close(info.latitude, 48.0 + 51.0 / 60.0 + 30.24 / 3600.0, 1e-6));
    assert!(close(info.longitude, 2.0 + 17.0 / 60.0 + 40.2 / 3600.0, 1e-6));
    assert!(info.has_altitude);
    assert!(close(info.altitude, 35.0, 1e-9));

    let lines = lines(&info);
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
    let info = parse(TIFF).expect("EXIF");
    assert_eq!(info.orientation, 3);
    assert!(info.has_gps);
    assert!(close(info.latitude, -10.5, 1e-9));
    assert!(close(info.longitude, -20.0, 1e-9));
    let lines = lines(&info);
    assert_eq!(lines[0], "10.50000° S, 20.00000° W");
}

fn no_exif() {
    assert!(parse(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").is_none());
    assert!(parse(b"hello").is_none());
    assert!(parse(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 4, 0, 0]).is_none());
    // Damaged offsets are ignored, not read past the end
    let info = parse(&[b'I', b'I', 42, 0, 0xF0, 0xFF, 0, 0]).expect("EXIF");
    assert_eq!(info.orientation, 0);
}

fn find_preview(data: &[u8], off: &mut usize, n: &mut usize) -> bool {
    match exif_find_preview(data) {
        Some((o, l)) => {
            (*off, *n) = (o, l);
            true
        }
        None => false,
    }
}

fn raw_preview() {
    let data = std::fs::read("tests/fixtures/preview/photo.dng").expect("photo.dng");
    let (mut off, mut n) = (0usize, 0usize);
    assert!(find_preview(&data, &mut off, &mut n));
    let jpeg = std::fs::read("tests/fixtures/preview/photo.jpg").expect("photo.jpg");
    assert_eq!(n, jpeg.len());
    assert_eq!(&data[off..off + n], &jpeg[..]);
    let info = parse(&data).expect("EXIF");
    assert_eq!(s(&info.model), Some("Z 9"));
    assert_eq!(info.orientation, 1);
    // No preview in a plain JPEG or a truncated file
    assert!(!find_preview(&jpeg, &mut off, &mut n));
    assert!(!find_preview(&data[..40], &mut off, &mut n));
}
