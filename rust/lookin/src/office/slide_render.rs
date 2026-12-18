//! Slides of presentations (.pptx, .ppt, .odp) drawn like PowerPoint draws
//! them (office/slide_render.rs): the model of the slides (the C layout,
//! mirrored in pptx.rs and pptx_build.rs) and its drawing with cairo and
//! Pango into a picture per slide, and the preview of a deck.

use super::pptx::{Slide, SlideDeck};
use super::pptx_build::{SlideCell, SlideParagraph, SlideRun, SlideShape, SlideTable};
use crate::formats::png_encode::png_encode_xrgb32;
use crate::gettext::tr;
use crate::glib::{self, cstr, GArray, GPtrArray, Gboolean};
use crate::preview::preview_doc::{
    preview_doc_add_pixels, preview_doc_add_span, preview_doc_append, preview_doc_append_len, preview_doc_new, preview_doc_note, preview_doc_offset,
    preview_doc_title, PreviewDoc,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::mem::size_of;
use std::ptr::null_mut;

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
use crate::formats::png_encode::PNG_ENCODE_FAST;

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

const PANGO_SCALE: f64 = gtk4::pango::ffi::PANGO_SCALE as f64;
use gtk4::pango::ffi::PANGO_WRAP_WORD_CHAR as WRAP_WORD_CHAR;
use gtk4::pango::ffi::PANGO_ALIGN_LEFT;
use gtk4::pango::ffi::PANGO_ALIGN_CENTER;
use gtk4::pango::ffi::PANGO_ALIGN_RIGHT;
use gtk4::pango::ffi::PANGO_TAB_LEFT;
use gtk4::pango::ffi::PANGO_WEIGHT_NORMAL as WEIGHT_NORMAL;
use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;
use gtk4::pango::ffi::PANGO_STYLE_NORMAL as STYLE_NORMAL;
use gtk4::pango::ffi::PANGO_STYLE_ITALIC;
use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;
const FORMAT_ARGB32: c_int = 0;
const CAIRO_STATUS_SUCCESS: c_int = 0;
use gtk4::cairo::ffi::FILTER_GOOD;
use gtk4::cairo::ffi::EXTEND_REPEAT;

type Ptr = *mut c_void;
type DestroyFunc = unsafe extern "C" fn(*mut c_void);

/// SlidePathStep
#[repr(C)]
struct PathStep {
    op: c_int,
    x: [f64; 3],
    y: [f64; 3],
}

/// PangoAttribute
#[repr(C)]
struct Attribute {
    klass: *const c_void,
    start_index: c_uint,
    end_index: c_uint,
}

extern "C" {
    fn pango_attr_list_new() -> Ptr;
    fn pango_attr_list_insert(list: Ptr, attr: *mut Attribute);
    fn pango_attr_list_unref(list: Ptr);
    fn pango_attr_foreground_new(r: u16, g: u16, b: u16) -> *mut Attribute;
    fn pango_attr_rise_new(rise: c_int) -> *mut Attribute;
    fn pango_attr_font_desc_new(desc: Ptr) -> *mut Attribute;
    fn pango_attr_underline_new(underline: c_int) -> *mut Attribute;
    fn pango_attr_strikethrough_new(strike: Gboolean) -> *mut Attribute;
    fn pango_font_description_new() -> Ptr;
    fn pango_font_description_free(desc: Ptr);
    fn pango_font_description_set_family(desc: Ptr, family: *const c_char);
    fn pango_font_description_set_absolute_size(desc: Ptr, size: f64);
    fn pango_font_description_set_weight(desc: Ptr, weight: c_int);
    fn pango_font_description_set_style(desc: Ptr, style: c_int);
    fn pango_layout_set_font_description(layout: Ptr, desc: Ptr);
    fn pango_layout_set_text(layout: Ptr, text: *const c_char, len: c_int);
    fn pango_layout_set_attributes(layout: Ptr, attrs: Ptr);
    fn pango_layout_set_tabs(layout: Ptr, tabs: Ptr);
    fn pango_layout_set_width(layout: Ptr, width: c_int);
    fn pango_layout_set_wrap(layout: Ptr, wrap: c_int);
    fn pango_layout_set_indent(layout: Ptr, indent: c_int);
    fn pango_layout_set_alignment(layout: Ptr, align: c_int);
    fn pango_layout_set_justify(layout: Ptr, justify: Gboolean);
    fn pango_layout_set_line_spacing(layout: Ptr, factor: f32);
    fn pango_layout_get_pixel_size(layout: Ptr, width: *mut c_int, height: *mut c_int);
    fn pango_tab_array_new_with_positions(size: c_int, pixels: Gboolean, first_alignment: c_int, first_position: c_int, ...) -> Ptr;
    fn pango_tab_array_free(tabs: Ptr);
    fn pango_cairo_create_layout(cr: Ptr) -> Ptr;
    fn pango_cairo_show_layout(cr: Ptr, layout: Ptr);
    fn cairo_image_surface_create(format: c_int, width: c_int, height: c_int) -> Ptr;
    fn cairo_image_surface_get_data(surface: Ptr) -> *mut u8;
    fn cairo_image_surface_get_stride(surface: Ptr) -> c_int;
    fn cairo_image_surface_get_width(surface: Ptr) -> c_int;
    fn cairo_image_surface_get_height(surface: Ptr) -> c_int;
    fn cairo_surface_status(surface: Ptr) -> c_int;
    fn cairo_surface_mark_dirty(surface: Ptr);
    fn cairo_surface_flush(surface: Ptr);
    fn cairo_surface_reference(surface: Ptr) -> Ptr;
    fn cairo_surface_destroy(surface: Ptr);
    fn cairo_create(surface: Ptr) -> Ptr;
    fn cairo_destroy(cr: Ptr);
    fn cairo_save(cr: Ptr);
    fn cairo_restore(cr: Ptr);
    fn cairo_translate(cr: Ptr, x: f64, y: f64);
    fn cairo_scale(cr: Ptr, x: f64, y: f64);
    fn cairo_rotate(cr: Ptr, angle: f64);
    fn cairo_set_source_rgb(cr: Ptr, r: f64, g: f64, b: f64);
    fn cairo_set_source_rgba(cr: Ptr, r: f64, g: f64, b: f64, a: f64);
    fn cairo_set_source_surface(cr: Ptr, surface: Ptr, x: f64, y: f64);
    fn cairo_set_source(cr: Ptr, pattern: Ptr);
    fn cairo_get_source(cr: Ptr) -> Ptr;
    fn cairo_pattern_create_linear(x0: f64, y0: f64, x1: f64, y1: f64) -> Ptr;
    fn cairo_pattern_add_color_stop_rgb(pattern: Ptr, offset: f64, r: f64, g: f64, b: f64);
    fn cairo_pattern_destroy(pattern: Ptr);
    fn cairo_pattern_set_filter(pattern: Ptr, filter: c_int);
    fn cairo_pattern_set_extend(pattern: Ptr, extend: c_int);
    fn cairo_paint(cr: Ptr);
    fn cairo_paint_with_alpha(cr: Ptr, alpha: f64);
    fn cairo_move_to(cr: Ptr, x: f64, y: f64);
    fn cairo_line_to(cr: Ptr, x: f64, y: f64);
    fn cairo_curve_to(cr: Ptr, x1: f64, y1: f64, x2: f64, y2: f64, x3: f64, y3: f64);
    fn cairo_arc(cr: Ptr, xc: f64, yc: f64, radius: f64, angle1: f64, angle2: f64);
    fn cairo_new_sub_path(cr: Ptr);
    fn cairo_close_path(cr: Ptr);
    fn cairo_rectangle(cr: Ptr, x: f64, y: f64, w: f64, h: f64);
    fn cairo_clip(cr: Ptr);
    fn cairo_fill(cr: Ptr);
    fn cairo_stroke(cr: Ptr);
    fn cairo_set_line_width(cr: Ptr, width: f64);
    fn cairo_set_dash(cr: Ptr, dashes: *const f64, n: c_int, offset: f64);
    fn cairo_user_to_device_distance(cr: Ptr, dx: *mut f64, dy: *mut f64);
    fn gdk_pixbuf_loader_new() -> Ptr;
    fn gdk_pixbuf_loader_set_size(loader: Ptr, width: c_int, height: c_int);
    fn gdk_pixbuf_loader_write(loader: Ptr, buf: *const u8, count: usize, error: *mut Ptr) -> Gboolean;
    fn gdk_pixbuf_loader_close(loader: Ptr, error: *mut Ptr) -> Gboolean;
    fn gdk_pixbuf_loader_get_pixbuf(loader: Ptr) -> Ptr;
    fn gdk_pixbuf_get_width(pix: Ptr) -> c_int;
    fn gdk_pixbuf_get_height(pix: Ptr) -> c_int;
    fn gdk_pixbuf_get_n_channels(pix: Ptr) -> c_int;
    fn gdk_pixbuf_get_rowstride(pix: Ptr) -> c_int;
    fn gdk_pixbuf_get_has_alpha(pix: Ptr) -> Gboolean;
    fn gdk_pixbuf_read_pixels(pix: Ptr) -> *const u8;
    fn g_bytes_get_data(bytes: Ptr, size: *mut usize) -> *const c_void;
    fn g_bytes_new_with_free_func(data: *const c_void, size: usize, free_func: Option<DestroyFunc>, user_data: Ptr) -> Ptr;
    fn g_bytes_unref(bytes: Ptr);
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

unsafe fn items<'a, T>(a: *const GPtrArray) -> &'a [*mut T] {
    glib::ptr_array_items(a)
}

// ---- Model ----

unsafe fn new0<T>() -> *mut T {
    glib::g_malloc0(size_of::<T>()).cast()
}

unsafe extern "C" fn slide_free_notify(p: *mut c_void) {
    slide_free(p.cast());
}

unsafe extern "C" fn shape_free_notify(p: *mut c_void) {
    slide_shape_free(p.cast());
}

unsafe extern "C" fn paragraph_free_notify(p: *mut c_void) {
    slide_paragraph_free(p.cast());
}

unsafe extern "C" fn run_free(p: *mut c_void) {
    let r = p as *mut SlideRun;
    glib::g_free((*r).text.cast());
    glib::g_free((*r).font.cast());
    glib::g_free(p);
}

/// # Safety
/// Returns a deck to free with slide_deck_free().
pub unsafe extern "C" fn slide_deck_new(width: f64, height: f64) -> *mut SlideDeck {
    let deck = new0::<SlideDeck>();
    (*deck).width = if width > 0.0 { width } else { 720.0 };
    (*deck).height = if height > 0.0 { height } else { 540.0 };
    (*deck).slides = glib::g_ptr_array_new_with_free_func(Some(slide_free_notify));
    deck
}

/// # Safety
/// `deck` is NULL or a deck of slide_deck_new().
pub unsafe extern "C" fn slide_deck_free(deck: *mut SlideDeck) {
    if deck.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*deck).slides);
    glib::g_free((*deck).font.cast());
    glib::g_free(deck.cast());
}

