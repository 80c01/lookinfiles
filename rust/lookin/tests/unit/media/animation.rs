//! Unit tests of animation (rust/lookin/src/media/animation.rs): frames of a
//! GIF (one frame: none; cancelled: none; refused when the memory budget
//! would make them too small), a paintable playing them at their size, stopping
//! on the last frame after its plays, a frame at least 20 ms. Needs a
//! display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gif_writer::{gif_begin, gif_finish, gif_frame};
use crate::support::gui::{texture_drawn, texture_pixel};
use crate::support::{tmp_dir, Suite};
use gtk4::gdk::Paintable;
use gtk4::prelude::*;
use lookin::media::animation::{animation_frames_load, lookin_animation_new, AnimationFrames};
use std::cell::Cell;
use std::path::{Path, PathBuf};

fn load_frames(path: &Path, w: i32, h: i32, cancel: Option<&gtk4::gio::Cancellable>) -> Option<Box<AnimationFrames>> {
    animation_frames_load(path.as_os_str().as_encoded_bytes(), w, h, cancel)
}

fn paintable(frames: Option<Box<AnimationFrames>>) -> Paintable {
    lookin_animation_new(frames.expect("frames")).upcast()
}

pub const SUITE: Suite = Suite {
    name: "animation",
    display: true,
    cases: &[("load", load), ("play", play)],
    ..Suite::BASE
};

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

fn red_of_frame(p: &Paintable) -> u8 {
    texture_pixel(&texture_drawn(p, 4.0, 2.0), 0, 0)[2]
}

thread_local! {
    static INVALIDATIONS: Cell<i32> = const { Cell::new(0) };
}

fn connect_invalidate(p: &Paintable) {
    p.connect_invalidate_contents(|_| INVALIDATIONS.set(INVALIDATIONS.get() + 1));
}

fn load() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("animation-XXXXXX");
    let one = write_gif(&dir, "one.gif", 1, 0, 5);
    let three = write_gif(&dir, "three.gif", 3, 0, 5);
    let missing = dir.join("none.gif");
    assert!(load_frames(&one, 4, 2, None).is_none());
    assert!(load_frames(&missing, 4, 2, None).is_none());
    let cancel = gtk4::gio::Cancellable::new();
    cancel.cancel();
    assert!(load_frames(&three, 4, 2, Some(&cancel)).is_none());
    let frames = load_frames(&three, 40, 20, None);
    assert!(frames.is_some());
    let p = paintable(frames);
    assert_eq!(p.intrinsic_width(), 40);
    assert_eq!(p.intrinsic_height(), 20);
    drop(p);
    // Too big for the budget of one animation (256 MB) to show it at a
    // quarter of its size at least: refused
    for _ in 0..3 {
        assert!(load_frames(&three, 30000, 30000, None).is_none());
    }
    // The budget given back each time (512 MB in all): a small one still loads
    let frames = load_frames(&three, 4, 2, None);
    assert!(frames.is_some());
    drop(frames);
    let _ = std::fs::remove_dir_all(&dir);
}

fn play() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("animation-XXXXXX");
    // 3 frames, red / green / blue, a loop count of 2 (played 3 times), 20 ms
    // a frame (0 or 1 cs would be 100 ms)
    let twice = write_gif(&dir, "twice.gif", 3, 2, 2);
    let p = paintable(load_frames(&twice, 4, 2, None));
    connect_invalidate(&p);
    INVALIDATIONS.set(0);
    assert_eq!(red_of_frame(&p), 255); // frame 0: red
    spin(10);
    assert_eq!(INVALIDATIONS.get(), 0); // 20 ms at least
    spin(400);
    // Played 3 times: 8 changes, ended on the last frame (blue)
    assert_eq!(INVALIDATIONS.get(), 8);
    assert_eq!(red_of_frame(&p), 0);
    drop(p);
    // Forever: still going
    let forever = write_gif(&dir, "forever.gif", 2, 0, 2);
    let p = paintable(load_frames(&forever, 4, 2, None));
    connect_invalidate(&p);
    INVALIDATIONS.set(0);
    spin(400);
    assert!(INVALIDATIONS.get() > 6);
    drop(p);
    spin(50); // the timer gone with it
    let _ = std::fs::remove_dir_all(&dir);
}
