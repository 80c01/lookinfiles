//! Slides of presentations (.pptx, .ppt, .odp) drawn like PowerPoint draws
//! them (office/slide_render.rs): the model of the slides (plain Rust,
//! filled by the readers) and its drawing with cairo and Pango into a
//! picture per slide, and the preview of a deck.

#![forbid(unsafe_code)]

use crate::formats::png_encode::{png_encode_xrgb32, PNG_ENCODE_FAST};
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::OwnedDoc;
use gtk4::cairo;
use gtk4::gdk_pixbuf;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, CStr};

pub const SLIDE_NO_COLOR: u32 = 0xFFFF_FFFF;

/// SlideAlign
pub const SLIDE_ALIGN_LEFT: c_int = 0;
pub const SLIDE_ALIGN_CENTER: c_int = 1;
pub const SLIDE_ALIGN_RIGHT: c_int = 2;
pub const SLIDE_ALIGN_JUSTIFY: c_int = 3;

/// SlideAnchor
pub const SLIDE_ANCHOR_TOP: c_int = 0;
pub const SLIDE_ANCHOR_MIDDLE: c_int = 1;
pub const SLIDE_ANCHOR_BOTTOM: c_int = 2;

const RENDER_WIDTH: f64 = 960.0; // pixels of a slide picture
const DEFAULT_FONT: &CStr = c"sans"; // fallback family of Pango
const ROUND_RECT_RATIO: f64 = 0.1667;
const NO_COLOR: u32 = 0xFFFF_FFFF; // SLIDE_NO_COLOR
const IMAGE_ZOOM_MAX: f64 = 3.0; // PREVIEW_DOC_IMAGE_ZOOM_MAX

const ALIGN_CENTER: c_int = 1; // SlideAlign
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;
const ANCHOR_MIDDLE: c_int = 1; // SlideAnchor
const ANCHOR_BOTTOM: c_int = 2;

// SlideGeometry
const GEOM_RECT: c_int = 0;
const GEOM_ROUND_RECT: c_int = 1;
const GEOM_ELLIPSE: c_int = 2;
const GEOM_LINE: c_int = 3;
const GEOM_TRIANGLE: c_int = 4;
const GEOM_RIGHT_TRIANGLE: c_int = 5;
const GEOM_DIAMOND: c_int = 6;
const GEOM_PARALLELOGRAM: c_int = 7;
const GEOM_HEXAGON: c_int = 8;
const GEOM_RIGHT_ARROW: c_int = 9;
const GEOM_LEFT_ARROW: c_int = 10;
const GEOM_UP_ARROW: c_int = 11;
const GEOM_DOWN_ARROW: c_int = 12;
const GEOM_CHEVRON: c_int = 13;
const GEOM_PENTAGON: c_int = 14;
const GEOM_PATH: c_int = 15;

// SlidePathOp
const PATH_MOVE: c_int = 0;
const PATH_LINE: c_int = 1;
const PATH_CURVE: c_int = 2;
const PATH_CLOSE: c_int = 3;

const STYLE_DIM: c_int = 2; // PreviewStyle
const STYLE_SECTION: c_int = 3;
const STYLE_ITALIC: c_int = 5;

const PANGO_SCALE: f64 = pango::SCALE as f64;

/// A step of a custom outline (SlidePathOp and its points)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlidePathStep {
    pub op: c_int,
    pub x: [f64; 3],
    pub y: [f64; 3],
}

/// A run of text in one format
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlideRun {
    pub text: Vec<u8>,
    pub font: Option<Vec<u8>>, // None: the deck's
    pub size: f64,             // points
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub baseline: c_int, // > 0 superscript, < 0 subscript
    pub color: u32,
}

/// A paragraph of a text box or a cell
#[derive(Clone, Debug, PartialEq)]
pub struct SlideParagraph {
    pub runs: Vec<SlideRun>,
    pub align: c_int, // SlideAlign
    pub left: f64,    // points
    pub indent: f64,
    pub space_before: f64,
    pub space_after: f64,
    pub line_spacing: f64, // factor, 0: single
    pub bullet: Option<Vec<u8>>,
    pub bullet_color: u32,
    pub bullet_scale: f64,
    pub bullet_font: Option<Vec<u8>>,
    pub size: f64, // of an empty paragraph, and of its new runs
}

/// A cell of a table
#[derive(Clone, Debug, PartialEq)]
pub struct SlideCell {
    pub paragraphs: Vec<SlideParagraph>,
    pub fill: u32,
    pub col_span: c_uint,
    pub row_span: c_uint,
    pub merged: bool, // covered by a spanning cell
    pub anchor: c_int,
}

/// A table: rows x cols cells, row by row
#[derive(Clone, Debug, PartialEq)]
pub struct SlideTable {
    pub rows: c_uint,
    pub cols: c_uint,
    pub col_widths: Vec<f64>,  // points
    pub row_heights: Vec<f64>, // points, at least
    pub cells: Vec<SlideCell>,
    pub border: u32,
}

