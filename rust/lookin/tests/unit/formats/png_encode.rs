//! png_encode: the PNG encoder.

use crate::support::Suite;
use gtk4::gdk_pixbuf::ffi as px;
use lookin::formats::png_encode::png_encode_xrgb32;

pub const SUITE: Suite = Suite { name: "png_encode", display: false, cases: &[("round_trip", round_trip), ("invalid", invalid)], ..Suite::BASE };

// src/formats/png_encode.h
use lookin::formats::png_encode::PNG_ENCODE_FAST;

/// A picture in cairo's RGB24 layout, with a padded stride
fn picture(w: i32, h: i32, stride_words: i32) -> Vec<u32> {
    let mut p = vec![0u32; (stride_words * h) as usize];
    for y in 0..h {
        for x in 0..w {
            p[(y * stride_words + x) as usize] =
                (((x * 37) & 0xFF) as u32) << 16 | (((y * 53) & 0xFF) as u32) << 8 | ((x * y) & 0xFF) as u32;
        }
        p[(y * stride_words + w) as usize] = 0xDEADBEEF; // padding: never read
    }
    p
}

/// The pixbuf of a PNG (a new reference)
fn decode(png: *mut glib::ffi::GBytes) -> *mut px::GdkPixbuf {
    // SAFETY: a loader of our own, a live GBytes
    unsafe {
        let loader = px::gdk_pixbuf_loader_new_with_type(c"png".as_ptr(), std::ptr::null_mut());
        assert!(!loader.is_null());
        assert!(px::gdk_pixbuf_loader_write_bytes(loader, png, std::ptr::null_mut()) != 0);
        assert!(px::gdk_pixbuf_loader_close(loader, std::ptr::null_mut()) != 0);
        let pix = glib::gobject_ffi::g_object_ref(px::gdk_pixbuf_loader_get_pixbuf(loader).cast()) as *mut px::GdkPixbuf;
        glib::gobject_ffi::g_object_unref(loader.cast());
        pix
    }
}

fn check_round_trip(w: i32, h: i32, level: i32) {
    let stride_words = w + 1;
    let p = picture(w, h, stride_words);
    // SAFETY: p holds h rows of stride bytes; the GBytes and pixbuf are ours
    unsafe {
        let png = png_encode_xrgb32(p.as_ptr().cast(), w, h, stride_words * 4, level) as *mut glib::ffi::GBytes;
        assert!(!png.is_null());
        let mut size = 0usize;
        let d = glib::ffi::g_bytes_get_data(png, &mut size) as *const u8;
        assert!(size >= 8);
        assert_eq!(std::slice::from_raw_parts(d, 8), b"\x89PNG\r\n\x1a\n");
        let pix = decode(png);
        assert_eq!(px::gdk_pixbuf_get_width(pix), w);
        assert_eq!(px::gdk_pixbuf_get_height(pix), h);
        assert!(px::gdk_pixbuf_get_has_alpha(pix) == 0);
        let data = px::gdk_pixbuf_read_pixels(pix);
        let rs = px::gdk_pixbuf_get_rowstride(pix);
        for y in 0..h {
            for x in 0..w {
                let v = p[(y * stride_words + x) as usize];
                let q = data.add((y * rs + x * 3) as usize);
                assert_eq!(*q as u32, (v >> 16) & 0xFF);
                assert_eq!(*q.add(1) as u32, (v >> 8) & 0xFF);
                assert_eq!(*q.add(2) as u32, v & 0xFF);
            }
        }
        glib::gobject_ffi::g_object_unref(pix.cast());
        glib::ffi::g_bytes_unref(png);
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
    let p = [0u32; 4];
    let p = p.as_ptr() as *const u8;
    // SAFETY: NULL or 16 bytes
    unsafe {
        assert!(png_encode_xrgb32(std::ptr::null(), 1, 1, 4, 1).is_null());
        assert!(png_encode_xrgb32(p, 0, 1, 4, 1).is_null());
        assert!(png_encode_xrgb32(p, 2, 1, 4, 1).is_null()); // stride too small
    }
}