/// # Safety
/// Returns a slide to free with slide_free().
pub unsafe extern "C" fn slide_new() -> *mut Slide {
    let s = new0::<Slide>();
    (*s).background = 0xFFFFFF;
    (*s).background_end = NO_COLOR;
    (*s).shapes = glib::g_ptr_array_new_with_free_func(Some(shape_free_notify));
    s
}

/// # Safety
/// `slide` is NULL or a slide of slide_new().
pub unsafe extern "C" fn slide_free(slide: *mut Slide) {
    if slide.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*slide).shapes);
    if !(*slide).background_picture.is_null() {
        g_bytes_unref((*slide).background_picture);
    }
    glib::g_free((*slide).title.cast());
    glib::g_free((*slide).notes.cast());
    glib::g_free(slide.cast());
}

/// # Safety
/// Returns a shape to free with slide_shape_free().
pub unsafe extern "C" fn slide_shape_new() -> *mut SlideShape {
    let s = new0::<SlideShape>();
    (*s).fill = NO_COLOR;
    (*s).fill_end = NO_COLOR;
    (*s).line = NO_COLOR;
    (*s).line_width = 0.75;
    (*s).fill_opacity = 1.0;
    (*s).line_opacity = 1.0;
    (*s).shadow = NO_COLOR;
    (*s).paragraphs = glib::g_ptr_array_new_with_free_func(Some(paragraph_free_notify));
    (*s).inset_left = 7.2;
    (*s).inset_right = 7.2;
    (*s).inset_top = 3.6;
    (*s).inset_bottom = 3.6;
    (*s).font_scale = 1.0;
    s
}