/// A shape of a slide, in points
#[derive(Clone, Debug)]
pub struct SlideShape {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub rotation: f64, // degrees, clockwise
    pub flip_h: bool,
    pub flip_v: bool,
    pub geometry: c_int,
    pub path: Option<Vec<SlidePathStep>>, // GEOM_PATH, in a path_w x path_h box
    pub path_w: f64,
    pub path_h: f64,
    pub fill: u32,
    pub fill_end: u32, // gradient
    pub gradient_angle: f64,
    pub line: u32,
    pub line_width: f64,
    pub fill_opacity: f64,
    pub line_opacity: f64,
    pub line_dashed: bool,
    pub shadow: u32,
    pub shadow_dx: f64,
    pub shadow_dy: f64,
    pub shadow_opacity: f64,
    pub picture: Option<::glib::Bytes>, // encoded
    pub picture_tile_w: f64,
    pub picture_tile_h: f64,
    pub paragraphs: Vec<SlideParagraph>,
    pub anchor: c_int,
    pub inset_left: f64,
    pub inset_top: f64,
    pub inset_right: f64,
    pub inset_bottom: f64,
    pub no_wrap: bool,
    pub font_scale: f64,
    pub shrink_to_fit: bool,
    pub table: Option<Box<SlideTable>>,
}

/// A slide
#[derive(Clone, Debug)]
pub struct Slide {
    pub title: Option<Vec<u8>>,
    pub background: u32,
    pub background_end: u32, // gradient
    pub background_picture: Option<::glib::Bytes>,
    pub background_tile_w: f64,
    pub background_tile_h: f64,
    pub shapes: Vec<SlideShape>,
    pub notes: Option<Vec<u8>>,
}

/// A deck of slides, width x height points
#[derive(Clone, Debug)]
pub struct SlideDeck {
    pub width: f64,
    pub height: f64,
    pub font: Option<Vec<u8>>,
    pub slides: Vec<Slide>,
}

/// MAX() and MIN() of glib.h: the second when the comparison fails (NaN)
fn cmax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn cmin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// CLAMP() of glib.h (NaN stays NaN)
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

// ---- Model ----

impl SlideDeck {
    /// An empty deck (720 x 540 points when a size is not positive)
    pub fn new(width: f64, height: f64) -> SlideDeck {
        SlideDeck {
            width: if width > 0.0 { width } else { 720.0 },
            height: if height > 0.0 { height } else { 540.0 },
            font: None,
            slides: Vec::new(),
        }
    }
}

impl Slide {
    /// A white slide
    pub fn new() -> Slide {
        Slide {
            title: None,
            background: 0xFFFFFF,
            background_end: NO_COLOR,
            background_picture: None,
            background_tile_w: 0.0,
            background_tile_h: 0.0,
            shapes: Vec::new(),
            notes: None,
        }
    }
}

impl Default for Slide {
    fn default() -> Self {
        Slide::new()
    }
}

impl SlideShape {
    /// A rectangle with no fill, no line, the insets of PowerPoint
    pub fn new() -> SlideShape {
        SlideShape {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            geometry: GEOM_RECT,
            path: None,
            path_w: 0.0,
            path_h: 0.0,
            fill: NO_COLOR,
            fill_end: NO_COLOR,
            gradient_angle: 0.0,
            line: NO_COLOR,
            line_width: 0.75,
            fill_opacity: 1.0,
            line_opacity: 1.0,
            line_dashed: false,
            shadow: NO_COLOR,
            shadow_dx: 0.0,
            shadow_dy: 0.0,
            shadow_opacity: 0.0,
            picture: None,
            picture_tile_w: 0.0,
            picture_tile_h: 0.0,
            paragraphs: Vec::new(),
            anchor: SLIDE_ANCHOR_TOP,
            inset_left: 7.2,
            inset_top: 3.6,
            inset_right: 7.2,
            inset_bottom: 3.6,
            no_wrap: false,
            font_scale: 1.0,
            shrink_to_fit: false,
            table: None,
        }
    }

    /// Its text: the paragraphs then the cells, a line per paragraph
    pub fn text(&self) -> Vec<u8> {
        let mut out = Vec::new();
        append_paragraphs_text(&mut out, &self.paragraphs);
        if let Some(t) = &self.table {
            for c in &t.cells {
                append_paragraphs_text(&mut out, &c.paragraphs);
            }
        }
        out
    }
}

impl Default for SlideShape {
    fn default() -> Self {
        SlideShape::new()
    }
}

impl SlideParagraph {
    /// An empty paragraph, 18 points
    pub fn new() -> SlideParagraph {
        SlideParagraph {
            runs: Vec::new(),
            align: SLIDE_ALIGN_LEFT,
            left: 0.0,
            indent: 0.0,
            space_before: 0.0,
            space_after: 0.0,
            line_spacing: 0.0,
            bullet: None,
            bullet_color: NO_COLOR,
            bullet_scale: 0.0,
            bullet_font: None,
            size: 18.0,
        }
    }

    /// A new run of text (made valid UTF-8) at the paragraph's size
    pub fn add_run(&mut self, text: &[u8]) -> &mut SlideRun {
        let run = SlideRun { text: glib::make_valid(text), size: self.size, ..SlideRun::default() };
        self.runs.push(run);
        self.runs.last_mut().expect("the run just added")
    }
}

impl Default for SlideParagraph {
    fn default() -> Self {
        SlideParagraph::new()
    }
}

impl SlideTable {
    /// A table of empty cells
    pub fn new(rows: c_uint, cols: c_uint) -> SlideTable {
        let cell = SlideCell {
            paragraphs: Vec::new(),
            fill: NO_COLOR,
            col_span: 1,
            row_span: 1,
            merged: false,
            anchor: SLIDE_ANCHOR_TOP,
        };
        let n = rows as usize * cols as usize;
        SlideTable {
            rows,
            cols,
            col_widths: vec![0.0; cols as usize],
            row_heights: vec![0.0; rows as usize],
            cells: vec![cell; n],
            border: 0x000000,
        }
    }

