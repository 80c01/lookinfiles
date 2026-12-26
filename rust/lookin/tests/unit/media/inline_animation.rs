//! Unit tests of inline_animation (rust/lookin/src/media/inline_animation.rs):
//! a still picture gives a static fit image; an animated GIF shows its first
//! frame, flagged as changing, then plays once its frames are decoded and
//! ends on its last frame; released at once, its decoding stops. Needs a
//! display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gif_writer::{gif_begin, gif_finish, gif_frame};
use crate::support::gui::{pixbuf, texture_drawn, texture_pixel};
use crate::support::{tmp_dir, Suite};
use gtk4::gdk::PaintableFlags;
use gtk4::prelude::*;
use lookin::media::image_utils::image_from_file;
use lookin::media::inline_animation::inline_image;

pub const SUITE: Suite = Suite { name: "inline_animation", display: true, cases: &[("images", images)], ..Suite::BASE };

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

    let pix = image_from_file(gif.as_os_str().as_encoded_bytes(), 0).expect("a picture");
    let p = inline_image(&pix, None);
    assert_eq!((p.intrinsic_width(), p.intrinsic_height()), (6, 4));
    assert!(p.flags().is_empty()); // an animation comes
    let red = || texture_pixel(&texture_drawn(&p, 6.0, 4.0), 0, 0)[2];
    assert_eq!(red(), 255); // the first frame
                            // Decoded, played once (3 frames of 20 ms): ends on blue
    spin(600);
    assert_eq!(red(), 0);
    // Decoded at the picture's size
    let t = texture_drawn(&p, 6.0, 4.0);
    assert_eq!((t.width(), t.height()), (6, 4));
    drop(p);
    // Released at once: its decoding is cancelled, nothing left behind
    drop(inline_image(&pix, None));
    spin(100);

    // A still picture
    let p = inline_image(&pixbuf(5, 3, false, 0x00ff00ff), None);
    assert_eq!(p.flags(), PaintableFlags::CONTENTS);
    assert_eq!(p.intrinsic_width(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}
