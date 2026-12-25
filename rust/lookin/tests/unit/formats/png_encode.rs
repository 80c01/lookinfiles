//! png_encode: the PNG encoder.

use crate::support::Suite;
use gtk4::gdk_pixbuf::{Pixbuf, PixbufLoader};
use gtk4::prelude::PixbufLoaderExt;
use lookin::formats::png_encode::png_encode_xrgb32;

pub const SUITE: Suite = Suite {
    name: "png_encode",
    display: false,
    cases: &[("round_trip", round_trip), ("invalid", invalid)],
    ..Suite::BASE
};

// formats/png_encode.rs
use lookin::formats::png_encode::PNG_ENCODE_FAST;

/// A picture in cairo's RGB24 layout, with a padded stride
fn picture(w: i32, h: i32, stride_words: i32) -> Vec<u32> {
    let mut p = vec![0u32; (stride_words * h) as usize];
    for y in 0..h {
        for x in 0..w {
            p[(y * stride_words + x) as usize] =
                ((((x * 37) & 0xFF) as u32) << 16) | ((((y * 53) & 0xFF) as u32) << 8) | ((x * y) & 0xFF) as u32;
        }
        p[(y * stride_words + w) as usize] = 0xDEADBEEF; // padding: never read
    }
    p
}

/// The pixbuf of a PNG
fn decode(png: &[u8]) -> Pixbuf {
    let loader = PixbufLoader::with_type("png").unwrap();
    loader.write(png).unwrap();
    loader.close().unwrap();
    loader.pixbuf().unwrap()
}

/// The bytes of a picture as cairo lays them out (native-endian words)
fn bytes(p: &[u32]) -> Vec<u8> {
    p.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn check_round_trip(w: i32, h: i32, level: i32) {
    let stride_words = w + 1;
    let p = picture(w, h, stride_words);
    let png = png_encode_xrgb32(&bytes(&p), w, h, stride_words * 4, level).unwrap();
    assert!(png.len() >= 8);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let pix = decode(&png);
    assert_eq!(pix.width(), w);
    assert_eq!(pix.height(), h);
    assert!(!pix.has_alpha());
    let data = pix.read_pixel_bytes();
    let rs = pix.rowstride();
    for y in 0..h {
        for x in 0..w {
            let v = p[(y * stride_words + x) as usize];
            let q = &data[(y * rs + x * 3) as usize..];
            assert_eq!(q[0] as u32, (v >> 16) & 0xFF);
            assert_eq!(q[1] as u32, (v >> 8) & 0xFF);
            assert_eq!(q[2] as u32, v & 0xFF);
        }
    }
}

fn round_trip() {
    check_round_trip(1, 1, PNG_ENCODE_FAST);
    check_round_trip(7, 5, PNG_ENCODE_FAST);
    check_round_trip(7, 5, 0);
    check_round_trip(7, 5, 9);
    // Larger than the compressor's 64 KB output buffer, several times
    check_round_trip(960, 540, PNG_ENCODE_FAST);
}

fn invalid() {
    let p = [0u8; 16];
    assert!(png_encode_xrgb32(&[], 1, 1, 4, 1).is_none());
    assert!(png_encode_xrgb32(&p, 0, 1, 4, 1).is_none());
    assert!(png_encode_xrgb32(&p, 2, 1, 4, 1).is_none()); // stride too small
    assert!(png_encode_xrgb32(&p, 2, 3, 8, 1).is_none()); // data too short
}
