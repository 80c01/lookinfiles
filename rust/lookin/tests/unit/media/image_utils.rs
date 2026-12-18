//! Unit tests of image_utils (rust/lookin/src/media/image_utils.rs): PNG
//! bytes decoded and scaled down (never up), data URIs, a WebP file's first
//! frame, the animated formats flagged, the local file of a path (with a
//! function set), textures of RGB and RGBA pixbufs, and a fit image following
//! the width of its text view (an animation expected, then set). Needs a
//! display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, owned, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::gsk::ffi as gsk;
use lookin::media::image_utils::*;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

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

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn solid(w: c_int, h: c_int, alpha: bool, rgba: u32) -> *mut pixbuf::GdkPixbuf {
    // SAFETY: a new pixbuf, filled
    unsafe {
        let pix = pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, alpha as c_int, 8, w, h);
        pixbuf::gdk_pixbuf_fill(pix, rgba);
        pix
    }
}

fn png_of(pix: *mut pixbuf::GdkPixbuf) -> Vec<u8> {
    let mut buf: *mut u8 = null_mut();
    let mut len: usize = 0;
    // SAFETY: a live pixbuf; the buffer is copied then freed
    unsafe {
        assert!(pixbuf::gdk_pixbuf_save_to_buffer(pix, &mut buf, &mut len, c"png".as_ptr(), null_mut(), null::<c_char>()) != 0);
        let v = std::slice::from_raw_parts(buf as *const u8, len).to_vec();
        glib::g_free(buf.cast());
        v
    }
}

fn width(p: *mut pixbuf::GdkPixbuf) -> c_int {
    // SAFETY: a live pixbuf
    unsafe { pixbuf::gdk_pixbuf_get_width(p) }
}

fn height(p: *mut pixbuf::GdkPixbuf) -> c_int {
    // SAFETY: a live pixbuf
    unsafe { pixbuf::gdk_pixbuf_get_height(p) }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a GObject reference of the test's
    unsafe { gobject::g_object_unref(p.cast()) }
}

fn from_uri(uri: Option<&str>, max: c_int) -> *mut pixbuf::GdkPixbuf {
    let u = uri.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { pixbuf_from_data_uri(u.as_ref().map_or(null(), |u| u.as_ptr()), max) }
}

fn bytes() {
    let src = solid(40, 20, false, 0x336699ff);
    let png = png_of(src);
    let (data, len) = (png.as_ptr(), png.len());
    // SAFETY: the PNG's bytes, or NULL / a short length
    unsafe {
        let full = pixbuf_from_bytes(data, len, 0);
        assert_eq!(width(full), 40);
        assert_eq!(height(full), 20);
        let same = pixbuf_from_bytes(data, len, 40); // never scaled up, nor at its width
        assert_eq!(width(same), 40);
        let less = pixbuf_from_bytes(data, len, 39); // a pixel narrower: scaled
        assert_eq!(width(less), 39);
        unref(less);
        let half = pixbuf_from_bytes(data, len, 10);
        assert_eq!(width(half), 10);
        assert_eq!(height(half), 5);
        let thin = pixbuf_from_bytes(data, len, 1); // at least a pixel high
        assert_eq!(height(thin), 1);
        assert!(pixbuf_from_bytes(data, 0, 0).is_null());
        assert!(pixbuf_from_bytes(null(), 3, 0).is_null());
        assert!(pixbuf_from_bytes(b"nonsense".as_ptr(), 8, 0).is_null());
        // Data URIs
        let b64 = owned(glib::g_base64_encode(data, len)).unwrap();
        let fromuri = from_uri(Some(&format!("data:image/png;base64,{b64}")), 20);
        assert_eq!(width(fromuri), 20);
        assert!(from_uri(Some(&format!("data:image/png,{b64}")), 0).is_null());
        assert!(from_uri(Some(&format!("data:text/plain;base64,{b64}")), 0).is_null());
        assert!(from_uri(None, 0).is_null());
        unref(fromuri);
        unref(thin);
        unref(half);
        unref(same);
        unref(full);
    }
    unref(src);
}

unsafe extern "C" fn copy_func(path: *const c_char) -> *mut c_char {
    // SAFETY: a C string
    unsafe { glib::g_strconcat(path, c".copy".as_ptr(), null::<c_char>()) }
}

fn from_file(path: Option<&str>, max: c_int) -> *mut pixbuf::GdkPixbuf {
    let p = path.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { pixbuf_from_file(p.as_ref().map_or(null(), |p| p.as_ptr()), max) }
}

fn local(path: Option<&str>) -> Option<String> {
    let p = path.map(cstr);
    // SAFETY: NULL or a C string; the result is ours
    unsafe { owned(image_file_local(p.as_ref().map_or(null(), |p| p.as_ptr()))) }
}

fn animated(head: &[u8]) -> bool {
    // SAFETY: a byte slice
    unsafe { file_may_be_animated(head.as_ptr(), head.len()) != 0 }
}

