//! Animated GIF and WebP for the preview text view (see
//! src/media/animation.h): the frames are decoded and scaled in a worker
//! thread (animation_frames_load()), then played by a GdkPaintable on a
//! timer while it exists; it stops when it is released.

use crate::glib::return_if_fail_warning;
use crate::gtk_glue::adopt;
use crate::media::gif_decoder::{gif_decoder_free, gif_decoder_get_canvas, gif_decoder_get_frame_count,
                                gif_decoder_get_height, gif_decoder_get_play_count, gif_decoder_get_width,
                                gif_decoder_new, gif_decoder_next_frame, GifDecoder};
use crate::media::image_utils::texture_new_for_pixbuf;
use crate::media::webp_decoder::{webp_decoder_free, webp_decoder_get_canvas, webp_decoder_get_frame_count,
                                 webp_decoder_get_height, webp_decoder_get_play_count, webp_decoder_get_width,
                                 webp_decoder_new, webp_decoder_next_frame, WebpDecoder};
use gtk4::gdk;
use gtk4::gdk::ffi as gdkffi;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{FromGlibPtrFull, IntoGlibPtr};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;
use std::sync::Mutex;
use std::time::Duration;

const FALSE: gl::gboolean = 0;

// Largest file read, memory budget of the frames of an animation and of all
const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_FRAMES_BYTES: i64 = 256 * 1024 * 1024;
const MAX_TOTAL_BYTES: i64 = 512 * 1024 * 1024;
/// Frames are not decoded smaller than this part of the size shown
const MIN_FRAME_SCALE: f64 = 0.25;

/// Decoded frames (textures at the display size, delays, play count)
pub struct AnimationFrames {
    textures: Vec<gdk::Texture>, // all of the same size
    delays: Vec<c_uint>,         // milliseconds, one per texture
    play_count: c_uint,          // 0: forever
    width: c_int,                // size shown (the textures may be smaller)
    height: c_int,
    reserved: i64, // its part of MAX_TOTAL_BYTES
}

static BUDGET_USED: Mutex<i64> = Mutex::new(0);

/// Take up to want bytes of the budget: what was given
fn budget_take(want: i64) -> i64 {
    let mut used = BUDGET_USED.lock().unwrap_or_else(|e| e.into_inner());
    let given = (MAX_TOTAL_BYTES - *used).clamp(0, want.min(MAX_FRAMES_BYTES).max(0));
    *used += given;
    given
}

fn budget_release(bytes: i64) {
    *BUDGET_USED.lock().unwrap_or_else(|e| e.into_inner()) -= bytes;
}

impl Drop for AnimationFrames {
    fn drop(&mut self) {
        budget_release(self.reserved);
    }
}

/// # Safety
/// NULL or frames of animation_frames_load(), not used after.
#[no_mangle]
pub unsafe extern "C" fn animation_frames_free(frames: *mut AnimationFrames) {
    if !frames.is_null() {
        drop(Box::from_raw(frames));
    }
}

/// A GIF or a WebP decoder: one of them is set
struct Source {
    gif: *mut GifDecoder,
    webp: *mut WebpDecoder,
}

impl Source {
    unsafe fn open(path: *const c_char) -> Option<Source> {
        let mapped = gl::g_mapped_file_new(path, FALSE, null_mut());
        if mapped.is_null() {
            return None;
        }
        if gl::g_mapped_file_get_length(mapped) > MAX_FILE_BYTES {
            gl::g_mapped_file_unref(mapped);
            return None;
        }
        let bytes = gl::g_mapped_file_get_bytes(mapped);
        gl::g_mapped_file_unref(mapped);
        let webp = webp_decoder_new(bytes.cast());
        let gif = if webp.is_null() { gif_decoder_new(bytes.cast(), null_mut()) } else { null_mut() };
        gl::g_bytes_unref(bytes);
        let src = Source { gif, webp };
        if webp.is_null() && gif.is_null() {
            None
        } else {
            Some(src)
        }
    }

    unsafe fn frame_count(&self) -> c_uint {
        if !self.webp.is_null() {
            webp_decoder_get_frame_count(self.webp)
        } else {
            gif_decoder_get_frame_count(self.gif)
        }
    }

    unsafe fn play_count(&self) -> c_uint {
        if !self.webp.is_null() {
            webp_decoder_get_play_count(self.webp)
        } else {
            gif_decoder_get_play_count(self.gif)
        }
    }

    unsafe fn next_frame(&self, delay: &mut c_uint) -> bool {
        let next = if !self.webp.is_null() {
            webp_decoder_next_frame(self.webp, delay)
        } else {
            gif_decoder_next_frame(self.gif, delay)
        };
        next != FALSE
    }

    /// Texture of the decoder's canvas scaled to width x height
    unsafe fn canvas_texture(&self, width: c_int, height: c_int) -> *mut gdkffi::GdkTexture {
        let webp = !self.webp.is_null();
        let w = if webp { webp_decoder_get_width(self.webp) } else { gif_decoder_get_width(self.gif) };
        let h = if webp { webp_decoder_get_height(self.webp) } else { gif_decoder_get_height(self.gif) };
        let pixels = if webp { webp_decoder_get_canvas(self.webp) } else { gif_decoder_get_canvas(self.gif) };
        let canvas =
            pixbuf::gdk_pixbuf_new_from_data(pixels, pixbuf::GDK_COLORSPACE_RGB, 1, 8, w, h, w * 4, None, null_mut());
        // Both calls copy the pixels: the canvas changes with the next frame
        let frame = if w == width && h == height {
            pixbuf::gdk_pixbuf_copy(canvas)
        } else {
            pixbuf::gdk_pixbuf_scale_simple(canvas, width, height, pixbuf::GDK_INTERP_BILINEAR)
        };
        gobject::g_object_unref(canvas.cast());
        if frame.is_null() {
            return null_mut();
        }
        let texture = texture_new_for_pixbuf(frame);
        gobject::g_object_unref(frame.cast());
        texture
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        // SAFETY: decoders of this source, or NULL
        unsafe {
            webp_decoder_free(self.webp);
            gif_decoder_free(self.gif);
        }
    }
}