/// # Safety
/// `shape` is NULL or a shape of slide_shape_new().
pub unsafe extern "C" fn slide_shape_free(shape: *mut SlideShape) {
    if shape.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*shape).paragraphs);
    if !(*shape).path.is_null() {
        glib::g_array_unref((*shape).path);
    }
    if !(*shape).picture.is_null() {
        g_bytes_unref((*shape).picture);
    }
    slide_table_free((*shape).table.cast());
    glib::g_free(shape.cast());
}

/// # Safety
/// Returns a paragraph to free with slide_paragraph_free().
pub unsafe extern "C" fn slide_paragraph_new() -> *mut SlideParagraph {
    let p = new0::<SlideParagraph>();
    (*p).runs = glib::g_ptr_array_new_with_free_func(Some(run_free));
    (*p).bullet_color = NO_COLOR;
    (*p).size = 18.0;
    p
}

/// # Safety
/// `para` is NULL or a paragraph of slide_paragraph_new().
pub unsafe extern "C" fn slide_paragraph_free(para: *mut SlideParagraph) {
    if para.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*para).runs);
    glib::g_free((*para).bullet.cast());
    glib::g_free((*para).bullet_font.cast());
    glib::g_free(para.cast());
}

/// # Safety
/// `para` is a paragraph, `text` NULL or `len` bytes (-1: up to its NUL).
pub unsafe extern "C" fn slide_paragraph_add_run(para: *mut SlideParagraph, text: *const c_char, len: isize) -> *mut SlideRun {
    let r = new0::<SlideRun>();
    (*r).text = glib::g_utf8_make_valid(if text.is_null() { c"".as_ptr() } else { text }, len);
    (*r).size = (*para).size;
    glib::g_ptr_array_add((*para).runs, r.cast());
    r
}

/// # Safety
/// Returns a table to free with slide_table_free().
pub unsafe extern "C" fn slide_table_new(rows: c_uint, cols: c_uint) -> *mut SlideTable {
    let t = new0::<SlideTable>();
    (*t).rows = rows;
    (*t).cols = cols;
    (*t).col_widths = glib::g_malloc0(size_of::<f64>() * cols.max(1) as usize).cast();
    (*t).row_heights = glib::g_malloc0(size_of::<f64>() * rows.max(1) as usize).cast();
    let n = rows.wrapping_mul(cols);
    (*t).cells = glib::g_malloc0(size_of::<SlideCell>() * n.max(1) as usize).cast();
    for i in 0..n as usize {
        let c = &mut *(*t).cells.add(i);
        c.paragraphs = glib::g_ptr_array_new_with_free_func(Some(paragraph_free_notify));
        c.fill = NO_COLOR;
        c.col_span = 1;
        c.row_span = 1;
    }
    (*t).border = 0x000000;
    t
}

/// # Safety
/// `table` is NULL or a table of slide_table_new().
pub unsafe extern "C" fn slide_table_free(table: *mut SlideTable) {
    if table.is_null() {
        return;
    }
    for i in 0..(*table).rows.wrapping_mul((*table).cols) as usize {
        glib::g_ptr_array_unref((*(*table).cells.add(i)).paragraphs);
    }
    glib::g_free((*table).cells.cast());
    glib::g_free((*table).col_widths.cast());
    glib::g_free((*table).row_heights.cast());
    glib::g_free(table.cast());
}

/// # Safety
/// `table` is a table of slide_table_new().
pub unsafe extern "C" fn slide_table_cell(table: *mut SlideTable, row: c_uint, col: c_uint) -> *mut SlideCell {
    let t = &*table;
    if row < t.rows && col < t.cols {
        t.cells.add((row * t.cols + col) as usize)
    } else {
        null_mut()
    }
}

