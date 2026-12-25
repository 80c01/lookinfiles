//! Unit tests of image_utils (rust/lookin/src/media/image_utils.rs): PNG
//! bytes decoded and scaled down (never up), data URIs, a WebP file's first
//! frame, the animated formats flagged, the local file of a path (with a
//! function set), textures of RGB and RGBA pixbufs, and a fit image following
//! the width of its text view (an animation expected, then set). Needs a
//! display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{pixbuf as solid, texture_drawn, texture_pixel, window};
use crate::support::{tmp_dir, Suite};
use gtk4::gdk::{MemoryFormat, PaintableFlags};
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::prelude::*;
use lookin::media::image_utils::*;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "image_utils",
    display: true,
    cases: &[("bytes", bytes), ("files", files), ("texture", texture), ("fit", fit)],
    ..Suite::BASE
};

/// Two 2x2 lossless frames (tests/unit/media/webp_decoder.rs)
static WEBP: [u8; 140] = [
    0x52, 0x49, 0x46, 0x46, 0x84, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58, 0x0a, 0x00,
    0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x41, 0x4e, 0x49, 0x4d, 0x06, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x50, 0x00, 0x00, 0x02, 0x56, 0x50, 0x38, 0x4c,
    0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00, 0x00, 0x07, 0x10, 0xfd, 0x8f, 0xfe, 0x07, 0x22, 0xa2, 0xff,
    0x01, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x78, 0x00, 0x00, 0x00, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01,
    0x40, 0x00, 0x00, 0x07, 0x10, 0xd1, 0xff, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00,
];

fn png_of(pix: &Pixbuf) -> Vec<u8> {
    pix.save_to_bufferv("png", &[]).unwrap()
}

fn bytes() {
    let png = png_of(&solid(40, 20, false, 0x336699ff));
    let from_bytes = |data: &[u8], max| pixbuf_from_bytes(data, max);
    let full = from_bytes(&png, 0).unwrap();
    assert_eq!((full.width(), full.height()), (40, 20));
    let same = from_bytes(&png, 40).unwrap(); // never scaled up, nor at its width
    assert_eq!(same.width(), 40);
    let less = from_bytes(&png, 39).unwrap(); // a pixel narrower: scaled
    assert_eq!(less.width(), 39);
    let half = from_bytes(&png, 10).unwrap();
    assert_eq!((half.width(), half.height()), (10, 5));
    let thin = from_bytes(&png, 1).unwrap(); // at least a pixel high
    assert_eq!(thin.height(), 1);
    assert!(from_bytes(b"", 0).is_none());
    assert!(from_bytes(b"nonsense", 0).is_none());
    // Data URIs
    let b64 = gtk4::glib::base64_encode(&png);
    let from_uri = |uri: String, max| image_from_data_uri(uri.as_bytes(), max);
    assert_eq!(from_uri(format!("data:image/png;base64,{b64}"), 20).unwrap().width(), 20);
    assert!(from_uri(format!("data:image/png,{b64}"), 0).is_none());
    assert!(from_uri(format!("data:text/plain;base64,{b64}"), 0).is_none());
}

fn copy_func(path: &[u8]) -> Option<Vec<u8>> {
    Some([path, b".copy"].concat())
}

fn from_file(path: &str, max: c_int) -> Option<Pixbuf> {
    image_from_file(path.as_bytes(), max)
}

fn local(path: &str) -> Option<String> {
    image_local_file(path.as_bytes()).map(|l| String::from_utf8(l).unwrap())
}

fn animated_file(pix: &Pixbuf) -> Option<String> {
    pixbuf_animated_file(pix).map(|f| String::from_utf8(f).unwrap())
}

