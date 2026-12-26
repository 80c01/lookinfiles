//! The slide model of office/slide_render.rs for the tests, with the
//! constants its module keeps private and helpers to read it as text.

pub use lookin::office::slide_render::{
    Slide, SlideCell, SlideDeck, SlideParagraph, SlideRun, SlideShape, SlideTable, SLIDE_NO_COLOR,
};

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