unsafe fn append_paragraphs_text(out: &mut Vec<u8>, paragraphs: *const GPtrArray) {
    for &p in items::<SlideParagraph>(paragraphs) {
        let mut line = Vec::new();
        for &r in items::<SlideRun>((*p).runs) {
            line.extend_from_slice(cstr((*r).text).unwrap_or(b""));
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

/// # Safety
/// `shape` is a shape of slide_shape_new().
pub unsafe extern "C" fn slide_shape_text(shape: *const SlideShape) -> *mut c_char {
    let s = &*shape;
    let mut out = Vec::new();
    append_paragraphs_text(&mut out, s.paragraphs);
    let t = s.table as *const SlideTable;
    if !t.is_null() {
        for i in 0..(*t).rows.wrapping_mul((*t).cols) as usize {
            append_paragraphs_text(&mut out, (*(*t).cells.add(i)).paragraphs);
        }
    }
    glib::strdup(&out)
}

// ---- Drawing ----

fn rgb_parts(rgb: u32) -> (f64, f64, f64) {
    (((rgb >> 16) & 0xFF) as f64 / 255.0, ((rgb >> 8) & 0xFF) as f64 / 255.0, (rgb & 0xFF) as f64 / 255.0)
}

unsafe fn set_color(cr: Ptr, rgb: u32) {
    let (r, g, b) = rgb_parts(rgb);
    cairo_set_source_rgb(cr, r, g, b);
}

/// Linear gradient over the box (x, y, w, h), angle in degrees
#[allow(clippy::too_many_arguments)]
unsafe fn set_gradient(cr: Ptr, from: u32, to: u32, angle: f64, x: f64, y: f64, w: f64, h: f64) {
    let a = angle * std::f64::consts::PI / 180.0;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (dx, dy) = (a.cos() * w / 2.0, a.sin() * h / 2.0);
    let pat = cairo_pattern_create_linear(cx - dx, cy - dy, cx + dx, cy + dy);
    let (r, g, b) = rgb_parts(from);
    cairo_pattern_add_color_stop_rgb(pat, 0.0, r, g, b);
    let (r, g, b) = rgb_parts(to);
    cairo_pattern_add_color_stop_rgb(pat, 1.0, r, g, b);
    cairo_set_source(cr, pat);
    cairo_pattern_destroy(pat);
}

thread_local! {
    /// The pictures decoded while slide_deck_preview() draws a deck, on this
    /// thread ((GBytes*, w, h) -> cairo_surface_t*): a background or a logo
    /// on every slide is decoded once. None outside slide_deck_preview().
    static PICTURE_CACHE: RefCell<Option<HashMap<(usize, c_int, c_int), usize>>> = const { RefCell::new(None) };
}

struct WantSize {
    w: c_int, // pixels the picture is drawn at, 0: its own size
    h: c_int,
}

/// Decode at most at the size drawn: JPEG then scales while decoding (much
/// faster), and fewer pixels are converted
unsafe extern "C" fn on_size_prepared(loader: Ptr, w: c_int, h: c_int, data: Ptr) {
    let want = &*(data as *const WantSize);
    let nw = if want.w > 0 && want.w < w { want.w } else { w };
    let nh = if want.h > 0 && want.h < h { want.h } else { h };
    if nw != w || nh != h {
        gdk_pixbuf_loader_set_size(loader, nw, nh);
    }
}

/// Cairo surface of an encoded picture (premultiplied ARGB) for drawing it
/// want_w x want_h pixels (decoded no larger; 0: its own size), NULL if the
/// format cannot be decoded. New reference.
unsafe fn picture_surface(data: Ptr, want_w: c_int, want_h: c_int) -> Ptr {
    let key = (data as usize, want_w, want_h);
    let cached = PICTURE_CACHE.with(|c| c.borrow().as_ref().and_then(|m| m.get(&key).copied()));
    if let Some(s) = cached {
        return cairo_surface_reference(s as Ptr);
    }
    let want = WantSize { w: want_w, h: want_h };
    let loader = gdk_pixbuf_loader_new();
    let handler: unsafe extern "C" fn(Ptr, c_int, c_int, Ptr) = on_size_prepared;
    // SAFETY of the transmute: GCallback is the generic handler type; the
    // signal calls it with its own arguments
    let callback: unsafe extern "C" fn() = std::mem::transmute(handler);
    ::glib::gobject_ffi::g_signal_connect_data(loader.cast(), c"size-prepared".as_ptr(), Some(callback), &want as *const WantSize as Ptr, None, 0);
    let mut len = 0usize;
    let bytes = g_bytes_get_data(data, &mut len);
    let ok = gdk_pixbuf_loader_write(loader, bytes.cast(), len, null_mut()) != 0;
    let ok = gdk_pixbuf_loader_close(loader, null_mut()) != 0 && ok;
    let pix = if ok { gdk_pixbuf_loader_get_pixbuf(loader) } else { null_mut() };
    let mut surface = null_mut();
    if !pix.is_null() {
        let (w, h) = (gdk_pixbuf_get_width(pix), gdk_pixbuf_get_height(pix));
        let n = gdk_pixbuf_get_n_channels(pix) as usize;
        let stride = gdk_pixbuf_get_rowstride(pix) as usize;
        let alpha = gdk_pixbuf_get_has_alpha(pix) != 0;
        let src = gdk_pixbuf_read_pixels(pix);
        surface = cairo_image_surface_create(FORMAT_ARGB32, w, h);
        let dst = cairo_image_surface_get_data(surface);
        if dst.is_null() {
            // Over cairo's limits: not drawn (the C wrote to NULL)
            cairo_surface_destroy(surface);
            glib::g_object_unref(loader);
            return null_mut();
        }
        let dstride = cairo_image_surface_get_stride(surface) as usize;
        for y in 0..h as usize {
            let s = src.add(y * stride);
            let d = dst.add(y * dstride) as *mut u32;
            for x in 0..w as usize {
                let p = s.add(x * n);
                let a = if alpha { *p.add(3) as u32 } else { 255 };
                let (r, g, b) = (*p as u32 * a / 255, *p.add(1) as u32 * a / 255, *p.add(2) as u32 * a / 255);
                *d.add(x) = (a << 24) | (r << 16) | (g << 8) | b;
            }
        }
        cairo_surface_mark_dirty(surface);
    }
    glib::g_object_unref(loader);
    if !surface.is_null() {
        PICTURE_CACHE.with(|c| {
            if let Some(m) = c.borrow_mut().as_mut() {
                m.insert(key, cairo_surface_reference(surface) as usize);
            }
        });
    }
    surface
}

/// Device pixels of a user-space length along x, and along y
unsafe fn device_length(cr: Ptr, mut dx: f64, mut dy: f64) -> c_int {
    cairo_user_to_device_distance(cr, &mut dx, &mut dy);
    dx.hypot(dy).ceil() as c_int
}

/// A picture stretched over the box, or repeated at tile_w x tile_h pixels
/// when they are positive, with an opacity
#[allow(clippy::too_many_arguments)]
unsafe fn draw_picture(cr: Ptr, data: Ptr, x: f64, y: f64, w: f64, h: f64, tile_w: f64, tile_h: f64, alpha: f64) {
    let tiled = tile_w > 0.0 && tile_h > 0.0;
    let (box_w, box_h) = if tiled { (tile_w, tile_h) } else { (w, h) };
    let surface = if w > 0.0 && h > 0.0 { picture_surface(data, device_length(cr, box_w, 0.0), device_length(cr, 0.0, box_h)) } else { null_mut() };
    if surface.is_null() || !(w > 0.0) || !(h > 0.0) {
        if !surface.is_null() {
            cairo_surface_destroy(surface);
        }
        return;
    }
    let pw = cairo_image_surface_get_width(surface) as f64;
    let ph = cairo_image_surface_get_height(surface) as f64;
    cairo_save(cr);
    cairo_rectangle(cr, x, y, w, h);
    cairo_clip(cr);
    cairo_translate(cr, x, y);
    cairo_scale(cr, if tiled { tile_w / pw } else { w / pw }, if tiled { tile_h / ph } else { h / ph });
    cairo_set_source_surface(cr, surface, 0.0, 0.0);
    cairo_pattern_set_filter(cairo_get_source(cr), FILTER_GOOD);
    if tiled {
        cairo_pattern_set_extend(cairo_get_source(cr), EXTEND_REPEAT);
    }
    cairo_paint_with_alpha(cr, clamp(alpha, 0.0, 1.0));
    cairo_restore(cr);
    cairo_surface_destroy(surface);
}

unsafe fn polygon(cr: Ptr, pts: &[(f64, f64)]) {
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cairo_move_to(cr, x, y);
        } else {
            cairo_line_to(cr, x, y);
        }
    }
    cairo_close_path(cr);
}

/// Outline of a geometry in the box (0, 0, w, h)
unsafe fn geometry_path(cr: Ptr, s: &SlideShape, w: f64, h: f64) {
    use std::f64::consts::PI;
    let m = cmin(w, h);
    match s.geometry {
        GEOM_ROUND_RECT => {
            let r = m * ROUND_RECT_RATIO;
            cairo_new_sub_path(cr);
            cairo_arc(cr, w - r, r, r, -PI / 2.0, 0.0);
            cairo_arc(cr, w - r, h - r, r, 0.0, PI / 2.0);
            cairo_arc(cr, r, h - r, r, PI / 2.0, PI);
            cairo_arc(cr, r, r, r, PI, 3.0 * PI / 2.0);
            cairo_close_path(cr);
        }
        GEOM_ELLIPSE => {
            if w > 0.0 && h > 0.0 {
                cairo_save(cr);
                cairo_translate(cr, w / 2.0, h / 2.0);
                cairo_scale(cr, w / 2.0, h / 2.0);
                cairo_new_sub_path(cr);
                cairo_arc(cr, 0.0, 0.0, 1.0, 0.0, 2.0 * PI);
                cairo_restore(cr);
            }
        }
        GEOM_LINE => {
            cairo_move_to(cr, 0.0, 0.0);
            cairo_line_to(cr, w, h);
        }
        GEOM_TRIANGLE => polygon(cr, &[(w / 2.0, 0.0), (w, h), (0.0, h)]),
        GEOM_RIGHT_TRIANGLE => polygon(cr, &[(0.0, 0.0), (w, h), (0.0, h)]),
        GEOM_DIAMOND => polygon(cr, &[(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)]),
        GEOM_PARALLELOGRAM => polygon(cr, &[(m * 0.25, 0.0), (w, 0.0), (w - m * 0.25, h), (0.0, h)]),
        GEOM_HEXAGON => polygon(cr, &[(m * 0.25, 0.0), (w - m * 0.25, 0.0), (w, h / 2.0), (w - m * 0.25, h), (m * 0.25, h), (0.0, h / 2.0)]),
        GEOM_RIGHT_ARROW | GEOM_LEFT_ARROW => {
            let (head, t) = (cmin(m * 0.5, w), h * 0.25);
            let right = s.geometry == GEOM_RIGHT_ARROW;
            let pts = [(0.0, t), (w - head, t), (w - head, 0.0), (w, h / 2.0), (w - head, h), (w - head, h - t), (0.0, h - t)];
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
            if !s.path.is_null() && s.path_w > 0.0 && s.path_h > 0.0 {
                let (sx, sy) = (w / s.path_w, h / s.path_h);
                for st in glib::array_items::<PathStep>(s.path as *const GArray) {
                    match st.op {
                        PATH_MOVE => cairo_move_to(cr, st.x[0] * sx, st.y[0] * sy),
                        PATH_LINE => cairo_line_to(cr, st.x[0] * sx, st.y[0] * sy),
                        PATH_CURVE => cairo_curve_to(cr, st.x[0] * sx, st.y[0] * sy, st.x[1] * sx, st.y[1] * sy, st.x[2] * sx, st.y[2] * sy),
                        PATH_CLOSE => cairo_close_path(cr),
                        _ => {}
                    }
                }
            }
        }
        _ => cairo_rectangle(cr, 0.0, 0.0, w, h), // GEOM_RECT and unknown ones
    }
}

// ---- Text ----

fn pango_align(a: c_int) -> c_int {
    match a {
        ALIGN_CENTER => PANGO_ALIGN_CENTER,
        ALIGN_RIGHT => PANGO_ALIGN_RIGHT,
        _ => PANGO_ALIGN_LEFT,
    }
}

unsafe fn add_attr(list: Ptr, attr: *mut Attribute, start: usize, end: usize) {
    (*attr).start_index = start as c_uint;
    (*attr).end_index = end as c_uint;
    pango_attr_list_insert(list, attr);
}

unsafe fn add_color_attr(list: Ptr, rgb: u32, start: usize, end: usize) {
    let c = |shift: u32| (((rgb >> shift) & 0xFF) * 257) as u16;
    add_attr(list, pango_attr_foreground_new(c(16), c(8), c(0)), start, end);
}

/// A font description of a family at size pixels (at least 1)
unsafe fn font_desc(family: *const c_char, size: f64) -> Ptr {
    let fd = pango_font_description_new();
    pango_font_description_set_family(fd, family);
    pango_font_description_set_absolute_size(fd, cmax(size, 1.0) * PANGO_SCALE);
    fd
}

/// Layout of a paragraph width wide (pixels); scale: pixels per point;
/// with the x offset of its text
#[allow(clippy::too_many_arguments)]
unsafe fn paragraph_layout(cr: Ptr, deck: &SlideDeck, p: &SlideParagraph, width: f64, scale: f64, font_scale: f64, wrap: bool) -> (Ptr, f64) {
    let layout = pango_cairo_create_layout(cr);
    let mut text: Vec<u8> = Vec::new();
    let attrs = pango_attr_list_new();
    let deck_font = if deck.font.is_null() { DEFAULT_FONT.as_ptr() } else { deck.font as *const c_char };
    let runs = items::<SlideRun>(p.runs);
    let first = runs.first().map(|&r| &*r);
    let first_size = first.map_or(p.size, |r| r.size);
    let (left, indent) = (p.left * scale, p.indent * scale);
    let has_text = runs.iter().any(|&r| *(*r).text != 0);

    // Bullet, then a tab to the text margin
    if !p.bullet.is_null() && has_text {
        let start = text.len();
        text.extend_from_slice(cstr(p.bullet).unwrap_or(b""));
        let end = text.len();
        let size = first_size * (if p.bullet_scale > 0.0 { p.bullet_scale } else { 1.0 }) * font_scale * scale;
        let family = if !p.bullet_font.is_null() {
            p.bullet_font as *const c_char
        } else if let Some(f) = first.filter(|f| !f.font.is_null()) {
            f.font as *const c_char
        } else {
            deck_font
        };
        let fd = font_desc(family, size);
        add_attr(attrs, pango_attr_font_desc_new(fd), start, end);
        pango_font_description_free(fd);
        let color = if p.bullet_color != NO_COLOR { p.bullet_color } else { first.map_or(0, |f| f.color) };
        add_color_attr(attrs, color, start, end);
        if p.bullet_scale > 0.0 && p.bullet_scale < 1.0 {
            // A smaller bullet is centred on the text, not on its baseline
            let rise = (1.0 - p.bullet_scale) * first_size * font_scale * scale * 0.25;
            add_attr(attrs, pango_attr_rise_new((rise * PANGO_SCALE) as c_int), start, end);
        }
        text.push(if indent < 0.0 { b'\t' } else { b' ' });
        if indent < 0.0 {
            let tabs = pango_tab_array_new_with_positions(1, 0, PANGO_TAB_LEFT, (-indent * PANGO_SCALE) as c_int);
            pango_layout_set_tabs(layout, tabs);
            pango_tab_array_free(tabs);
        }
    }
    for &r in runs {
        let r = &*r;
        let start = text.len();
        text.extend_from_slice(cstr(r.text).unwrap_or(b""));
        let end = text.len();
        if end == start {
            continue;
        }
        let size = r.size * font_scale * scale * (if r.baseline != 0 { 0.7 } else { 1.0 });
        let fd = font_desc(if r.font.is_null() { deck_font } else { r.font }, size);
        pango_font_description_set_weight(fd, if r.bold != 0 { WEIGHT_BOLD } else { WEIGHT_NORMAL });
        pango_font_description_set_style(fd, if r.italic != 0 { PANGO_STYLE_ITALIC } else { STYLE_NORMAL });
        add_attr(attrs, pango_attr_font_desc_new(fd), start, end);
        pango_font_description_free(fd);
        add_color_attr(attrs, r.color, start, end);
        if r.underline != 0 {
            add_attr(attrs, pango_attr_underline_new(UNDERLINE_SINGLE), start, end);
        }
        if r.strike != 0 {
            add_attr(attrs, pango_attr_strikethrough_new(1), start, end);
        }
        if r.baseline != 0 {
            let rise = r.baseline as f64 * r.size * font_scale * scale * 0.33 * PANGO_SCALE;
            add_attr(attrs, pango_attr_rise_new(rise as c_int), start, end);
        }
    }
    if text.is_empty() {
        // An empty paragraph keeps the height of a line
        let fd = font_desc(deck_font, p.size * font_scale * scale);
        pango_layout_set_font_description(layout, fd);
        pango_font_description_free(fd);
    }
    pango_layout_set_text(layout, text.as_ptr().cast(), text.len() as c_int);
    pango_layout_set_attributes(layout, attrs);
    pango_attr_list_unref(attrs);

    let start_x = if indent < 0.0 { cmax(left + indent, 0.0) } else { left };
    if wrap {
        pango_layout_set_width(layout, (cmax(width - start_x, 1.0) * PANGO_SCALE) as c_int);
        pango_layout_set_wrap(layout, WRAP_WORD_CHAR);
    }
    pango_layout_set_alignment(layout, pango_align(p.align));
    pango_layout_set_justify(layout, (p.align == ALIGN_JUSTIFY) as Gboolean);
    pango_layout_set_indent(layout, ((if indent < 0.0 { cmax(indent, -left) } else { indent }) * PANGO_SCALE) as c_int);
    if p.line_spacing > 0.0 && (p.line_spacing - 1.0).abs() > 0.01 {
        pango_layout_set_line_spacing(layout, p.line_spacing as f32);
    }
    (layout, start_x)
}

unsafe fn pixel_height(layout: Ptr) -> c_int {
    let mut lh = 0;
    pango_layout_get_pixel_size(layout, null_mut(), &mut lh);
    lh
}

/// Space around paragraph i of n: before it (not the first), after it (not
/// the last)
fn spacing(p: &SlideParagraph, i: usize, n: usize, scale: f64) -> (f64, f64) {
    (if i > 0 { p.space_before * scale } else { 0.0 }, if i + 1 < n { p.space_after * scale } else { 0.0 })
}

/// Height of paragraphs width wide (pixels)
unsafe fn paragraphs_height(cr: Ptr, deck: &SlideDeck, paragraphs: *const GPtrArray, w: f64, scale: f64, font_scale: f64, wrap: bool) -> f64 {
    let paras = items::<SlideParagraph>(paragraphs);
    let mut total = 0.0;
    for (i, &p) in paras.iter().enumerate() {
        let (layout, _) = paragraph_layout(cr, deck, &*p, w, scale, font_scale, wrap);
        let lh = pixel_height(layout);
        glib::g_object_unref(layout);
        let (before, after) = spacing(&*p, i, paras.len(), scale);
        total += lh as f64 + before + after;
    }
    total
}

/// Draw paragraphs in the box (pixels), anchored
#[allow(clippy::too_many_arguments)]
unsafe fn draw_paragraphs(cr: Ptr, deck: &SlideDeck, paragraphs: *const GPtrArray, x: f64, y: f64, w: f64, h: f64, anchor: c_int, scale: f64, font_scale: f64, wrap: bool) {
    let paras = items::<SlideParagraph>(paragraphs);
    if paras.is_empty() {
        return;
    }
    let mut layouts = Vec::with_capacity(paras.len());
    let mut total = 0.0;
    for (i, &p) in paras.iter().enumerate() {
        let (layout, off) = paragraph_layout(cr, deck, &*p, w, scale, font_scale, wrap);
        let (before, after) = spacing(&*p, i, paras.len(), scale);
        total += pixel_height(layout) as f64 + before + after;
        layouts.push((layout, off));
    }
    let top = match anchor {
        ANCHOR_MIDDLE => y + (h - total) / 2.0,
        ANCHOR_BOTTOM => y + h - total,
        _ => y,
    };
    let mut cy = top;
    for (i, (&p, &(layout, off))) in paras.iter().zip(layouts.iter()).enumerate() {
        let p = &*p;
        if i > 0 {
            cy += p.space_before * scale;
        }
        let (mut lw, mut lh) = (0, 0);
        pango_layout_get_pixel_size(layout, &mut lw, &mut lh);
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
        cairo_move_to(cr, lx, cy);
        pango_cairo_show_layout(cr, layout);
        cy += lh as f64 + p.space_after * scale;
        glib::g_object_unref(layout);
    }
}

unsafe fn draw_table(cr: Ptr, deck: &SlideDeck, t: &SlideTable, x: f64, y: f64, scale: f64) {
    let (rows, cols) = (t.rows as usize, t.cols as usize);
    let mut xs = vec![0.0; cols + 1];
    let mut ys = vec![0.0; rows + 1];
    xs[0] = x;
    for c in 0..cols {
        xs[c + 1] = xs[c] + *t.col_widths.add(c) * scale;
    }
    let cell = |r: usize, c: usize| &*t.cells.add(r * cols + c);
    let span_end = |at: usize, span: c_uint, n: usize| (at as c_uint).wrapping_add(span.max(1)).min(n as c_uint) as usize;
    ys[0] = y;
    for r in 0..rows {
        // A row grows to fit its text like in PowerPoint
        let mut height = *t.row_heights.add(r) * scale;
        for c in 0..cols {
            let cl = cell(r, c);
            if cl.merged != 0 || cl.row_span > 1 {
                continue;
            }
            let end = span_end(c, cl.col_span, cols);
            let w = xs[end] - xs[c] - 14.4 * scale;
            let mut need = 7.2 * scale;
            for &p in items::<SlideParagraph>(cl.paragraphs) {
                let (l, _) = paragraph_layout(cr, deck, &*p, w, scale, 1.0, true);
                need += pixel_height(l) as f64;
                glib::g_object_unref(l);
            }
            height = cmax(height, need);
        }
        ys[r + 1] = ys[r] + height;
    }
    for r in 0..rows {
        for c in 0..cols {
            let cl = cell(r, c);
            if cl.merged != 0 {
                continue;
            }
            let (ce, re) = (span_end(c, cl.col_span, cols), span_end(r, cl.row_span, rows));
            let (cx, cy, cw, ch) = (xs[c], ys[r], xs[ce] - xs[c], ys[re] - ys[r]);
            if cl.fill != NO_COLOR {
                set_color(cr, cl.fill);
                cairo_rectangle(cr, cx, cy, cw, ch);
                cairo_fill(cr);
            }
            if t.border != NO_COLOR {
                set_color(cr, t.border);
                cairo_set_line_width(cr, cmax(scale * 0.75, 1.0));
                cairo_rectangle(cr, cx, cy, cw, ch);
                cairo_stroke(cr);
            }
            draw_paragraphs(cr, deck, cl.paragraphs, cx + 7.2 * scale, cy + 3.6 * scale, cw - 14.4 * scale, ch - 7.2 * scale, cl.anchor, scale, 1.0, true);
        }
    }
}

unsafe fn draw_shape(cr: Ptr, deck: &SlideDeck, s: &SlideShape, scale: f64) {
    let (x, y, w, h) = (s.x * scale, s.y * scale, s.w * scale, s.h * scale);
    let (flip_h, flip_v) = (s.flip_h != 0, s.flip_v != 0);
    cairo_save(cr);
    cairo_translate(cr, x + w / 2.0, y + h / 2.0);
    if s.rotation != 0.0 {
        cairo_rotate(cr, s.rotation * std::f64::consts::PI / 180.0);
    }
    cairo_translate(cr, -w / 2.0, -h / 2.0);

    // Geometry: flipped in its box, the text is not
    cairo_save(cr);
    if flip_h || flip_v {
        cairo_translate(cr, if flip_h { w } else { 0.0 }, if flip_v { h } else { 0.0 });
        cairo_scale(cr, if flip_h { -1.0 } else { 1.0 }, if flip_v { -1.0 } else { 1.0 });
    }
    let has_fill = s.fill != NO_COLOR || !s.picture.is_null();
    if s.shadow != NO_COLOR && (has_fill || s.line != NO_COLOR) {
        cairo_save(cr);
        cairo_translate(cr, s.shadow_dx * scale * (if flip_h { -1.0 } else { 1.0 }), s.shadow_dy * scale * (if flip_v { -1.0 } else { 1.0 }));
        let (r, g, b) = rgb_parts(s.shadow);
        cairo_set_source_rgba(cr, r, g, b, clamp(s.shadow_opacity, 0.0, 1.0));
        geometry_path(cr, s, w, h);
        if has_fill && s.geometry != GEOM_LINE {
            cairo_fill(cr);
        } else {
            cairo_set_line_width(cr, cmax(s.line_width * scale, 1.0));
            cairo_stroke(cr);
        }
        cairo_restore(cr);
    }
    if !s.picture.is_null() {
        // A picture fills the geometry: clipped to anything but a rectangle
        cairo_save(cr);
        if s.geometry != GEOM_RECT && s.geometry != GEOM_LINE {
            geometry_path(cr, s, w, h);
            cairo_clip(cr);
        }
        draw_picture(cr, s.picture, 0.0, 0.0, w, h, s.picture_tile_w * scale, s.picture_tile_h * scale, s.fill_opacity);
        cairo_restore(cr);
    }
    if s.fill != NO_COLOR && s.geometry != GEOM_LINE && s.fill_opacity > 0.0 {
        if s.fill_end != NO_COLOR {
            set_gradient(cr, s.fill, s.fill_end, s.gradient_angle, 0.0, 0.0, w, h);
        } else {
            set_color(cr, s.fill);
        }
        geometry_path(cr, s, w, h);
        if s.fill_opacity < 1.0 {
            cairo_save(cr);
            cairo_clip(cr);
            cairo_paint_with_alpha(cr, s.fill_opacity);
            cairo_restore(cr);
        } else {
            cairo_fill(cr);
        }
    }
    if s.line != NO_COLOR && s.line_opacity > 0.0 {
        geometry_path(cr, s, w, h);
        let (r, g, b) = rgb_parts(s.line);
        cairo_set_source_rgba(cr, r, g, b, cmin(s.line_opacity, 1.0));
        let lw = cmax(s.line_width * scale, 1.0);
        cairo_set_line_width(cr, lw);
        if s.line_dashed != 0 {
            let dashes = [4.0 * lw, 3.0 * lw];
            cairo_set_dash(cr, dashes.as_ptr(), 2, 0.0);
        }
        cairo_stroke(cr);
        cairo_set_dash(cr, std::ptr::null(), 0, 0.0);
    }
    cairo_restore(cr);

    if !s.table.is_null() {
        draw_table(cr, deck, &*(s.table as *const SlideTable), 0.0, 0.0, scale);
    }
    if (*s.paragraphs).len > 0 {
        let (il, it) = (s.inset_left * scale, s.inset_top * scale);
        let (iw, ih) = (w - il - s.inset_right * scale, h - it - s.inset_bottom * scale);
        let mut font_scale = s.font_scale;
        if s.shrink_to_fit != 0 {
            while font_scale > 0.3 && paragraphs_height(cr, deck, s.paragraphs, cmax(iw, 1.0), scale, font_scale, s.no_wrap == 0) > ih {
                font_scale *= 0.94;
            }
        }
        draw_paragraphs(cr, deck, s.paragraphs, il, it, cmax(iw, 1.0), ih, s.anchor, scale, font_scale, s.no_wrap == 0);
    }
    cairo_restore(cr);
}

/// The slide drawn width pixels wide on an opaque ARGB32 surface (the
/// background covers it), NULL if it cannot be
unsafe fn draw_slide(deck: &SlideDeck, slide: &Slide, width: c_int) -> Ptr {
    let width = width.clamp(16, 4096);
    let scale = width as f64 / deck.width;
    let height = ((deck.height * scale + 0.5) as c_int).max(1);
    let surface = cairo_image_surface_create(FORMAT_ARGB32, width, height);
    if cairo_surface_status(surface) != CAIRO_STATUS_SUCCESS {
        cairo_surface_destroy(surface);
        return null_mut();
    }
    let cr = cairo_create(surface);
    if slide.background_end != NO_COLOR {
        set_gradient(cr, slide.background, slide.background_end, 90.0, 0.0, 0.0, width as f64, height as f64);
    } else {
        set_color(cr, slide.background);
    }
    cairo_paint(cr);
    if !slide.background_picture.is_null() {
        draw_picture(cr, slide.background_picture, 0.0, 0.0, width as f64, height as f64, slide.background_tile_w * scale, slide.background_tile_h * scale, 1.0);
    }
    for &s in items::<SlideShape>(slide.shapes) {
        draw_shape(cr, deck, &*s, scale);
    }
    cairo_destroy(cr);
    cairo_surface_flush(surface);
    surface
}

/// # Safety
/// `deck` and `slide` are a deck and one of its slides.
pub unsafe extern "C" fn slide_render_png(deck: *const SlideDeck, slide: *const Slide, width: c_int) -> *mut c_void {
    let surface = draw_slide(&*deck, &*slide, width);
    if surface.is_null() {
        return null_mut();
    }
    let (w, h, stride) = (cairo_image_surface_get_width(surface), cairo_image_surface_get_height(surface), cairo_image_surface_get_stride(surface));
    let data = cairo_image_surface_get_data(surface);
    let png = if data.is_null() || h <= 0 || stride <= 0 {
        None
    } else {
        png_encode_xrgb32(std::slice::from_raw_parts(data, h as usize * stride as usize), w, h, stride, PNG_ENCODE_FAST)
    };
    cairo_surface_destroy(surface);
    png.map_or(null_mut(), |png| crate::glib::bytes_new(&png))
}

/// # Safety
/// `deck` and `slide` are a deck and one of its slides, the outs writable.
pub unsafe extern "C" fn slide_render_pixels(deck: *const SlideDeck, slide: *const Slide, width: c_int, out_width: *mut c_int, out_height: *mut c_int, out_stride: *mut c_int) -> *mut c_void {
    let surface = draw_slide(&*deck, &*slide, width);
    if surface.is_null() {
        return null_mut();
    }
    *out_width = cairo_image_surface_get_width(surface);
    *out_height = cairo_image_surface_get_height(surface);
    *out_stride = cairo_image_surface_get_stride(surface);
    // The surface's own memory, freed with the bytes: no copy
    let size = *out_stride as usize * *out_height as usize;
    g_bytes_new_with_free_func(cairo_image_surface_get_data(surface).cast(), size, Some(cairo_surface_destroy), surface)
}

// ---- Preview ----

/// # Safety
/// `deck` is a deck, `title` and `subtitle` NULL or C strings.
pub unsafe extern "C" fn slide_deck_preview(deck: *const SlideDeck, title: *const c_char, subtitle: *const c_char, max_drawn: c_uint, zoom: f64) -> *mut PreviewDoc {
    let deck = &*deck;
    let outer = PICTURE_CACHE.with(|c| c.borrow_mut().replace(HashMap::new()));
    let doc = preview_doc_new();
    (*doc).paged = 1;
    (*doc).image_zoom = if zoom > 0.0 { cmin(zoom, IMAGE_ZOOM_MAX) } else { 1.0 };
    let width = (RENDER_WIDTH * (*doc).image_zoom).round() as i64 as c_int;
    preview_doc_title(doc, title, subtitle);
    let slides = items::<Slide>(deck.slides);
    let n = slides.len() as c_uint;
    (*doc).parts_drawn = max_drawn.min(n);
    (*doc).parts = n;
    for (i, &s) in slides.iter().enumerate() {
        let s = &*s;
        let number = i as c_uint + 1;
        let label = if !s.title.is_null() && *s.title != 0 {
            glib::g_strdup_printf(tr("Slide %1$u · %2$s").as_ptr(), number, s.title)
        } else {
            glib::g_strdup_printf(tr("Slide %u").as_ptr(), number)
        };
        let mut c = label;
        while *c != 0 {
            if *c == b'\n' as c_char {
                *c = b' ' as c_char;
            }
            c = c.add(1);
        }
        let i = i as c_uint;
        if i == max_drawn {
            let note = glib::printf_u(&tr("The first %1$u of %2$u slides are drawn; the others are listed."), &[max_drawn, n]);
            let note = glib::cstring(&note);
            preview_doc_note(doc, note.as_ptr());
            preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        }
        preview_doc_append(doc, if i < max_drawn { STYLE_SECTION } else { STYLE_DIM }, label);
        preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        glib::g_free(label.cast());
        if i >= max_drawn {
            continue;
        }
        // Pixels, not PNG: nothing to compress here or to decode in the
        // view (on the main thread, through glycin on GTK 4.20+)
        let (mut pw, mut ph, mut stride) = (0, 0, 0);
        let pixels = slide_render_pixels(deck, s, width, &mut pw, &mut ph, &mut stride);
        if !pixels.is_null() {
            preview_doc_add_pixels(doc, pixels, pw, ph, stride, width);
            preview_doc_append_len(doc, c"\n".as_ptr(), 1);
            g_bytes_unref(pixels);
        }
        if !s.notes.is_null() && *s.notes != 0 {
            let start = preview_doc_offset(doc);
            preview_doc_append(doc, STYLE_DIM, s.notes);
            preview_doc_add_span(doc, start, preview_doc_offset(doc), STYLE_ITALIC);
            preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        }
        preview_doc_append_len(doc, c"\n".as_ptr(), 1);
    }
    if n == 0 {
        preview_doc_note(doc, tr("(no slides)").as_ptr());
    }
    let cache = PICTURE_CACHE.with(|c| std::mem::replace(&mut *c.borrow_mut(), outer));
    for (_, s) in cache.into_iter().flatten() {
        cairo_surface_destroy(s as Ptr);
    }
    doc
}