    /// The cell at row, col (None out of the table)
    pub fn cell(&mut self, row: c_uint, col: c_uint) -> Option<&mut SlideCell> {
        if row < self.rows && col < self.cols {
            self.cells.get_mut((row * self.cols + col) as usize)
        } else {
            None
        }
    }

    /// The cell at row, col to read
    pub fn cell_at(&self, row: c_uint, col: c_uint) -> Option<&SlideCell> {
        if row < self.rows && col < self.cols {
            self.cells.get((row * self.cols + col) as usize)
        } else {
            None
        }
    }
}

fn append_paragraphs_text(out: &mut Vec<u8>, paragraphs: &[SlideParagraph]) {
    for p in paragraphs {
        let mut line = Vec::new();
        for r in &p.runs {
            line.extend_from_slice(glib::until_nul(&r.text));
        }
        let line = glib::strip(&line);
        if !line.is_empty() {
            if !out.is_empty() {
                out.push(b'\n');
            }
            out.extend_from_slice(line);
        }
    }
}

// ---- Drawing ----
//
// cairo latches its errors in the context (a failed fill or paint leaves it
// in error, every later call does nothing): the results are not checked,
// as the C did not check them.

fn rgb_parts(rgb: u32) -> (f64, f64, f64) {
    (((rgb >> 16) & 0xFF) as f64 / 255.0, ((rgb >> 8) & 0xFF) as f64 / 255.0, (rgb & 0xFF) as f64 / 255.0)
}

fn set_color(cr: &cairo::Context, rgb: u32) {
    let (r, g, b) = rgb_parts(rgb);
    cr.set_source_rgb(r, g, b);
}

/// Linear gradient over the box (x, y, w, h), angle in degrees
#[allow(clippy::too_many_arguments)]
fn set_gradient(cr: &cairo::Context, from: u32, to: u32, angle: f64, x: f64, y: f64, w: f64, h: f64) {
    let a = angle * std::f64::consts::PI / 180.0;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (dx, dy) = (a.cos() * w / 2.0, a.sin() * h / 2.0);
    let pat = cairo::LinearGradient::new(cx - dx, cy - dy, cx + dx, cy + dy);
    let (r, g, b) = rgb_parts(from);
    pat.add_color_stop_rgb(0.0, r, g, b);
    let (r, g, b) = rgb_parts(to);
    pat.add_color_stop_rgb(1.0, r, g, b);
    let _ = cr.set_source(&pat);
}

thread_local! {
    /// The pictures decoded while slide_deck_preview() draws a deck, on this
    /// thread ((bytes, w, h) -> surface): a background or a logo on every
    /// slide is decoded once. None outside slide_deck_preview().
    static PICTURE_CACHE: RefCell<Option<HashMap<(usize, c_int, c_int), cairo::ImageSurface>>> = const { RefCell::new(None) };
}

/// Cairo surface of an encoded picture (premultiplied ARGB) for drawing it
/// want_w x want_h pixels (decoded no larger; 0: its own size), None if the
/// format cannot be decoded
fn picture_surface(picture: &gtk4::glib::Bytes, want_w: c_int, want_h: c_int) -> Option<cairo::ImageSurface> {
    let bytes: &[u8] = picture;
    let key = (bytes.as_ptr() as usize, want_w, want_h);
    let cached = PICTURE_CACHE.with_borrow(|c| c.as_ref().and_then(|m| m.get(&key).cloned()));
    if cached.is_some() {
        return cached;
    }
    let loader = gdk_pixbuf::PixbufLoader::new();
    // Decode at most at the size drawn: JPEG then scales while decoding
    // (much faster), and fewer pixels are converted
    loader.connect_size_prepared(move |loader, w, h| {
        let nw = if want_w > 0 && want_w < w { want_w } else { w };
        let nh = if want_h > 0 && want_h < h { want_h } else { h };
        if nw != w || nh != h {
            loader.set_size(nw, nh);
        }
    });
    let ok = loader.write(bytes).is_ok();
    let ok = loader.close().is_ok() && ok;
    let pix = if ok { loader.pixbuf()? } else { return None };
    let (w, h) = (pix.width(), pix.height());
    let n = pix.n_channels() as usize;
    let stride = pix.rowstride() as usize;
    let alpha = pix.has_alpha();
    let src = pix.read_pixel_bytes();
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    let dstride = surface.stride() as usize;
    {
        // Over cairo's limits: not drawn
        let mut dst = surface.data().ok()?;
        for y in 0..h as usize {
            for x in 0..w as usize {
                let at = y * stride + x * n;
                let Some(p) = src.get(at..at + n.min(4)) else { continue };
                let a = if alpha { p[3] as u32 } else { 255 };
                let (r, g, b) = (p[0] as u32 * a / 255, p[1] as u32 * a / 255, p[2] as u32 * a / 255);
                let px = (a << 24) | (r << 16) | (g << 8) | b;
                let d = y * dstride + x * 4;
                dst[d..d + 4].copy_from_slice(&px.to_ne_bytes());
            }
        }
    } // marked dirty here
    PICTURE_CACHE.with_borrow_mut(|c| {
        if let Some(m) = c.as_mut() {
            m.insert(key, surface.clone());
        }
    });
    Some(surface)
}