/// Frames of the GIF or WebP file at path, shown at width x height pixels.
/// NULL if the file is not animated (one image or less) or cannot be read.
/// A long animation is decoded smaller, and drawn scaled up, to stay in a
/// memory budget shared by all of them; NULL when that would be too small to
/// be of use, or when cancelled. Blocking: worker thread only.
///
/// # Safety
/// A C string; NULL or a cancellable.
#[no_mangle]
pub unsafe extern "C" fn animation_frames_load(path: *const c_char, width: c_int, height: c_int,
                                               cancellable: *mut gio::GCancellable)
                                               -> *mut AnimationFrames {
    let Some(src) = Source::open(path) else { return null_mut() };
    let count = src.frame_count();
    if count < 2 {
        return null_mut();
    }
    let width = width.max(1);
    let height = height.max(1);
    let need = width as f64 * height as f64 * 4.0 * count as f64;
    let given = budget_take(need.min(MAX_FRAMES_BYTES as f64) as i64);
    let scale = 1.0f64.min((given as f64 / need).sqrt());
    if scale < MIN_FRAME_SCALE {
        budget_release(given);
        return null_mut();
    }
    let frame_w = 1.max((width as f64 * scale) as c_int);
    let frame_h = 1.max((height as f64 * scale) as c_int);

    let mut frames = Box::new(AnimationFrames { textures: Vec::new(), delays: Vec::new(),
                                                play_count: src.play_count(), width, height, reserved: given });
    let cancelled = || gio::g_cancellable_is_cancelled(cancellable) != FALSE;
    let mut delay: c_uint = 0;
    while (frames.textures.len() as c_uint) < count && !cancelled() && src.next_frame(&mut delay) {
        let texture = src.canvas_texture(frame_w, frame_h);
        if texture.is_null() {
            break;
        }
        frames.textures.push(gdk::Texture::from_glib_full(texture));
        frames.delays.push(delay);
    }
    drop(src);
    if frames.textures.len() < 2 || cancelled() {
        return null_mut(); // frames dropped: the budget given back
    }
    Box::into_raw(frames)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LookinAnimation {
        pub frames: RefCell<Option<Box<AnimationFrames>>>,
        pub current: Cell<usize>,
        pub plays_done: Cell<c_uint>,
        pub timer: RefCell<Option<glib::SourceId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LookinAnimation {
        const NAME: &'static str = "LookinAnimation";
        type Type = super::LookinAnimation;
        type ParentType = glib::Object;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for LookinAnimation {
        fn dispose(&self) {
            if let Some(id) = self.timer.take() {
                id.remove();
            }
            self.frames.replace(None);
        }
    }

    impl PaintableImpl for LookinAnimation {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            if let Some(frames) = self.frames.borrow().as_ref() {
                frames.textures[self.current.get()].snapshot(snapshot, width, height);
            }
        }

        fn intrinsic_width(&self) -> i32 {
            self.frames.borrow().as_ref().map_or(0, |f| f.width)
        }

        fn intrinsic_height(&self) -> i32 {
            self.frames.borrow().as_ref().map_or(0, |f| f.height)
        }
    }
}

glib::wrapper! {
    pub struct LookinAnimation(ObjectSubclass<imp::LookinAnimation>) @implements gdk::Paintable;
}

/// The GType of LookinAnimation (G_DECLARE_FINAL_TYPE)
#[no_mangle]
pub extern "C" fn lookin_animation_get_type() -> glib::ffi::GType {
    use glib::translate::IntoGlib;
    LookinAnimation::static_type().into_glib()
}

fn schedule(anim: &LookinAnimation) {
    let imp = anim.imp();
    let delay = imp.frames.borrow().as_ref().map_or(0, |f| f.delays[imp.current.get()]);
    let weak = anim.downgrade();
    let id = glib::timeout_add_local_once(Duration::from_millis(delay.max(20) as u64), move || {
        if let Some(anim) = weak.upgrade() {
            on_tick(&anim);
        }
    });
    imp.timer.replace(Some(id));
}

fn on_tick(anim: &LookinAnimation) {
    let imp = anim.imp();
    imp.timer.replace(None);
    let (len, play_count) = match imp.frames.borrow().as_ref() {
        Some(f) => (f.textures.len(), f.play_count),
        None => return,
    };
    let mut next = imp.current.get() + 1;
    if next >= len {
        imp.plays_done.set(imp.plays_done.get() + 1);
        if play_count != 0 && imp.plays_done.get() >= play_count {
            return; // stays on the last frame
        }
        next = 0;
    }
    imp.current.set(next);
    anim.invalidate_contents();
    schedule(anim);
}

/// Paintable playing frames (takes ownership of them); main thread
///
/// # Safety
/// NULL or frames of animation_frames_load().
#[no_mangle]
pub unsafe extern "C" fn lookin_animation_new(frames: *mut AnimationFrames) -> *mut gdkffi::GdkPaintable {
    if frames.is_null() || (*frames).textures.is_empty() {
        return_if_fail_warning(c"lookin_animation_new", c"frames != NULL && frames->textures->len > 0");
        return null_mut();
    }
    adopt();
    let anim: LookinAnimation = glib::Object::new();
    anim.imp().frames.replace(Some(Box::from_raw(frames)));
    schedule(&anim);
    anim.upcast::<gdk::Paintable>().into_glib_ptr()
}
