//! Unit tests of inline_animation (rust/lookin/src/media/inline_animation.rs):
//! a still picture gives a static fit image; an animated GIF shows its first
//! frame, flagged as changing, then plays once its frames are decoded and
//! ends on its last frame; released at once, its decoding stops. Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::gif_writer::{gif_begin, gif_finish, gif_frame};
use crate::support::{cstr, iterate, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::gsk::ffi as gsk;
use lookin::media::image_utils::image_from_file;
use lookin::media::inline_animation::inline_image;

/// inline_image() of a pixbuf pointer, handed over as a pointer
fn inline_image_new(pix: *mut pixbuf::GdkPixbuf) -> *mut gdk::GdkPaintable {
    // SAFETY: a live pixbuf
    let pix: gtk4::gdk_pixbuf::Pixbuf = unsafe { gtk4::glib::translate::from_glib_none(pix) };
    gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(inline_image(&pix, None))
}
use std::cell::Cell;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "inline_animation",
    display: true,
    cases: &[("images", images)],
    ..Suite::BASE
};

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

thread_local! {
    static TEXTURE_WIDTH: Cell<i32> = const { Cell::new(0) };
    static TEXTURE_HEIGHT: Cell<i32> = const { Cell::new(0) };
}

/// The red of the frame drawn at its size (its texture's size kept)
fn red_of(p: *mut gdk::GdkPaintable, w: i32, h: i32) -> u8 {
    // SAFETY: p is a live paintable drawing a texture (or scaled texture) node
    unsafe {
        let snap = g::gtk_snapshot_new();
        gdk::gdk_paintable_snapshot(p, snap.cast(), w as f64, h as f64);
        let node = g::gtk_snapshot_free_to_node(snap);
        let ty = gsk::gsk_render_node_get_node_type(node);
        let t = if ty == gsk::GSK_TEXTURE_NODE { gsk::gsk_texture_node_get_texture(node.cast()) } else { gsk::gsk_texture_scale_node_get_texture(node.cast()) };
        let tw = gdk::gdk_texture_get_width(t);
        TEXTURE_WIDTH.set(tw);
        TEXTURE_HEIGHT.set(gdk::gdk_texture_get_height(t));
        let mut px = vec![0u8; tw as usize * gdk::gdk_texture_get_height(t) as usize * 4];
        gdk::gdk_texture_download(t, px.as_mut_ptr(), tw as usize * 4);
        let red = px[2]; // BGRA
        gsk::gsk_render_node_unref(node);
        red
    }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case holds
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn images() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("inline-animation-XXXXXX");
    // 6x4, red then green then blue, played once (no loop extension)
    let mut a = gif_begin(6, 4, -1);
    for k in 0..3u8 {
        let idx = [1 + k; 24];
        gif_frame(&mut a, 0, 0, 6, 4, &idx, 0, -1, 2);
    }
    let gif = dir.join("a.gif");
    std::fs::write(&gif, gif_finish(a)).unwrap();
    let gif_c = cstr(gif.to_str().unwrap());

    // SAFETY: a C string; the pixbuf and paintables are released below
    unsafe {
        let pix: *mut pixbuf::GdkPixbuf = image_from_file(gif_c.as_bytes(), 0)
            .map_or(std::ptr::null_mut(), gtk4::glib::translate::IntoGlibPtr::into_glib_ptr);
        assert!(!pix.is_null());
        let p = inline_image_new(pix);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(p), 6);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_height(p), 4);
        assert_eq!(gdk::gdk_paintable_get_flags(p), 0); // an animation comes
        assert_eq!(red_of(p, 6, 4), 255); // the first frame
        // Decoded, played once (3 frames of 20 ms): ends on blue
        spin(600);
        assert_eq!(red_of(p, 6, 4), 0);
        // Decoded at the picture's size
        assert_eq!(TEXTURE_WIDTH.get(), 6);
        assert_eq!(TEXTURE_HEIGHT.get(), 4);
        unref(p);
        // Released at once: its decoding is cancelled, nothing left behind
        let p = inline_image_new(pix);
        unref(p);
        spin(100);
        unref(pix);

        // A still picture
        let still = pixbuf::gdk_pixbuf_new(pixbuf::GDK_COLORSPACE_RGB, 0, 8, 5, 3);
        pixbuf::gdk_pixbuf_fill(still, 0x00ff00ff);
        let p = inline_image_new(still);
        assert_eq!(gdk::gdk_paintable_get_flags(p), gdk::GDK_PAINTABLE_STATIC_CONTENTS);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(p), 5);
        unref(p);
        unref(still);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