/// Device pixels of a user-space length along x, and along y
fn device_length(cr: &cairo::Context, dx: f64, dy: f64) -> c_int {
    let (dx, dy) = cr.user_to_device_distance(dx, dy).unwrap_or((dx, dy));
    dx.hypot(dy).ceil() as c_int
}

/// A picture stretched over the box, or repeated at tile_w x tile_h pixels
/// when they are positive, with an opacity
#[allow(clippy::too_many_arguments)]
fn draw_picture(
    cr: &cairo::Context,
    data: &gtk4::glib::Bytes,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    tile_w: f64,
    tile_h: f64,
    alpha: f64,
) {
    let tiled = tile_w > 0.0 && tile_h > 0.0;
    let (box_w, box_h) = if tiled { (tile_w, tile_h) } else { (w, h) };
    if !(w > 0.0) || !(h > 0.0) {
        return;
    }
    let Some(surface) = picture_surface(data, device_length(cr, box_w, 0.0), device_length(cr, 0.0, box_h)) else {
        return;
    };
    let pw = surface.width() as f64;
    let ph = surface.height() as f64;
    let _ = cr.save();
    cr.rectangle(x, y, w, h);
    cr.clip();
    cr.translate(x, y);
    cr.scale(if tiled { tile_w / pw } else { w / pw }, if tiled { tile_h / ph } else { h / ph });
    let _ = cr.set_source_surface(&surface, 0.0, 0.0);
    let source = cr.source();
    source.set_filter(cairo::Filter::Good);
    if tiled {
        source.set_extend(cairo::Extend::Repeat);
    }
    let _ = cr.paint_with_alpha(clamp(alpha, 0.0, 1.0));
    let _ = cr.restore();
}

fn polygon(cr: &cairo::Context, pts: &[(f64, f64)]) {
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(x, y);
        } else {
            cr.line_to(x, y);
        }
    }
    cr.close_path();
}

/// Outline of a geometry in the box (0, 0, w, h)
fn geometry_path(cr: &cairo::Context, s: &SlideShape, w: f64, h: f64) {
    use std::f64::consts::PI;
    let m = cmin(w, h);
    match s.geometry {
        GEOM_ROUND_RECT => {
            let r = m * ROUND_RECT_RATIO;
            cr.new_sub_path();
            cr.arc(w - r, r, r, -PI / 2.0, 0.0);
            cr.arc(w - r, h - r, r, 0.0, PI / 2.0);
            cr.arc(r, h - r, r, PI / 2.0, PI);
            cr.arc(r, r, r, PI, 3.0 * PI / 2.0);
            cr.close_path();
        }
        GEOM_ELLIPSE => {
            if w > 0.0 && h > 0.0 {
                let _ = cr.save();
                cr.translate(w / 2.0, h / 2.0);
                cr.scale(w / 2.0, h / 2.0);
                cr.new_sub_path();
                cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * PI);
                let _ = cr.restore();
            }
        }
        GEOM_LINE => {
            cr.move_to(0.0, 0.0);
            cr.line_to(w, h);
        }
        GEOM_TRIANGLE => polygon(cr, &[(w / 2.0, 0.0), (w, h), (0.0, h)]),
        GEOM_RIGHT_TRIANGLE => polygon(cr, &[(0.0, 0.0), (w, h), (0.0, h)]),
        GEOM_DIAMOND => polygon(cr, &[(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)]),
        GEOM_PARALLELOGRAM => polygon(cr, &[(m * 0.25, 0.0), (w, 0.0), (w - m * 0.25, h), (0.0, h)]),
        GEOM_HEXAGON => polygon(
            cr,
            &[(m * 0.25, 0.0), (w - m * 0.25, 0.0), (w, h / 2.0), (w - m * 0.25, h), (m * 0.25, h), (0.0, h / 2.0)],
        ),
        GEOM_RIGHT_ARROW | GEOM_LEFT_ARROW => {
            let (head, t) = (cmin(m * 0.5, w), h * 0.25);
            let right = s.geometry == GEOM_RIGHT_ARROW;
            let pts = [
                (0.0, t),
                (w - head, t),
                (w - head, 0.0),
                (w, h / 2.0),
                (w - head, h),
                (w - head, h - t),
                (0.0, h - t),
            ];
            let pts: Vec<_> = pts.iter().map(|&(x, y)| (if right { x } else { w - x }, y)).collect();
            polygon(cr, &pts);
        }
        GEOM_UP_ARROW | GEOM_DOWN_ARROW => {
            let (head, t) = (cmin(m * 0.5, h), w * 0.25);
            let down = s.geometry == GEOM_DOWN_ARROW;
            let pts = [(t, h), (t, head), (0.0, head), (w / 2.0, 0.0), (w, head), (w - t, head), (w - t, h)];
            let pts: Vec<_> = pts.iter().map(|&(x, y)| (x, if down { h - y } else { y })).collect();
            polygon(cr, &pts);
        }
        GEOM_CHEVRON | GEOM_PENTAGON => {
            let tip = cmin(m * 0.5, w);
            let mut pts = vec![(0.0, 0.0), (w - tip, 0.0), (w, h / 2.0), (w - tip, h), (0.0, h)];
            if s.geometry == GEOM_CHEVRON {
                pts.push((tip, h / 2.0));
            }
            polygon(cr, &pts);
        }
        GEOM_PATH => {
            if let Some(path) = s.path.as_ref().filter(|_| s.path_w > 0.0 && s.path_h > 0.0) {
                let (sx, sy) = (w / s.path_w, h / s.path_h);
                for st in path {
                    match st.op {
                        PATH_MOVE => cr.move_to(st.x[0] * sx, st.y[0] * sy),
                        PATH_LINE => cr.line_to(st.x[0] * sx, st.y[0] * sy),
                        PATH_CURVE => cr.curve_to(
                            st.x[0] * sx,
                            st.y[0] * sy,
                            st.x[1] * sx,
                            st.y[1] * sy,
                            st.x[2] * sx,
                            st.y[2] * sy,
                        ),
                        PATH_CLOSE => cr.close_path(),
                        _ => {}
                    }
                }
            }
        }
        _ => cr.rectangle(0.0, 0.0, w, h), // GEOM_RECT and unknown ones
    }
}

