//! The slide model of src/office/slide_render.h, as the C tests read and set
//! it (the Rust keeps its fields crate-private): `#[repr(C)]` mirrors used
//! through pointer casts.

use glib::ffi::{GArray, GBytes, GPtrArray};
use std::ffi::{c_char, c_int, c_uint};

// src/office/slide_render.h
pub const SLIDE_NO_COLOR: u32 = 0xFFFF_FFFF;
pub const SLIDE_ALIGN_CENTER: c_int = 1;
pub const SLIDE_ALIGN_JUSTIFY: c_int = 3;
pub const SLIDE_ANCHOR_MIDDLE: c_int = 1;
pub const SLIDE_ANCHOR_BOTTOM: c_int = 2;
pub const SLIDE_GEOM_ELLIPSE: c_int = 2;
pub const SLIDE_GEOM_PENTAGON: c_int = 14;
pub const SLIDE_GEOM_PATH: c_int = 15;
pub const SLIDE_PATH_CURVE: c_int = 2;
pub const SLIDE_PATH_CLOSE: c_int = 3;

/// SlideRun
#[repr(C)]
pub struct SlideRun {
    pub text: *mut c_char,
    pub font: *mut c_char,
    pub size: f64,
    pub bold: c_int,
    pub italic: c_int,
    pub underline: c_int,
    pub strike: c_int,
    pub baseline: c_int,
    pub color: u32,
}

/// SlideParagraph
#[repr(C)]
pub struct SlideParagraph {
    pub runs: *mut GPtrArray,
    pub align: c_int,
    pub left: f64,
    pub indent: f64,
    pub space_before: f64,
    pub space_after: f64,
    pub line_spacing: f64,
    pub bullet: *mut c_char,
    pub bullet_color: u32,
    pub bullet_scale: f64,
    pub bullet_font: *mut c_char,
    pub size: f64,
}

/// SlideCell
#[repr(C)]
pub struct SlideCell {
    pub paragraphs: *mut GPtrArray,
    pub fill: u32,
    pub col_span: c_uint,
    pub row_span: c_uint,
    pub merged: c_int,
    pub anchor: c_int,
}

/// SlideTable
#[repr(C)]
pub struct SlideTable {
    pub rows: c_uint,
    pub cols: c_uint,
    pub col_widths: *mut f64,
    pub row_heights: *mut f64,
    pub cells: *mut SlideCell,
    pub border: u32,
}

/// SlidePathStep
#[repr(C)]
pub struct SlidePathStep {
    pub op: c_int,
    pub x: [f64; 3],
    pub y: [f64; 3],
}

/// SlideShape
#[repr(C)]
pub struct SlideShape {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rotation: f64,
    pub flip_h: c_int,
    pub flip_v: c_int,
    pub geometry: c_int,
    pub path: *mut GArray,
    pub path_w: f64,
    pub path_h: f64,
    pub fill: u32,
    pub fill_end: u32,
    pub gradient_angle: f64,
    pub line: u32,
    pub line_width: f64,
    pub fill_opacity: f64,
    pub line_opacity: f64,
    pub line_dashed: c_int,
    pub shadow: u32,
    pub shadow_dx: f64,
    pub shadow_dy: f64,
    pub shadow_opacity: f64,
    pub picture: *mut GBytes,
    pub picture_tile_w: f64,
    pub picture_tile_h: f64,
    pub paragraphs: *mut GPtrArray,
    pub anchor: c_int,
    pub inset_left: f64,
    pub inset_top: f64,
    pub inset_right: f64,
    pub inset_bottom: f64,
    pub no_wrap: c_int,
    pub font_scale: f64,
    pub shrink_to_fit: c_int,
    pub table: *mut SlideTable,
}

/// Slide
#[repr(C)]
pub struct Slide {
    pub title: *mut c_char,
    pub background: u32,
    pub background_end: u32,
    pub background_picture: *mut GBytes,
    pub background_tile_w: f64,
    pub background_tile_h: f64,
    pub shapes: *mut GPtrArray,
    pub notes: *mut c_char,
}

/// SlideDeck
#[repr(C)]
pub struct SlideDeck {
    pub width: f64,
    pub height: f64,
    pub font: *mut c_char,
    pub slides: *mut GPtrArray,
}
