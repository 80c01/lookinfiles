//! Unit tests of animation (rust/lookin/src/media/animation.rs): frames of a
//! GIF (one frame: none; cancelled: none; refused when the memory budget
//! would make them too small), a paintable playing them at their size, stopping
//! on the last frame after its plays, a frame at least 20 ms. Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::gif_writer::{gif_begin, gif_finish, gif_frame};
use crate::support::{cstr, iterate, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::prelude::*;
use lookin::media::animation::{animation_frames_load, lookin_animation_new, AnimationFrames};

fn load_frames(path: &CString, w: i32, h: i32, cancel: Option<&gtk4::gio::Cancellable>) -> Option<Box<AnimationFrames>> {
    animation_frames_load(path.as_bytes(), w, h, cancel)
}

/// The paintable of the frames, handed over as a pointer
fn paintable(frames: Option<Box<AnimationFrames>>) -> *mut gdk::GdkPaintable {
    gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(lookin_animation_new(frames.expect("frames")))
}
use std::cell::Cell;
use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "animation",
    display: true,
    cases: &[("load", load), ("play", play)],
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

/// A GIF of frames frames of 4x2, each of one colour, delay_cs each
fn write_gif(dir: &Path, name: &str, frames: u32, loops: i32, delay_cs: u32) -> PathBuf {
    let mut a = gif_begin(4, 2, loops);
    for k in 0..frames {
        let idx = [(1 + k % 3) as u8; 8];
        gif_frame(&mut a, 0, 0, 4, 2, &idx, 0, -1, delay_cs);
    }
    let path = dir.join(name);
    std::fs::write(&path, gif_finish(a)).unwrap();
    path
}

fn c_path(p: &Path) -> CString {
    cstr(p.to_str().unwrap())
}

fn red_of_frame(p: *mut gdk::GdkPaintable) -> u8 {
    // SAFETY: p is a live paintable drawing a texture node of 4x2
    unsafe {
        let snap = g::gtk_snapshot_new();
        gdk::gdk_paintable_snapshot(p, snap.cast(), 4.0, 2.0);
        let node = g::gtk_snapshot_free_to_node(snap);
        let t = gtk4::gsk::ffi::gsk_texture_node_get_texture(node.cast());
        let mut px = [0u8; 4 * 2 * 4];
        gdk::gdk_texture_download(t, px.as_mut_ptr(), 16);
        gtk4::gsk::ffi::gsk_render_node_unref(node);
        px[2] // BGRA
    }
}

thread_local! {
    static INVALIDATIONS: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_invalidate(_p: *mut gdk::GdkPaintable, _data: *mut c_void) {
    INVALIDATIONS.set(INVALIDATIONS.get() + 1);
}

fn connect_invalidate(p: *mut gdk::GdkPaintable) {
    // SAFETY: the signal of GdkPaintable, a handler of its signature
    unsafe {
        let cb: unsafe extern "C" fn(*mut gdk::GdkPaintable, *mut c_void) = on_invalidate;
        gobject::g_signal_connect_data(
            p.cast(),
            c"invalidate-contents".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut gdk::GdkPaintable, *mut c_void), unsafe extern "C" fn()>(cb)),
            null_mut(),
            None,
            0,
        );
    }
}

fn unref(p: *mut gdk::GdkPaintable) {
    // SAFETY: the reference handed over by lookin_animation_new()
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn load() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("animation-XXXXXX");
    let one = c_path(&write_gif(&dir, "one.gif", 1, 0, 5));
    let three = c_path(&write_gif(&dir, "three.gif", 3, 0, 5));
    let missing = c_path(&dir.join("none.gif"));
    // SAFETY: the paintables of the module
    unsafe {
        assert!(load_frames(&one, 4, 2, None).is_none());
        assert!(load_frames(&missing, 4, 2, None).is_none());
        let cancel = gtk4::gio::Cancellable::new();
        cancel.cancel();
        assert!(load_frames(&three, 4, 2, Some(&cancel)).is_none());
        let frames = load_frames(&three, 40, 20, None);
        assert!(frames.is_some());
        let p = paintable(frames);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(p), 40);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_height(p), 20);
        unref(p);
        // Too big for the budget of one animation (256 MB) to show it at a
        // quarter of its size at least: refused
        for _ in 0..3 {
            assert!(load_frames(&three, 30000, 30000, None).is_none());
        }
        // The budget given back each time (512 MB in all): a small one still loads
        let frames = load_frames(&three, 4, 2, None);
        assert!(frames.is_some());
        drop(frames);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn play() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("animation-XXXXXX");
    // 3 frames, red / green / blue, a loop count of 2 (played 3 times), 20 ms
    // a frame (0 or 1 cs would be 100 ms)
    let twice = c_path(&write_gif(&dir, "twice.gif", 3, 2, 2));
    let p = paintable(load_frames(&twice, 4, 2, None));
    connect_invalidate(p);
    INVALIDATIONS.set(0);
    assert_eq!(red_of_frame(p), 255); // frame 0: red
    spin(10);
    assert_eq!(INVALIDATIONS.get(), 0); // 20 ms at least
    spin(400);
    // Played 3 times: 8 changes, ended on the last frame (blue)
    assert_eq!(INVALIDATIONS.get(), 8);
    assert_eq!(red_of_frame(p), 0);
    unref(p);
    // Forever: still going
    let forever = c_path(&write_gif(&dir, "forever.gif", 2, 0, 2));
    let p = paintable(load_frames(&forever, 4, 2, None));
    connect_invalidate(p);
    INVALIDATIONS.set(0);
    spin(400);
    assert!(INVALIDATIONS.get() > 6);
    unref(p);
    spin(50); // the timer gone with it
    let _ = std::fs::remove_dir_all(&dir);
}