fn files() {
    let dir = tmp_dir("image-utils-XXXXXX");
    let webp = dir.join("a.webp");
    std::fs::write(&webp, WEBP).unwrap();
    let png = dir.join("b.png");
    let src = solid(30, 10, true, 0x11223344);
    let (webp_s, png_s) = (webp.to_str().unwrap(), png.to_str().unwrap());
    let png_c = cstr(png_s);
    // SAFETY: a live pixbuf, a C string
    unsafe { pixbuf::gdk_pixbuf_save(src, png_c.as_ptr(), c"png".as_ptr(), null_mut(), null::<c_char>()) };
    // The first frame of a WebP, red, flagged as animated
    let mut pix = from_file(Some(webp_s), 0);
    assert!(!pix.is_null());
    assert_eq!(width(pix), 2);
    // SAFETY: live pixbufs throughout
    unsafe {
        assert_eq!(pixbuf::gdk_pixbuf_get_n_channels(pix), 4);
        assert_eq!(borrowed(pixbuf_animated_file(pix)), Some(webp_s));
    }
    unref(pix);
    pix = from_file(Some(webp_s), 1);
    assert_eq!(width(pix), 1);
    assert_eq!(height(pix), 1);
    unref(pix);
    // A PNG: scaled to its width, not animated
    pix = from_file(Some(png_s), 15);
    assert_eq!(width(pix), 15);
    assert_eq!(height(pix), 5);
    // SAFETY: a live pixbuf
    assert!(unsafe { pixbuf_animated_file(pix) }.is_null());
    unref(pix);
    let missing = dir.join("none.png");
    let missing_s = missing.to_str().unwrap();
    assert!(from_file(Some(missing_s), 0).is_null());
    assert!(from_file(None, 0).is_null());
    // The formats that may be animated
    assert!(animated(b"GIF89a"));
    assert!(!animated(b"GIF89"));
    assert!(animated(&WEBP[..12]));
    assert!(!animated(b"\x89PNG\r\n\x1a\n"));
    // The local file
    assert_eq!(local(Some(png_s)).as_deref(), Some(png_s));
    assert_eq!(local(dir.to_str()), None);
    assert_eq!(local(Some(missing_s)), None);
    assert_eq!(local(None), None);
    // SAFETY: a function of the signature asked
    unsafe { image_file_set_func(Some(copy_func)) };
    assert!(local(Some(missing_s)).unwrap().ends_with("none.png.copy"));
    // SAFETY: as above
    unsafe { image_file_set_func(None) };
    unref(src);
    std::fs::remove_file(&webp).unwrap();
    std::fs::remove_file(&png).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn texture() {
    let rgb = solid(3, 2, false, 0x102030ff);
    // SAFETY: live pixbufs; the textures are released here
    unsafe {
        let t = texture_new_for_pixbuf(rgb);
        assert_eq!(gdk::gdk_texture_get_width(t), 3);
        assert_eq!(gdk::gdk_texture_get_height(t), 2);
        assert_eq!(gdk::gdk_texture_get_format(t), gdk::GDK_MEMORY_R8G8B8);
        let mut px = [0u8; 3 * 2 * 4];
        gdk::gdk_texture_download(t, px.as_mut_ptr(), 12);
        assert_eq!(px[0], 0x30); // BGRA in memory, little-endian
        assert_eq!(px[2], 0x10);
        unref(t);
        let rgba = solid(2, 2, true, 0x10203040);
        let t = texture_new_for_pixbuf(rgba);
        assert_eq!(gdk::gdk_texture_get_format(t), gdk::GDK_MEMORY_R8G8B8A8);
        unref(t);
        unref(rgba);
    }
    unref(rgb);
}

fn fit() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; every object is released at the end
    unsafe {
        let view = g::gtk_text_view_new();
        g::gtk_text_view_set_left_margin(view.cast(), 4);
        g::gtk_text_view_set_right_margin(view.cast(), 6);
        g::gtk_widget_set_size_request(view, 62, 40);
        let win = window(view);
        spin(100);
        let pix = solid(100, 33, false, 0x445566ff);
        let t = texture_new_for_pixbuf(pix);
        let fit = fit_image_new(t, view.cast());
        let width = g::gtk_widget_get_width(view);
        assert!(width >= 62);
        // The view's width less its margins and 2 pixels of slack
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(fit), width - 12);
        let w = width - 12;
        assert_eq!(gdk::gdk_paintable_get_intrinsic_height(fit), (33.0 * w as f64 / 100.0 + 0.5) as c_int);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_aspect_ratio(fit), 100.0 / 33.0);
        assert_eq!(gdk::gdk_paintable_get_flags(fit), gdk::GDK_PAINTABLE_STATIC_CONTENTS);
        // Without a view: its natural size
        let natural = fit_image_new(t, null_mut());
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(natural), 100);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_height(natural), 33);
        // The view wider than the picture: its natural width, at idle
        g::gtk_widget_set_size_request(view, 300, 40);
        spin(300);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(fit), 100);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_height(fit), 33);
        // An animation
        fit_image_expect_animation(natural.cast());
        assert_eq!(gdk::gdk_paintable_get_flags(natural), 0);
        let other = solid(4, 4, false, 0x00ff00ff);
        let frame = texture_new_for_pixbuf(other);
        fit_image_set_animation(fit.cast(), frame.cast());
        assert_eq!(gdk::gdk_paintable_get_flags(fit), 0);
        let snap = g::gtk_snapshot_new();
        gdk::gdk_paintable_snapshot(fit, snap.cast(), 8.0, 8.0);
        let node = g::gtk_snapshot_free_to_node(snap);
        assert!(!node.is_null());
        assert!(gsk::gsk_texture_node_get_texture(node.cast()) == frame); // the animation drawn
        gsk::gsk_render_node_unref(node);
        unref(frame);
        unref(other);
        unref(natural);
        unref(fit);
        unref(t);
        unref(pix);
        g::gtk_window_destroy(win.cast());
    }
    spin(30);
}
