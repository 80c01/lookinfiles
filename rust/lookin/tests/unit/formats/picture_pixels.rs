//! picture_pixels: pictures decoded for a preview document.

use crate::support::Suite;
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use lookin::formats::picture_pixels::{picture_decode, pixbuf_surface};

pub const SUITE: Suite =
    Suite { name: "picture_pixels", display: false, cases: &[("decode", decode), ("alpha", alpha)], ..Suite::BASE };

fn png(w: i32, h: i32, rgba: u32) -> Vec<u8> {
    let pix = Pixbuf::new(Colorspace::Rgb, true, 8, w, h).unwrap();
    pix.fill(rgba);
    pix.save_to_bufferv("png", &[]).unwrap()
}

fn decode() {
    let data = png(200, 100, 0x3366_99ff);
    let p = picture_decode(&data, 0).unwrap();
    assert_eq!((p.width, p.height), (200, 100));
    assert_eq!(p.data[..4], 0xff33_6699u32.to_ne_bytes());
    let p = picture_decode(&data, 50).unwrap();
    assert_eq!((p.width, p.height), (50, 25));
    assert_eq!(p.data.len(), p.stride as usize * 25);
    assert!(picture_decode(b"", 0).is_none());
    assert!(picture_decode(b"not a picture", 0).is_none());
    assert!(picture_decode(&data[..40], 0).is_none());
}

fn alpha() {
    let pix = Pixbuf::new(Colorspace::Rgb, true, 8, 1, 1).unwrap();
    pix.fill(0xff00_0080);
    let mut surface = pixbuf_surface(&pix).unwrap();
    let data = surface.data().unwrap();
    assert_eq!(data[..4], 0x8080_0000u32.to_ne_bytes()); // premultiplied
}