// ---- Text ----

fn pango_align(a: c_int) -> pango::Alignment {
    match a {
        ALIGN_CENTER => pango::Alignment::Center,
        ALIGN_RIGHT => pango::Alignment::Right,
        _ => pango::Alignment::Left,
    }
}

fn add_attr(list: &pango::AttrList, attr: impl Into<pango::Attribute>, start: usize, end: usize) {
    let mut attr: pango::Attribute = attr.into();
    attr.set_start_index(start as u32);
    attr.set_end_index(end as u32);
    list.insert(attr);
}

fn add_color_attr(list: &pango::AttrList, rgb: u32, start: usize, end: usize) {
    let c = |shift: u32| (((rgb >> shift) & 0xFF) * 257) as u16;
    add_attr(list, pango::AttrColor::new_foreground(c(16), c(8), c(0)), start, end);
}

/// A font description of a family at size pixels (at least 1)
fn font_desc(family: &[u8], size: f64) -> pango::FontDescription {
    let mut fd = pango::FontDescription::new();
    fd.set_family(&String::from_utf8_lossy(family));
    fd.set_absolute_size(cmax(size, 1.0) * PANGO_SCALE);
    fd
}

/// Layout of a paragraph width wide (pixels); scale: pixels per point;
/// with the x offset of its text
#[allow(clippy::too_many_arguments)]
fn paragraph_layout(
    cr: &cairo::Context,
    deck: &SlideDeck,
    p: &SlideParagraph,
    width: f64,
    scale: f64,
    font_scale: f64,
    wrap: bool,
) -> (pango::Layout, f64) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut text: Vec<u8> = Vec::new();
    let attrs = pango::AttrList::new();
    let deck_font = deck.font.as_deref().unwrap_or(DEFAULT_FONT.to_bytes());
    let runs = &p.runs;
    let first = runs.first();
    let first_size = first.map_or(p.size, |r| r.size);
    let (left, indent) = (p.left * scale, p.indent * scale);
    let has_text = runs.iter().any(|r| !glib::until_nul(&r.text).is_empty());

    // Bullet, then a tab to the text margin
    if let (Some(bullet), true) = (&p.bullet, has_text) {
        let start = text.len();
        text.extend_from_slice(glib::until_nul(bullet));
        let end = text.len();
        let size = first_size * (if p.bullet_scale > 0.0 { p.bullet_scale } else { 1.0 }) * font_scale * scale;
        let family = if let Some(f) = &p.bullet_font {
            &f[..]
        } else if let Some(f) = first.and_then(|f| f.font.as_deref()) {
            f
        } else {
            deck_font
        };
        add_attr(&attrs, pango::AttrFontDesc::new(&font_desc(family, size)), start, end);
        let color = if p.bullet_color != NO_COLOR { p.bullet_color } else { first.map_or(0, |f| f.color) };
        add_color_attr(&attrs, color, start, end);
        if p.bullet_scale > 0.0 && p.bullet_scale < 1.0 {
            // A smaller bullet is centred on the text, not on its baseline
            let rise = (1.0 - p.bullet_scale) * first_size * font_scale * scale * 0.25;
            add_attr(&attrs, pango::AttrInt::new_rise((rise * PANGO_SCALE) as c_int), start, end);
        }
        text.push(if indent < 0.0 { b'\t' } else { b' ' });
        if indent < 0.0 {
            let mut tabs = pango::TabArray::new(1, false);
            tabs.set_tab(0, pango::TabAlign::Left, (-indent * PANGO_SCALE) as c_int);
            layout.set_tabs(Some(&tabs));
        }
    }
    for r in runs {
        let start = text.len();
        text.extend_from_slice(glib::until_nul(&r.text));
        let end = text.len();
        if end == start {
            continue;
        }
        let size = r.size * font_scale * scale * (if r.baseline != 0 { 0.7 } else { 1.0 });
        let mut fd = font_desc(r.font.as_deref().unwrap_or(deck_font), size);
        fd.set_weight(if r.bold { pango::Weight::Bold } else { pango::Weight::Normal });
        fd.set_style(if r.italic { pango::Style::Italic } else { pango::Style::Normal });
        add_attr(&attrs, pango::AttrFontDesc::new(&fd), start, end);
        add_color_attr(&attrs, r.color, start, end);
        if r.underline {
            add_attr(&attrs, pango::AttrInt::new_underline(pango::Underline::Single), start, end);
        }
        if r.strike {
            add_attr(&attrs, pango::AttrInt::new_strikethrough(true), start, end);
        }
        if r.baseline != 0 {
            let rise = r.baseline as f64 * r.size * font_scale * scale * 0.33 * PANGO_SCALE;
            add_attr(&attrs, pango::AttrInt::new_rise(rise as c_int), start, end);
        }
    }
    if text.is_empty() {
        // An empty paragraph keeps the height of a line
        layout.set_font_description(Some(&font_desc(deck_font, p.size * font_scale * scale)));
    }
    // (the runs are valid UTF-8: SlideParagraph::add_run() made them so)
    layout.set_text(&String::from_utf8_lossy(&text));
    layout.set_attributes(Some(&attrs));

    let start_x = if indent < 0.0 { cmax(left + indent, 0.0) } else { left };
    if wrap {
        layout.set_width((cmax(width - start_x, 1.0) * PANGO_SCALE) as c_int);
        layout.set_wrap(pango::WrapMode::WordChar);
    }
    layout.set_alignment(pango_align(p.align));
    layout.set_justify(p.align == ALIGN_JUSTIFY);
    layout.set_indent(((if indent < 0.0 { cmax(indent, -left) } else { indent }) * PANGO_SCALE) as c_int);
    if p.line_spacing > 0.0 && (p.line_spacing - 1.0).abs() > 0.01 {
        layout.set_line_spacing(p.line_spacing as f32);
    }
    (layout, start_x)
}

