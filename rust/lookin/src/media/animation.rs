//! Animated GIF and WebP for the preview text view (see
//! media/animation.rs): the frames are decoded and scaled in a worker
//! thread (animation_frames_load()), then played by a GdkPaintable on a
//! timer while it exists; it stops when it is released.
#![forbid(unsafe_code)]

use crate::gtk_glue::adopt;
use crate::media::gif_decoder::GifDecoder;
use crate::media::image_utils::{pixbuf_from_rgba, texture_new_for_pixbuf};
use crate::media::webp_decoder::WebpDecoder;
use gtk4::gdk;
use gtk4::gdk_pixbuf::InterpType;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::sync::Mutex;
use std::time::Duration;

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

/// A GIF or a WebP decoder: one of them is set
struct Source {
    gif: Option<GifDecoder>,
    webp: Option<WebpDecoder>,
}

impl Source {
    fn open(path: &[u8]) -> Option<Source> {
        let data = crate::glib::map_file(&crate::glib::cstring(path)).ok()?;
        if data.len() > MAX_FILE_BYTES {
            return None;
        }
        let webp = WebpDecoder::new(&data);
        let gif = if webp.is_none() { GifDecoder::new(&data).ok() } else { None };
        if webp.is_none() && gif.is_none() {
            None
        } else {
            Some(Source { gif, webp })
        }
    }

    fn frame_count(&self) -> c_uint {
        match &self.gif {
            Some(gif) => gif.frame_count(),
            None => self.webp.as_ref().map_or(0, WebpDecoder::frame_count),
        }
    }

    fn play_count(&self) -> c_uint {
        match &self.gif {
            Some(gif) => gif.play_count(),
            None => self.webp.as_ref().map_or(0, WebpDecoder::play_count),
        }
    }

    /// The next frame on the canvas: its delay
    fn next_frame(&mut self) -> Option<c_uint> {
        match &mut self.gif {
            Some(gif) => gif.next_frame(),
            None => self.webp.as_mut().and_then(WebpDecoder::next_frame),
        }
    }

    /// Texture of the decoder's canvas scaled to width x height
    fn canvas_texture(&self, width: c_int, height: c_int) -> Option<gdk::Texture> {
        let (w, h, pixels) = match (&self.gif, &self.webp) {
            (Some(gif), _) => (gif.width(), gif.height(), gif.canvas()),
            (None, Some(webp)) => (webp.width(), webp.height(), webp.canvas()),
            (None, None) => return None,
        };
        // A copy of the pixels: the canvas changes with the next frame
        let canvas = pixbuf_from_rgba(pixels, w, h);
        let frame = if w == width && h == height {
            canvas
        } else {
            canvas.scale_simple(width, height, InterpType::Bilinear)?
        };
        Some(texture_new_for_pixbuf(&frame))
    }
}

/// Frames of the GIF or WebP file at path, shown at width x height pixels.
/// None if the file is not animated (one image or less) or cannot be read.
/// A long animation is decoded smaller, and drawn scaled up, to stay in a
/// memory budget shared by all of them; None when that would be too small to
/// be of use, or when cancelled. Blocking: worker thread only.
pub fn animation_frames_load(path: &[u8], width: c_int, height: c_int, cancellable: Option<&gio::Cancellable>)
                             -> Option<Box<AnimationFrames>> {
    let mut src = Source::open(path)?;
    let count = src.frame_count();
    if count < 2 {
        return None;
    }
    let width = width.max(1);
    let height = height.max(1);
    let need = width as f64 * height as f64 * 4.0 * count as f64;
    let given = budget_take(need.min(MAX_FRAMES_BYTES as f64) as i64);
    let scale = 1.0f64.min((given as f64 / need).sqrt());
    if scale < MIN_FRAME_SCALE {
        budget_release(given);
        return None;
    }
    let frame_w = 1.max((width as f64 * scale) as c_int);
    let frame_h = 1.max((height as f64 * scale) as c_int);

    let mut frames = Box::new(AnimationFrames { textures: Vec::new(), delays: Vec::new(),
                                                play_count: src.play_count(), width, height, reserved: given });
    let cancelled = || cancellable.is_some_and(|c| c.is_cancelled());
    while (frames.textures.len() as c_uint) < count && !cancelled() {
        let Some(delay) = src.next_frame() else { break };
        let Some(texture) = src.canvas_texture(frame_w, frame_h) else { break };
        frames.textures.push(texture);
        frames.delays.push(delay);
    }
    drop(src);
    if frames.textures.len() < 2 || cancelled() {
        return None; // frames dropped: the budget given back
    }
    Some(frames)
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
pub fn lookin_animation_new(frames: Box<AnimationFrames>) -> gdk::Paintable {
    adopt();
    let anim: LookinAnimation = glib::Object::new();
    anim.imp().frames.replace(Some(frames));
    schedule(&anim);
    anim.upcast()
}
