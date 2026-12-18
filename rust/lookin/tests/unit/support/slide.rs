//! The slide model of office/slide_render.rs for the tests, with the
//! constants its module keeps private and helpers to read it as text.

use std::ffi::c_int;

pub use lookin::office::slide_render::{
    Slide, SlideCell, SlideDeck, SlideParagraph, SlideRun, SlideShape, SlideTable, SLIDE_ALIGN_CENTER,
    SLIDE_ALIGN_JUSTIFY, SLIDE_ANCHOR_BOTTOM, SLIDE_ANCHOR_MIDDLE, SLIDE_NO_COLOR,
};
pub const SLIDE_GEOM_ELLIPSE: c_int = 2;
pub const SLIDE_GEOM_PENTAGON: c_int = 14;
pub const SLIDE_GEOM_PATH: c_int = 15;
pub const SLIDE_PATH_CURVE: c_int = 2;
pub const SLIDE_PATH_CLOSE: c_int = 3;

/// Text of bytes (lossy: the tests compare it with literals)
pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Text of optional bytes
pub fn opt_text(b: Option<&Vec<u8>>) -> Option<String> {
    b.map(|b| text(b))
}

/// The text of a shape, as slide_shape_text() gave it
pub fn shape_text(s: &SlideShape) -> String {
    text(&s.text())
}