fn pixel_height(layout: &pango::Layout) -> c_int {
    layout.pixel_size().1
}

/// Space around paragraph i of n: before it (not the first), after it (not
/// the last)
fn spacing(p: &SlideParagraph, i: usize, n: usize, scale: f64) -> (f64, f64) {
    (if i > 0 { p.space_before * scale } else { 0.0 }, if i + 1 < n { p.space_after * scale } else { 0.0 })
}

/// Height of paragraphs width wide (pixels)
fn paragraphs_height(
    cr: &cairo::Context,
    deck: &SlideDeck,
    paras: &[SlideParagraph],
    w: f64,
    scale: f64,
    font_scale: f64,
    wrap: bool,
) -> f64 {
    let mut total = 0.0;
    for (i, p) in paras.iter().enumerate() {
        let (layout, _) = paragraph_layout(cr, deck, p, w, scale, font_scale, wrap);
        let (before, after) = spacing(p, i, paras.len(), scale);
        total += pixel_height(&layout) as f64 + before + after;
    }
    total
}

/// Draw paragraphs in the box (pixels), anchored
#[allow(clippy::too_many_arguments)]
fn draw_paragraphs(
    cr: &cairo::Context,
    deck: &SlideDeck,
    paras: &[SlideParagraph],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    anchor: c_int,
    scale: f64,
    font_scale: f64,
    wrap: bool,
) {
    if paras.is_empty() {
        return;
    }
    let mut layouts = Vec::with_capacity(paras.len());
    let mut total = 0.0;
    for (i, p) in paras.iter().enumerate() {
        let (layout, off) = paragraph_layout(cr, deck, p, w, scale, font_scale, wrap);
        let (before, after) = spacing(p, i, paras.len(), scale);
        total += pixel_height(&layout) as f64 + before + after;
        layouts.push((layout, off));
    }
    let top = match anchor {
        ANCHOR_MIDDLE => y + (h - total) / 2.0,
        ANCHOR_BOTTOM => y + h - total,
        _ => y,
    };
    let mut cy = top;
    for (i, (p, (layout, off))) in paras.iter().zip(layouts.iter()).enumerate() {
        if i > 0 {
            cy += p.space_before * scale;
        }
        let (lw, lh) = layout.pixel_size();
        let mut lx = x + off;
        if !wrap {
            // Unwrapped text is aligned in the box by hand
            let room = w - off - lw as f64;
            lx += match p.align {
                ALIGN_CENTER => room / 2.0,
                ALIGN_RIGHT => room,
                _ => 0.0,
            };
        }
        cr.move_to(lx, cy);
        pangocairo::functions::show_layout(cr, layout);
        cy += lh as f64 + p.space_after * scale;
    }
}

fn draw_table(cr: &cairo::Context, deck: &SlideDeck, t: &SlideTable, x: f64, y: f64, scale: f64) {
    let (rows, cols) = (t.rows as usize, t.cols as usize);
    let mut xs = vec![0.0; cols + 1];
    let mut ys = vec![0.0; rows + 1];
    xs[0] = x;
    for c in 0..cols {
        xs[c + 1] = xs[c] + t.col_widths[c] * scale;
    }
    let cell = |r: usize, c: usize| &t.cells[r * cols + c];
    let span_end =
        |at: usize, span: c_uint, n: usize| (at as c_uint).wrapping_add(span.max(1)).min(n as c_uint) as usize;
    ys[0] = y;
    for r in 0..rows {
        // A row grows to fit its text like in PowerPoint
        let mut height = t.row_heights[r] * scale;
        for c in 0..cols {
            let cl = cell(r, c);
            if cl.merged || cl.row_span > 1 {
                continue;
            }
            let end = span_end(c, cl.col_span, cols);
            let w = xs[end] - xs[c] - 14.4 * scale;
            let mut need = 7.2 * scale;
            for p in &cl.paragraphs {
                let (l, _) = paragraph_layout(cr, deck, p, w, scale, 1.0, true);
                need += pixel_height(&l) as f64;
            }
            height = cmax(height, need);
        }
        ys[r + 1] = ys[r] + height;
    }
    for r in 0..rows {
        for c in 0..cols {
            let cl = cell(r, c);
            if cl.merged {
                continue;
            }
            let (ce, re) = (span_end(c, cl.col_span, cols), span_end(r, cl.row_span, rows));
            let (cx, cy, cw, ch) = (xs[c], ys[r], xs[ce] - xs[c], ys[re] - ys[r]);
            if cl.fill != NO_COLOR {
                set_color(cr, cl.fill);
                cr.rectangle(cx, cy, cw, ch);
                let _ = cr.fill();
            }
            if t.border != NO_COLOR {
                set_color(cr, t.border);
                cr.set_line_width(cmax(scale * 0.75, 1.0));
                cr.rectangle(cx, cy, cw, ch);
                let _ = cr.stroke();
            }
            draw_paragraphs(
                cr,
                deck,
                &cl.paragraphs,
                cx + 7.2 * scale,
                cy + 3.6 * scale,
                cw - 14.4 * scale,
                ch - 7.2 * scale,
                cl.anchor,
                scale,
                1.0,
                true,
            );
        }
    }
}