fn files() {
    let dir = tmp_dir("image-utils-XXXXXX");
    let webp = dir.join("a.webp");
    std::fs::write(&webp, WEBP).unwrap();
    let png = dir.join("b.png");
    let src = solid(30, 10, true, 0x11223344);
    let (webp_s, png_s) = (webp.to_str().unwrap(), png.to_str().unwrap());
    src.savev(&png, "png", &[]).unwrap();
    // The first frame of a WebP, red, flagged as animated
    let pix = from_file(webp_s, 0).unwrap();
    assert_eq!(pix.width(), 2);
    assert_eq!(pix.n_channels(), 4);
    assert_eq!(animated_file(&pix).as_deref(), Some(webp_s));
    let pix = from_file(webp_s, 1).unwrap();
    assert_eq!((pix.width(), pix.height()), (1, 1));
    // A PNG: scaled to its width, not animated
    let pix = from_file(png_s, 15).unwrap();
    assert_eq!((pix.width(), pix.height()), (15, 5));
    assert!(animated_file(&pix).is_none());
    let missing = dir.join("none.png");
    let missing_s = missing.to_str().unwrap();
    assert!(from_file(missing_s, 0).is_none());
    // The formats that may be animated
    assert!(file_may_be_animated(b"GIF89a"));
    assert!(!file_may_be_animated(b"GIF89"));
    assert!(file_may_be_animated(&WEBP[..12]));
    assert!(!file_may_be_animated(b"\x89PNG\r\n\x1a\n"));
    // The local file
    assert_eq!(local(png_s).as_deref(), Some(png_s));
    assert_eq!(local(dir.to_str().unwrap()), None);
    assert_eq!(local(missing_s), None);
    image_file_set_func(Some(copy_func));
    assert!(local(missing_s).unwrap().ends_with("none.png.copy"));
    image_file_set_func(None);
    std::fs::remove_file(&webp).unwrap();
    std::fs::remove_file(&png).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn texture() {
    let t = texture_new_for_pixbuf(&solid(3, 2, false, 0x102030ff));
    assert_eq!((t.width(), t.height()), (3, 2));
    assert_eq!(t.format(), MemoryFormat::R8g8b8);
    assert_eq!(texture_pixel(&t, 0, 0)[..3], [0x30, 0x20, 0x10]);
    let t = texture_new_for_pixbuf(&solid(2, 2, true, 0x10203040));
    assert_eq!(t.format(), MemoryFormat::R8g8b8a8);
}

fn fit() {
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    view.set_left_margin(4);
    view.set_right_margin(6);
    view.set_size_request(62, 40);
    let win = window(&view);
    spin(100);
    let t = texture_new_for_pixbuf(&solid(100, 33, false, 0x445566ff));
    let fit = fit_image_new(&t, Some(&view));
    assert!(view.width() >= 62);
    // The view's width less its margins and 2 pixels of slack
    let w = view.width() - 12;
    assert_eq!(fit.intrinsic_width(), w);
    assert_eq!(fit.intrinsic_height(), (33.0 * w as f64 / 100.0 + 0.5) as c_int);
    assert_eq!(fit.intrinsic_aspect_ratio(), 100.0 / 33.0);
    assert_eq!(fit.flags(), PaintableFlags::CONTENTS);
    // Without a view: its natural size
    let natural = fit_image_new(&t, None);
    assert_eq!((natural.intrinsic_width(), natural.intrinsic_height()), (100, 33));
    // The view wider than the picture: its natural width, at idle
    view.set_size_request(300, 40);
    spin(300);
    assert_eq!((fit.intrinsic_width(), fit.intrinsic_height()), (100, 33));
    // An animation
    fit_image_expect_animation(&natural);
    assert!(natural.flags().is_empty());
    let frame = texture_new_for_pixbuf(&solid(4, 4, false, 0x00ff00ff));
    fit_image_set_animation(&fit, frame.upcast_ref());
    assert!(fit.flags().is_empty());
    assert!(texture_drawn(&fit, 8.0, 8.0) == frame); // the animation drawn
    win.destroy();
    spin(30);
}