fn draw_shape(cr: &cairo::Context, deck: &SlideDeck, s: &SlideShape, scale: f64) {
    let (x, y, w, h) = (s.x * scale, s.y * scale, s.w * scale, s.h * scale);
    let (flip_h, flip_v) = (s.flip_h, s.flip_v);
    let _ = cr.save();
    cr.translate(x + w / 2.0, y + h / 2.0);
    if s.rotation != 0.0 {
        cr.rotate(s.rotation * std::f64::consts::PI / 180.0);
    }
    cr.translate(-w / 2.0, -h / 2.0);

    // Geometry: flipped in its box, the text is not
    let _ = cr.save();
    if flip_h || flip_v {
        cr.translate(if flip_h { w } else { 0.0 }, if flip_v { h } else { 0.0 });
        cr.scale(if flip_h { -1.0 } else { 1.0 }, if flip_v { -1.0 } else { 1.0 });
    }
    let has_fill = s.fill != NO_COLOR || s.picture.is_some();
    if s.shadow != NO_COLOR && (has_fill || s.line != NO_COLOR) {
        let _ = cr.save();
        cr.translate(
            s.shadow_dx * scale * (if flip_h { -1.0 } else { 1.0 }),
            s.shadow_dy * scale * (if flip_v { -1.0 } else { 1.0 }),
        );
        let (r, g, b) = rgb_parts(s.shadow);
        cr.set_source_rgba(r, g, b, clamp(s.shadow_opacity, 0.0, 1.0));
        geometry_path(cr, s, w, h);
        if has_fill && s.geometry != GEOM_LINE {
            let _ = cr.fill();
        } else {
            cr.set_line_width(cmax(s.line_width * scale, 1.0));
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    }
    if let Some(picture) = &s.picture {
        // A picture fills the geometry: clipped to anything but a rectangle
        let _ = cr.save();
        if s.geometry != GEOM_RECT && s.geometry != GEOM_LINE {
            geometry_path(cr, s, w, h);
            cr.clip();
        }
        draw_picture(cr, picture, 0.0, 0.0, w, h, s.picture_tile_w * scale, s.picture_tile_h * scale, s.fill_opacity);
        let _ = cr.restore();
    }
    if s.fill != NO_COLOR && s.geometry != GEOM_LINE && s.fill_opacity > 0.0 {
        if s.fill_end != NO_COLOR {
            set_gradient(cr, s.fill, s.fill_end, s.gradient_angle, 0.0, 0.0, w, h);
        } else {
            set_color(cr, s.fill);
        }
        geometry_path(cr, s, w, h);
        if s.fill_opacity < 1.0 {
            let _ = cr.save();
            cr.clip();
            let _ = cr.paint_with_alpha(s.fill_opacity);
            let _ = cr.restore();
        } else {
            let _ = cr.fill();
        }
    }
    if s.line != NO_COLOR && s.line_opacity > 0.0 {
        geometry_path(cr, s, w, h);
        let (r, g, b) = rgb_parts(s.line);
        cr.set_source_rgba(r, g, b, cmin(s.line_opacity, 1.0));
        let lw = cmax(s.line_width * scale, 1.0);
        cr.set_line_width(lw);
        if s.line_dashed {
            cr.set_dash(&[4.0 * lw, 3.0 * lw], 0.0);
        }
        let _ = cr.stroke();
        cr.set_dash(&[], 0.0);
    }
    let _ = cr.restore();

    if let Some(t) = &s.table {
        draw_table(cr, deck, t, 0.0, 0.0, scale);
    }
    if !s.paragraphs.is_empty() {
        let (il, it) = (s.inset_left * scale, s.inset_top * scale);
        let (iw, ih) = (w - il - s.inset_right * scale, h - it - s.inset_bottom * scale);
        let mut font_scale = s.font_scale;
        if s.shrink_to_fit {
            while font_scale > 0.3
                && paragraphs_height(cr, deck, &s.paragraphs, cmax(iw, 1.0), scale, font_scale, !s.no_wrap) > ih
            {
                font_scale *= 0.94;
            }
        }
        draw_paragraphs(cr, deck, &s.paragraphs, il, it, cmax(iw, 1.0), ih, s.anchor, scale, font_scale, !s.no_wrap);
    }
    let _ = cr.restore();
}

/// The slide drawn width pixels wide on an opaque ARGB32 surface (the
/// background covers it), None if it cannot be
fn draw_slide(deck: &SlideDeck, slide: &Slide, width: c_int) -> Option<cairo::ImageSurface> {
    let width = width.clamp(16, 4096);
    let scale = width as f64 / deck.width;
    let height = ((deck.height * scale + 0.5) as c_int).max(1);
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        if slide.background_end != NO_COLOR {
            set_gradient(&cr, slide.background, slide.background_end, 90.0, 0.0, 0.0, width as f64, height as f64);
        } else {
            set_color(&cr, slide.background);
        }
        let _ = cr.paint();
        if let Some(picture) = &slide.background_picture {
            draw_picture(
                &cr,
                picture,
                0.0,
                0.0,
                width as f64,
                height as f64,
                slide.background_tile_w * scale,
                slide.background_tile_h * scale,
                1.0,
            );
        }
        for s in &slide.shapes {
            draw_shape(&cr, deck, s, scale);
        }
    } // the context gone: the surface is ours alone
    surface.flush();
    Some(surface)
}

/// The slide drawn width pixels wide, as a PNG (None if it cannot be)
pub fn slide_render_png(deck: &SlideDeck, slide: &Slide, width: c_int) -> Option<Vec<u8>> {
    let surface = draw_slide(deck, slide, width)?;
    let (w, h, stride) = (surface.width(), surface.height(), surface.stride());
    if h <= 0 || stride <= 0 {
        return None;
    }
    let mut png = None;
    let _ = surface.with_data(|data| png = png_encode_xrgb32(data, w, h, stride, PNG_ENCODE_FAST));
    png
}

/// The pixels of a slide drawn width pixels wide (premultiplied ARGB32)
pub struct SlidePixels {
    pub data: gtk4::glib::Bytes,
    pub width: c_int,
    pub height: c_int,
    pub stride: c_int,
}

/// The slide drawn width pixels wide, as pixels (None if it cannot be)
pub fn slide_render_pixels(deck: &SlideDeck, slide: &Slide, width: c_int) -> Option<SlidePixels> {
    let surface = draw_slide(deck, slide, width)?;
    let (width, height, stride) = (surface.width(), surface.height(), surface.stride());
    // The surface's own memory, freed with the bytes: no copy
    let data = gtk4::glib::Bytes::from_owned(surface.take_data().ok()?);
    Some(SlidePixels { data, width, height, stride })
}

// ---- Preview ----

/// The preview of a deck: title and subtitle, then the first max_drawn
/// slides drawn (at zoom, 0: 1), the others listed
pub fn slide_deck_preview(
    deck: &SlideDeck,
    title: &[u8],
    subtitle: Option<&[u8]>,
    max_drawn: c_uint,
    zoom: f64,
) -> OwnedDoc {
    let outer = PICTURE_CACHE.with_borrow_mut(|c| c.replace(HashMap::new()));
    let mut out = OwnedDoc::new();
    {
        let mut doc = out.writer();
        doc.set_paged(true);
        let image_zoom = if zoom > 0.0 { cmin(zoom, IMAGE_ZOOM_MAX) } else { 1.0 };
        doc.set_image_zoom(image_zoom);
        let width = (RENDER_WIDTH * image_zoom).round() as i64 as c_int;
        doc.title(title, subtitle);
        let slides = &deck.slides;
        let n = slides.len() as c_uint;
        doc.set_parts(max_drawn.min(n), n);
        for (i, s) in slides.iter().enumerate() {
            let number = i as c_uint + 1;
            let mut label = match s.title.as_deref().map(glib::until_nul).filter(|t| !t.is_empty()) {
                Some(t) => glib::printf(&tr("Slide %1$u · %2$s"), &[glib::Arg::U(number), glib::Arg::S(t)]),
                None => glib::printf_u(&tr("Slide %u"), &[number]),
            };
            for c in label.iter_mut() {
                if *c == b'\n' {
                    *c = b' ';
                }
            }
            let i = i as c_uint;
            if i == max_drawn {
                doc.note(&glib::printf_u(
                    &tr("The first %1$u of %2$u slides are drawn; the others are listed."),
                    &[max_drawn, n],
                ));
                doc.append(b"\n");
            }
            doc.append_styled(if i < max_drawn { STYLE_SECTION } else { STYLE_DIM }, &label);
            doc.append(b"\n");
            if i >= max_drawn {
                continue;
            }
            // Pixels, not PNG: nothing to compress here or to decode in the
            // view (on the main thread, through glycin on GTK 4.20+)
            if let Some(px) = slide_render_pixels(deck, s, width) {
                doc.add_pixels(&px.data, px.width, px.height, px.stride, width);
                doc.append(b"\n");
            }
            if let Some(notes) = s.notes.as_deref().map(glib::until_nul).filter(|n| !n.is_empty()) {
                let start = doc.offset();
                doc.append_styled(STYLE_DIM, notes);
                let end = doc.offset();
                doc.add_span(start, end, STYLE_ITALIC);
                doc.append(b"\n");
            }
            doc.append(b"\n");
        }
        if n == 0 {
            doc.note(tr("(no slides)").to_bytes());
        }
    }
    PICTURE_CACHE.with_borrow_mut(|c| *c = outer);
    out
}
