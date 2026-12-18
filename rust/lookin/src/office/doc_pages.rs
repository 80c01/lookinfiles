//! Word processing documents (.docx, .doc, .odt) drawn page by page like
//! the print layout of Word or Writer (src/office/doc_pages.h): the model
//! of doc_writer laid out with Pango on pages of the document's size and
//! margins, the header and footer on every page, paragraphs split across
//! pages line by line, table rows kept whole, pictures inline.

use super::doc_writer::{
    doc_model_has_content, doc_model_preview, doc_page_setup_fix, doc_writer_page, DocCell, DocModel, DocPageSetup, DocParagraph, DocRow, DocRun, DocSeg, DocTable,
};
use crate::gettext::{ntr, tr};
use crate::glib::{self, Gboolean, GPtrArray};
use crate::preview::preview_doc::{
    preview_doc_add_pixels, preview_doc_append, preview_doc_append_len, preview_doc_free, preview_doc_new, preview_doc_note, preview_doc_title, PreviewDoc,
};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const PX_PER_PT: f64 = 1.6; // pixels of a page per point at zoom 1 (A4: 952 px wide)
const PIXEL_BUDGET: f64 = (48u32 << 20) as f64; // pixels of all the pages drawn
const DEFAULT_FAMILY: &CStr = c"serif";
const TAB_STEP_PT: f64 = 36.0; // default tab stops: 1.27 cm
const CELL_PAD_X_PT: f64 = 5.4; // cell margins of Word: 0.19 cm
const CELL_PAD_Y_PT: f64 = 1.5;
const RULE_PT: f64 = 0.5; // table borders
const STORY_GAP_PT: f64 = 6.0; // between the header (footer) and the body
const MAX_COLUMNS: c_uint = 64;
const MIN_COLUMN_PT: f64 = 18.0;
const MAX_DRAWN: f64 = 20.0; // DOC_PAGES_MAX_DRAWN
const IMAGE_ZOOM_MAX: f64 = 3.0; // PREVIEW_DOC_IMAGE_ZOOM_MAX

const INK: u32 = 0x000000; // automatic text colour on paper
const LINK_COLOR: u32 = 0x0563C1; // Word's hyperlink colour
const MISSING_COLOR: u32 = 0x808080; // name of a picture that cannot be shown
const COLOR_NONE: u32 = 0xFFFF_FFFF; // DOC_COLOR_NONE

const BLOCK_PARAGRAPH: c_int = 0;
const BLOCK_TABLE: c_int = 1;
const ALIGN_CENTER: c_int = 1; // PreviewAlign
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;
const STYLE_DIM: c_int = 2;

const PANGO_SCALE: f64 = gtk4::pango::ffi::PANGO_SCALE as f64;
use gtk4::pango::ffi::PANGO_WRAP_WORD as WRAP_WORD;
use gtk4::pango::ffi::PANGO_WRAP_WORD_CHAR as WRAP_WORD_CHAR;
use gtk4::pango::ffi::PANGO_ALIGN_LEFT;
use gtk4::pango::ffi::PANGO_ALIGN_CENTER;
use gtk4::pango::ffi::PANGO_ALIGN_RIGHT;
use gtk4::pango::ffi::PANGO_TAB_LEFT;
use gtk4::pango::ffi::PANGO_WEIGHT_NORMAL as WEIGHT_NORMAL;
use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;
use gtk4::pango::ffi::PANGO_STYLE_NORMAL as STYLE_NORMAL;
use gtk4::pango::ffi::PANGO_STYLE_ITALIC as STYLE_ITALIC;
use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;
const FORMAT_ARGB32: c_int = 0;
use gtk4::cairo::ffi::ANTIALIAS_GRAY;
use gtk4::cairo::ffi::HINT_STYLE_SLIGHT;
use gtk4::cairo::ffi::HINT_METRICS_OFF;

type Ptr = *mut c_void;
type CopyFunc = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type DestroyFunc = unsafe extern "C" fn(*mut c_void);
type ShapeRenderer = unsafe extern "C" fn(Ptr, *mut AttrShape, Gboolean, Ptr);

/// PangoRectangle
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

/// PangoAttribute
#[repr(C)]
struct Attribute {
    klass: *const c_void,
    start_index: c_uint,
    end_index: c_uint,
}

/// PangoAttrShape
#[repr(C)]
struct AttrShape {
    attr: Attribute,
    ink_rect: Rect,
    logical_rect: Rect,
    data: Ptr,
    copy_func: Option<CopyFunc>,
    destroy_func: Option<DestroyFunc>,
}

extern "C" {
    fn pango_attr_list_new() -> Ptr;
    fn pango_attr_list_insert(list: Ptr, attr: *mut Attribute);
    fn pango_attr_list_unref(list: Ptr);
    fn pango_attr_background_new(r: u16, g: u16, b: u16) -> *mut Attribute;
    fn pango_attr_foreground_new(r: u16, g: u16, b: u16) -> *mut Attribute;
    fn pango_attr_rise_new(rise: c_int) -> *mut Attribute;
    fn pango_attr_font_desc_new(desc: Ptr) -> *mut Attribute;
    fn pango_attr_underline_new(underline: c_int) -> *mut Attribute;
    fn pango_attr_strikethrough_new(strike: Gboolean) -> *mut Attribute;
    fn pango_attr_shape_new_with_data(ink: *const Rect, logical: *const Rect, data: Ptr, copy: Option<CopyFunc>, destroy: Option<DestroyFunc>) -> *mut Attribute;
    fn pango_font_description_new() -> Ptr;
    fn pango_font_description_free(desc: Ptr);
    fn pango_font_description_set_family(desc: Ptr, family: *const c_char);
    fn pango_font_description_set_absolute_size(desc: Ptr, size: f64);
    fn pango_font_description_set_weight(desc: Ptr, weight: c_int);
    fn pango_font_description_set_style(desc: Ptr, style: c_int);
    fn pango_layout_new(ctx: Ptr) -> Ptr;
    fn pango_layout_set_font_description(layout: Ptr, desc: Ptr);
    fn pango_layout_set_text(layout: Ptr, text: *const c_char, len: c_int);
    fn pango_layout_set_attributes(layout: Ptr, attrs: Ptr);
    fn pango_layout_set_tabs(layout: Ptr, tabs: Ptr);
    fn pango_layout_set_width(layout: Ptr, width: c_int);
    fn pango_layout_set_wrap(layout: Ptr, wrap: c_int);
    fn pango_layout_set_indent(layout: Ptr, indent: c_int);
    fn pango_layout_set_alignment(layout: Ptr, align: c_int);
    fn pango_layout_set_justify(layout: Ptr, justify: Gboolean);
    fn pango_layout_get_extents(layout: Ptr, ink: *mut Rect, logical: *mut Rect);
    fn pango_layout_get_iter(layout: Ptr) -> Ptr;
    fn pango_layout_iter_free(it: Ptr);
    fn pango_layout_iter_next_line(it: Ptr) -> Gboolean;
    fn pango_layout_iter_get_line_extents(it: Ptr, ink: *mut Rect, logical: *mut Rect);
    fn pango_layout_iter_get_line_readonly(it: Ptr) -> Ptr;
    fn pango_layout_iter_get_baseline(it: Ptr) -> c_int;
    fn pango_layout_line_get_extents(line: Ptr, ink: *mut Rect, logical: *mut Rect);
    fn pango_tab_array_new_with_positions(size: c_int, pixels: Gboolean, first_alignment: c_int, first_position: c_int, ...) -> Ptr;
    fn pango_tab_array_free(tabs: Ptr);
    fn pango_font_map_create_context(map: Ptr) -> Ptr;
    fn pango_cairo_font_map_get_default() -> Ptr;
    fn pango_cairo_context_set_font_options(ctx: Ptr, options: Ptr);
    fn pango_cairo_context_set_shape_renderer(ctx: Ptr, func: Option<ShapeRenderer>, data: Ptr, dnotify: Option<DestroyFunc>);
    fn pango_cairo_show_layout_line(cr: Ptr, line: Ptr);
    fn cairo_font_options_create() -> Ptr;
    fn cairo_font_options_destroy(options: Ptr);
    fn cairo_font_options_set_antialias(options: Ptr, antialias: c_int);
    fn cairo_font_options_set_hint_style(options: Ptr, style: c_int);
    fn cairo_font_options_set_hint_metrics(options: Ptr, metrics: c_int);
    fn cairo_image_surface_create(format: c_int, width: c_int, height: c_int) -> Ptr;
    fn cairo_image_surface_get_data(surface: Ptr) -> *mut u8;
    fn cairo_image_surface_get_stride(surface: Ptr) -> c_int;
    fn cairo_image_surface_get_width(surface: Ptr) -> c_int;
    fn cairo_image_surface_get_height(surface: Ptr) -> c_int;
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
    fn cairo_set_source_rgb(cr: Ptr, r: f64, g: f64, b: f64);
    fn cairo_set_source_surface(cr: Ptr, surface: Ptr, x: f64, y: f64);
    fn cairo_paint(cr: Ptr);
    fn cairo_get_current_point(cr: Ptr, x: *mut f64, y: *mut f64);
    fn cairo_move_to(cr: Ptr, x: f64, y: f64);
    fn cairo_set_line_width(cr: Ptr, width: f64);
    fn cairo_rectangle(cr: Ptr, x: f64, y: f64, w: f64, h: f64);
    fn cairo_stroke(cr: Ptr);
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

/// lround() to an int: half away from zero
fn lround(v: f64) -> c_int {
    v.round() as i64 as c_int
}

// ---- Pages ----

struct Pager {
    ctx: Ptr,
    scale: f64, // pixels per point
    page_w: c_int,
    page_h: c_int,
    left: f64, // body column, pixels
    width: f64,
    top: f64, // body, pixels from the top edge
    bottom: f64,
    header_y: f64, // top of the header
    footer_y: f64, // bottom of the footer
    header_h: f64,
    footer_h: f64,
    header: *const DocModel,
    footer: *const DocModel,
    default_font: *const c_char,
    default_size: f64,
    max_drawn: c_uint,
    surfaces: Vec<Ptr>, // cairo_surface_t*: the pages drawn
    cr: Ptr,            // the page being drawn, NULL when not drawn
    n_pages: c_uint,
    y: f64,           // top of the next line
    page_empty: bool, // nothing placed on the page yet
}

unsafe fn set_color(cr: Ptr, rgb: u32) {
    cairo_set_source_rgb(cr, ((rgb >> 16) & 0xFF) as f64 / 255.0, ((rgb >> 8) & 0xFF) as f64 / 255.0, (rgb & 0xFF) as f64 / 255.0);
}

// ---- Pictures ----

struct WantSize {
    width_px: f64, // wanted width, 0: its own (at 96 dpi)
    max_px: f64,   // widest
    scale: f64,
}

unsafe extern "C" fn on_size_prepared(loader: Ptr, w: c_int, h: c_int, data: Ptr) {
    let want = &*(data as *const WantSize);
    let mut nw = if want.width_px > 0.0 { want.width_px } else { w as f64 * 0.75 * want.scale };
    nw = cmin(nw, want.max_px);
    let nh = if w > 0 { nw * h as f64 / w as f64 } else { h as f64 };
    let iw = lround(nw).max(1);
    let ih = lround(nh).max(1);
    if iw != w || ih != h {
        gdk_pixbuf_loader_set_size(loader, iw, ih);
    }
}

/// An encoded picture decoded at the size it is drawn (premultiplied
/// ARGB), or NULL. New reference.
unsafe fn picture_surface(data: Ptr, width_px: f64, max_px: f64, scale: f64) -> Ptr {
    let want = WantSize { width_px, max_px: cmax(max_px, 1.0), scale };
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
            // Over cairo's limits (a thin picture drawn wide: taller than
            // 32767 pixels): its name is shown instead. The C wrote to NULL.
            cairo_surface_destroy(surface);
            glib::g_object_unref(loader);
            return null_mut();
        }
        let dstride = cairo_image_surface_get_stride(surface) as usize;
        for y in 0..h.max(0) as usize {
            let mut s = src.add(y * stride);
            let d = dst.add(y * dstride).cast::<u32>();
            for x in 0..w.max(0) as usize {
                let a = if alpha { *s.add(3) as u32 } else { 255 };
                let (r, g, b) = (*s as u32 * a / 255, *s.add(1) as u32 * a / 255, *s.add(2) as u32 * a / 255);
                *d.add(x) = (a << 24) | (r << 16) | (g << 8) | b;
                s = s.add(n);
            }
        }
        cairo_surface_mark_dirty(surface);
    }
    glib::g_object_unref(loader);
    surface
}

/// Pango draws the pictures of the text (shape attributes) here
unsafe extern "C" fn draw_shape(cr: Ptr, attr: *mut AttrShape, do_path: Gboolean, _data: Ptr) {
    let attr = &*attr;
    let s = attr.data;
    if do_path != 0 || s.is_null() {
        return;
    }
    let (mut x, mut y) = (0.0, 0.0);
    cairo_get_current_point(cr, &mut x, &mut y);
    let w = attr.logical_rect.width as f64 / PANGO_SCALE;
    let h = attr.logical_rect.height as f64 / PANGO_SCALE;
    let (sw, sh) = (cairo_image_surface_get_width(s), cairo_image_surface_get_height(s));
    if sw <= 0 || sh <= 0 || w <= 0.0 || h <= 0.0 {
        return;
    }
    cairo_save(cr);
    cairo_translate(cr, x, y + attr.logical_rect.y as f64 / PANGO_SCALE);
    cairo_scale(cr, w / sw as f64, h / sh as f64);
    cairo_set_source_surface(cr, s, 0.0, 0.0);
    cairo_paint(cr);
    cairo_restore(cr);
}

// ---- Paragraphs ----

unsafe fn add_attr(list: Ptr, attr: *mut Attribute, start: usize, end: usize) {
    (*attr).start_index = start as c_uint;
    (*attr).end_index = end as c_uint;
    pango_attr_list_insert(list, attr);
}

unsafe fn color_attr(rgb: u32, background: bool) -> *mut Attribute {
    let r = (((rgb >> 16) & 0xFF) * 257) as u16;
    let g = (((rgb >> 8) & 0xFF) * 257) as u16;
    let b = ((rgb & 0xFF) * 257) as u16;
    if background {
        pango_attr_background_new(r, g, b)
    } else {
        pango_attr_foreground_new(r, g, b)
    }
}

fn non_empty(s: *const c_char) -> bool {
    // SAFETY: NULL or a C string
    !s.is_null() && unsafe { *s } != 0
}

unsafe fn font_of(pg: &Pager, family: *const c_char, size_pt: f64) -> Ptr {
    let fd = pango_font_description_new();
    let f = if non_empty(family) {
        family
    } else if non_empty(pg.default_font) {
        pg.default_font
    } else {
        DEFAULT_FAMILY.as_ptr()
    };
    pango_font_description_set_family(fd, f);
    pango_font_description_set_absolute_size(fd, cmax(size_pt * pg.scale, 1.0) * PANGO_SCALE);
    fd
}

/// A run of text with its attributes (color: the run's own, else this)
unsafe fn add_run(pg: &Pager, text: &mut Vec<u8>, attrs: Ptr, s: &[u8], r: &DocRun) {
    let start = text.len();
    text.extend_from_slice(s);
    let end = text.len();
    if end == start {
        return;
    }
    let mut size = if r.size > 0.0 { r.size } else { pg.default_size };
    if r.vert != 0 {
        let rise = size * if r.vert > 0 { 0.33 } else { -0.12 } * pg.scale * PANGO_SCALE;
        add_attr(attrs, pango_attr_rise_new(rise as c_int), start, end);
        size *= 0.65;
    }
    let fd = font_of(pg, r.font, size);
    pango_font_description_set_weight(fd, if r.bold != 0 { WEIGHT_BOLD } else { WEIGHT_NORMAL });
    pango_font_description_set_style(fd, if r.italic != 0 { STYLE_ITALIC } else { STYLE_NORMAL });
    add_attr(attrs, pango_attr_font_desc_new(fd), start, end);
    pango_font_description_free(fd);
    if r.underline != 0 || r.link != 0 {
        add_attr(attrs, pango_attr_underline_new(UNDERLINE_SINGLE), start, end);
    }
    if r.strike != 0 {
        add_attr(attrs, pango_attr_strikethrough_new(1), start, end);
    }
    let color = if r.color != COLOR_NONE {
        r.color
    } else if r.link != 0 {
        LINK_COLOR
    } else {
        INK
    };
    add_attr(attrs, color_attr(color, false), start, end);
    if r.highlight != COLOR_NONE {
        add_attr(attrs, color_attr(r.highlight, true), start, end);
    }
}

unsafe extern "C" fn surface_copy(data: *const c_void) -> *mut c_void {
    cairo_surface_reference(data as Ptr)
}

unsafe extern "C" fn surface_unref(data: *mut c_void) {
    cairo_surface_destroy(data);
}

unsafe fn add_picture(pg: &Pager, text: &mut Vec<u8>, attrs: Ptr, s: &DocSeg, max_px: f64) {
    let pic = if s.image.is_null() { null_mut() } else { picture_surface(s.image, s.image_width * pg.scale, max_px, pg.scale) };
    if pic.is_null() {
        let name = glib::cstr(s.image_name).unwrap_or(b"");
        let label = [b"[", name, b"]"].concat();
        let mut run = s.run;
        run.color = MISSING_COLOR;
        add_run(pg, text, attrs, &label, &run);
        return;
    }
    let w = cairo_image_surface_get_width(pic) as f64;
    let h = cairo_image_surface_get_height(pic) as f64;
    let rect = Rect { x: 0, y: -((h * PANGO_SCALE) as c_int), width: (w * PANGO_SCALE) as c_int, height: (h * PANGO_SCALE) as c_int };
    let start = text.len();
    text.extend_from_slice("\u{FFFC}".as_bytes());
    // The attribute keeps the reference (freed with it)
    add_attr(attrs, pango_attr_shape_new_with_data(&rect, &rect, pic, Some(surface_copy), Some(surface_unref)), start, text.len());
}

/// A paragraph laid out in a column width_px wide, and where the layout's
/// left edge is in the column
unsafe fn paragraph_layout(pg: &Pager, p: &DocParagraph, width_px: f64, wrap: c_int, unwrapped: bool) -> (Ptr, f64) {
    let pp = &p.layout;
    let left = cmax(pp.left, 0.0) * pg.scale;
    let right = cmax(pp.right, 0.0) * pg.scale;
    let first = cmax(pp.first, -cmax(pp.left, 0.0)) * pg.scale;
    let avail = cmax(width_px - left - right, 8.0);
    let x_off = if first < 0.0 { left + first } else { left };
    let layout_w = if first < 0.0 { avail - first } else { avail };

    let mut text = Vec::new();
    let attrs = pango_attr_list_new();
    for &s in glib::ptr_array_items::<DocSeg>(p.segs) {
        let s = &*s;
        match glib::cstr(s.text) {
            Some(t) => add_run(pg, &mut text, attrs, t, &s.run),
            None => add_picture(pg, &mut text, attrs, s, avail),
        }
    }
    let layout = pango_layout_new(pg.ctx);
    let fd = font_of(pg, std::ptr::null(), pg.default_size);
    pango_layout_set_font_description(layout, fd);
    pango_font_description_free(fd);
    pango_layout_set_text(layout, text.as_ptr().cast(), text.len() as c_int);
    pango_layout_set_attributes(layout, attrs);
    pango_attr_list_unref(attrs);
    let tabs = pango_tab_array_new_with_positions(1, 0, PANGO_TAB_LEFT, (TAB_STEP_PT * pg.scale * PANGO_SCALE) as c_int);
    pango_layout_set_tabs(layout, tabs);
    pango_tab_array_free(tabs);
    if !unwrapped {
        pango_layout_set_width(layout, (layout_w * PANGO_SCALE) as c_int);
        pango_layout_set_wrap(layout, wrap);
        pango_layout_set_indent(layout, (first * PANGO_SCALE) as c_int);
        let align = match pp.align {
            ALIGN_CENTER => PANGO_ALIGN_CENTER,
            ALIGN_RIGHT => PANGO_ALIGN_RIGHT,
            _ => PANGO_ALIGN_LEFT,
        };
        pango_layout_set_alignment(layout, align);
        pango_layout_set_justify(layout, (pp.align == ALIGN_JUSTIFY) as Gboolean);
    }
    (layout, x_off)
}

/// Origin of the iterator's line, its baseline and height, in the layout
unsafe fn line_metrics(it: Ptr) -> (f64, f64, f64) {
    let mut logical = Rect::default();
    let mut own = Rect::default();
    pango_layout_iter_get_line_extents(it, null_mut(), &mut logical);
    pango_layout_line_get_extents(pango_layout_iter_get_line_readonly(it), null_mut(), &mut own);
    let origin = (logical.x - own.x) as f64 / PANGO_SCALE;
    let baseline = (pango_layout_iter_get_baseline(it) - logical.y) as f64 / PANGO_SCALE;
    (origin, baseline, logical.height as f64 / PANGO_SCALE)
}

unsafe fn draw_line(cr: Ptr, it: Ptr, x: f64, y: f64, baseline: f64) {
    cairo_move_to(cr, x, y + baseline);
    pango_cairo_show_layout_line(cr, pango_layout_iter_get_line_readonly(it));
}

/// A paragraph in a box (no page breaks): its height, drawn when cr is set
unsafe fn paragraph_box(pg: &Pager, cr: Ptr, p: &DocParagraph, x: f64, mut y: f64, width: f64, first_in_box: bool) -> f64 {
    let top = y;
    if !first_in_box {
        y += cmax(p.layout.before, 0.0) * pg.scale;
    }
    let (layout, x_off) = paragraph_layout(pg, p, width, WRAP_WORD_CHAR, false);
    let it = pango_layout_get_iter(layout);
    loop {
        let (origin, baseline, h) = line_metrics(it);
        if !cr.is_null() {
            draw_line(cr, it, x + x_off + origin, y, baseline);
        }
        y += h;
        if pango_layout_iter_next_line(it) == 0 {
            break;
        }
    }
    pango_layout_iter_free(it);
    glib::g_object_unref(layout);
    y += cmax(p.layout.after, 0.0) * pg.scale;
    y - top
}

unsafe fn paragraphs_box(pg: &Pager, cr: Ptr, paras: *const GPtrArray, x: f64, mut y: f64, width: f64) -> f64 {
    let top = y;
    for (i, &p) in glib::ptr_array_items::<DocParagraph>(paras).iter().enumerate() {
        y += paragraph_box(pg, cr, &*p, x, y, width, i == 0);
    }
    y - top
}

// ---- Tables ----

struct Grid {
    ncols: c_uint,
    widths: Vec<f64>, // pixels, cell margins included
}

unsafe fn cells(r: &DocRow) -> &[*mut DocCell] {
    glib::ptr_array_items::<DocCell>(r.cells)
}

unsafe fn row_columns(r: &DocRow) -> c_uint {
    cells(r).iter().map(|&c| (*c).span.max(1)).sum()
}

/// Width of a cell's text laid out without wrapping (natural) and at its
/// longest word (min)
unsafe fn cell_widths(pg: &Pager, c: &DocCell) -> (f64, f64) {
    let (mut min_w, mut max_w) = (0.0, 0.0);
    for &p in glib::ptr_array_items::<DocParagraph>(c.paras) {
        let p = &*p;
        let indents = (cmax(p.layout.left, 0.0) + cmax(p.layout.right, 0.0)) * pg.scale;
        let mut logical = Rect::default();
        let (natural, _) = paragraph_layout(pg, p, 1e6, WRAP_WORD, true);
        pango_layout_get_extents(natural, null_mut(), &mut logical);
        max_w = cmax(max_w, logical.width as f64 / PANGO_SCALE + indents);
        glib::g_object_unref(natural);
        let (narrow, _) = paragraph_layout(pg, p, 1.0, WRAP_WORD, false);
        pango_layout_get_extents(narrow, null_mut(), &mut logical);
        min_w = cmax(min_w, logical.width as f64 / PANGO_SCALE + indents);
        glib::g_object_unref(narrow);
    }
    (min_w, max_w)
}

/// Column widths filling the body column: each column between the width
/// of its longest word and that of its text unwrapped
unsafe fn table_grid(pg: &Pager, t: &DocTable, avail: f64) -> Grid {
    let rows = glib::ptr_array_items::<DocRow>(t.rows);
    let ncols = rows.iter().map(|&r| row_columns(&*r)).max().unwrap_or(0).min(MAX_COLUMNS);
    if ncols == 0 {
        return Grid { ncols: 0, widths: Vec::new() };
    }
    let n = ncols as usize;
    let pad = 2.0 * CELL_PAD_X_PT * pg.scale;
    let floor_w = MIN_COLUMN_PT * pg.scale;
    let (mut lo, mut hi) = (vec![0.0; n], vec![0.0; n]);
    for &row in rows {
        let mut col = 0;
        for &cell in cells(&*row) {
            if col >= ncols {
                break;
            }
            let cell = &*cell;
            let span = cell.span.max(1);
            if span == 1 {
                let (mn, mx) = cell_widths(pg, cell);
                lo[col as usize] = cmax(lo[col as usize], mn + pad);
                hi[col as usize] = cmax(hi[col as usize], mx + pad);
            }
            col += span;
        }
    }
    let (mut sum_lo, mut sum_hi) = (0.0, 0.0);
    for c in 0..n {
        lo[c] = cmax(lo[c], floor_w);
        hi[c] = cmax(hi[c], lo[c]);
        sum_lo += lo[c];
        sum_hi += hi[c];
    }
    let widths = (0..n)
        .map(|c| {
            if sum_hi <= avail {
                hi[c] * avail / sum_hi // Word's tables fill the column
            } else if sum_lo <= avail {
                lo[c] + (hi[c] - lo[c]) * (avail - sum_lo) / cmax(sum_hi - sum_lo, 1e-6)
            } else {
                lo[c] * avail / sum_lo
            }
        })
        .collect();
    Grid { ncols, widths }
}

unsafe fn cell_rule(pg: &Pager, cr: Ptr, x: f64, y: f64, w: f64, h: f64) {
    set_color(cr, INK);
    cairo_set_line_width(cr, RULE_PT * pg.scale);
    cairo_rectangle(cr, x, y, w, h);
    cairo_stroke(cr);
}

/// Height of a row, drawn at (x, y) when cr is set
unsafe fn row_box(pg: &Pager, cr: Ptr, row: &DocRow, g: &Grid, x: f64, y: f64, height: f64) -> f64 {
    let pad_x = CELL_PAD_X_PT * pg.scale;
    let pad_y = CELL_PAD_Y_PT * pg.scale;
    let (mut tallest, mut cx) = (0.0, x);
    let mut col = 0;
    for &cell in cells(row) {
        if col >= g.ncols {
            break;
        }
        let cell = &*cell;
        let span = cell.span.max(1).min(g.ncols - col);
        let w: f64 = g.widths[col as usize..(col + span) as usize].iter().sum();
        let h = paragraphs_box(pg, cr, cell.paras, cx + pad_x, y + pad_y, cmax(w - 2.0 * pad_x, 4.0)) + 2.0 * pad_y;
        tallest = cmax(tallest, h);
        if !cr.is_null() {
            cell_rule(pg, cr, cx, y, w, height);
        }
        cx += w;
        col += span;
    }
    while !cr.is_null() && col < g.ncols {
        // Cells missing at the end of the row: empty
        cell_rule(pg, cr, cx, y, g.widths[col as usize], height);
        cx += g.widths[col as usize];
        col += 1;
    }
    cmax(tallest, pg.default_size * pg.scale)
}

unsafe fn row_draw(pg: &Pager, cr: Ptr, row: &DocRow, g: &Grid, x: f64, y: f64) -> f64 {
    let h = row_box(pg, null_mut(), row, g, x, y, 0.0);
    if !cr.is_null() {
        row_box(pg, cr, row, g, x, y, h);
    }
    h
}

/// A table in a box (headers, footers): its height
unsafe fn table_box(pg: &Pager, cr: Ptr, t: &DocTable, x: f64, mut y: f64, width: f64) -> f64 {
    let g = table_grid(pg, t, width);
    let top = y;
    if g.ncols > 0 {
        for &r in glib::ptr_array_items::<DocRow>(t.rows) {
            y += row_draw(pg, cr, &*r, &g, x, y);
        }
    }
    y - top
}

/// Header or footer: its height, drawn when cr is set
unsafe fn story_box(pg: &Pager, cr: Ptr, story: *const DocModel, mut y: f64) -> f64 {
    let top = y;
    if let Some(story) = story.as_ref() {
        for (i, &b) in glib::ptr_array_items::<super::doc_writer::DocBlock>(story.blocks).iter().enumerate() {
            let b = &*b;
            if b.kind == BLOCK_PARAGRAPH {
                y += paragraph_box(pg, cr, &*b.para, pg.left, y, pg.width, i == 0);
            } else if b.kind == BLOCK_TABLE {
                y += table_box(pg, cr, &*b.table, pg.left, y, pg.width);
            }
        }
    }
    y - top
}

// ---- Flow ----

impl Pager {
    unsafe fn finish_page(&mut self) {
        if !self.cr.is_null() {
            cairo_destroy(self.cr);
            self.cr = null_mut();
        }
    }

    unsafe fn new_page(&mut self) {
        self.finish_page();
        self.n_pages += 1;
        if self.n_pages <= self.max_drawn {
            let surface = cairo_image_surface_create(FORMAT_ARGB32, self.page_w, self.page_h);
            self.surfaces.push(surface);
            self.cr = cairo_create(surface);
            cairo_set_source_rgb(self.cr, 1.0, 1.0, 1.0);
            cairo_paint(self.cr);
            if self.header_h > 0.0 {
                story_box(self, self.cr, self.header, self.header_y);
            }
            if self.footer_h > 0.0 {
                story_box(self, self.cr, self.footer, self.footer_y - self.footer_h);
            }
        }
        self.y = self.top;
        self.page_empty = true;
    }

    /// Room for h more pixels on the page, else a new page (unless the
    /// page is still empty: what does not fit on a page is cut)
    unsafe fn need(&mut self, h: f64) {
        if self.y + h > self.bottom + 0.5 && !self.page_empty {
            self.new_page();
        }
    }

    unsafe fn flow_paragraph(&mut self, p: &DocParagraph) {
        if !self.page_empty {
            self.y += cmax(p.layout.before, 0.0) * self.scale;
        }
        let (layout, x_off) = paragraph_layout(self, p, self.width, WRAP_WORD_CHAR, false);
        let it = pango_layout_get_iter(layout);
        loop {
            let (origin, baseline, h) = line_metrics(it);
            self.need(h);
            if !self.cr.is_null() {
                draw_line(self.cr, it, self.left + x_off + origin, self.y, baseline);
            }
            self.y += h;
            self.page_empty = false;
            if pango_layout_iter_next_line(it) == 0 {
                break;
            }
        }
        pango_layout_iter_free(it);
        glib::g_object_unref(layout);
        self.y += cmax(p.layout.after, 0.0) * self.scale;
    }

    unsafe fn flow_table(&mut self, t: &DocTable) {
        let g = table_grid(self, t, self.width);
        if g.ncols == 0 {
            return;
        }
        for &row in glib::ptr_array_items::<DocRow>(t.rows) {
            let row = &*row;
            let h = row_box(self, null_mut(), row, &g, self.left, self.y, 0.0);
            self.need(h);
            if !self.cr.is_null() {
                row_box(self, self.cr, row, &g, self.left, self.y, h);
            }
            self.y += h;
            self.page_empty = false;
        }
    }

    /// Lay out the body on pages, drawing the first max_drawn
    unsafe fn run(given: &DocPageSetup, header: *const DocModel, body: &DocModel, footer: *const DocModel, zoom: f64, max_drawn: c_uint) -> Pager {
        let mut setup = DocPageSetup { ..*given };
        doc_page_setup_fix(&mut setup);
        let ctx = pango_font_map_create_context(pango_cairo_font_map_get_default());
        let fo = cairo_font_options_create();
        cairo_font_options_set_antialias(fo, ANTIALIAS_GRAY);
        cairo_font_options_set_hint_style(fo, HINT_STYLE_SLIGHT);
        cairo_font_options_set_hint_metrics(fo, HINT_METRICS_OFF);
        pango_cairo_context_set_font_options(ctx, fo);
        cairo_font_options_destroy(fo);
        pango_cairo_context_set_shape_renderer(ctx, Some(draw_shape), null_mut(), None);

        let scale = PX_PER_PT * if zoom > 0.0 { zoom } else { 1.0 };
        let page_h = lround(setup.height * scale).max(1);
        let mut pg = Pager {
            ctx,
            scale,
            page_w: lround(setup.width * scale).max(1),
            page_h,
            left: setup.left * scale,
            width: cmax((setup.width - setup.left - setup.right) * scale, 16.0),
            top: 0.0,
            bottom: 0.0,
            header_y: setup.header * scale,
            footer_y: (setup.height - setup.footer) * scale,
            header_h: 0.0,
            footer_h: 0.0,
            header: if doc_model_has_content(header) != 0 { header } else { std::ptr::null() },
            footer: if doc_model_has_content(footer) != 0 { footer } else { std::ptr::null() },
            default_font: body.default_font,
            default_size: if body.default_size > 0.0 { body.default_size } else { 11.0 },
            max_drawn: 0,
            surfaces: Vec::new(),
            cr: null_mut(),
            n_pages: 0,
            y: 0.0,
            page_empty: false,
        };
        pg.header_h = if pg.header.is_null() { 0.0 } else { story_box(&pg, null_mut(), pg.header, pg.header_y) };
        pg.footer_h = if pg.footer.is_null() { 0.0 } else { story_box(&pg, null_mut(), pg.footer, 0.0) };
        let gap = STORY_GAP_PT * scale;
        pg.top = cmax(setup.top * scale, if pg.header_h > 0.0 { pg.header_y + pg.header_h + gap } else { 0.0 });
        pg.bottom = cmin((setup.height - setup.bottom) * scale, if pg.footer_h > 0.0 { pg.footer_y - pg.footer_h - gap } else { page_h as f64 });
        if pg.bottom - pg.top < page_h as f64 / 4.0 {
            // Header and footer leave no room: the margins only
            pg.top = setup.top * scale;
            pg.bottom = (setup.height - setup.bottom) * scale;
        }
        pg.max_drawn = max_drawn;

        pg.new_page();
        let mut placed = false;
        for &b in glib::ptr_array_items::<super::doc_writer::DocBlock>(body.blocks) {
            let b = &*b;
            if b.kind == BLOCK_PARAGRAPH {
                pg.flow_paragraph(&*b.para);
                placed = true;
            } else if b.kind == BLOCK_TABLE {
                pg.flow_table(&*b.table);
                placed = true;
            } else if placed {
                pg.new_page();
            }
        }
        pg.finish_page();
        pg
    }

    unsafe fn clear(mut self) {
        self.finish_page();
        for s in self.surfaces.drain(..) {
            cairo_surface_destroy(s);
        }
        glib::g_object_unref(self.ctx);
    }
}

/// Pages the body fills (nothing drawn)
///
/// # Safety
/// `setup` and `body` valid; `header`, `footer` NULL or valid.
pub unsafe extern "C" fn doc_pages_count(setup: *const DocPageSetup, header: *const DocModel, body: *const DocModel, footer: *const DocModel) -> c_uint {
    let pg = Pager::run(&*setup, header, &*body, footer, 1.0, 0);
    let n = pg.n_pages;
    pg.clear();
    n
}

unsafe extern "C" fn surface_destroy_notify(data: *mut c_void) {
    cairo_surface_destroy(data);
}

/// The preview: title, subtitle and page count, then the pages drawn at
/// zoom (0: 1), then the note (may be NULL). header and footer may be NULL.
///
/// # Safety
/// `setup` and `body` valid; the others NULL or valid.
pub unsafe extern "C" fn doc_pages_preview(title: *const c_char, subtitle: *const c_char, setup: *const DocPageSetup, header: *const DocModel, body: *const DocModel, footer: *const DocModel, note: *const c_char, zoom: f64) -> *mut PreviewDoc {
    let doc = preview_doc_new();
    (*doc).paged = 1;
    (*doc).image_zoom = if zoom > 0.0 { cmin(zoom, IMAGE_ZOOM_MAX) } else { 1.0 };
    let mut fixed = DocPageSetup { ..*setup };
    doc_page_setup_fix(&mut fixed);
    let scale = PX_PER_PT * (*doc).image_zoom;
    let page_px = cmax(fixed.width * scale * fixed.height * scale, 1.0);
    let budget = PIXEL_BUDGET / page_px;
    // CLAMP(budget, 1, DOC_PAGES_MAX_DRAWN)
    let max_drawn = (if budget > MAX_DRAWN { MAX_DRAWN } else if budget < 1.0 { 1.0 } else { budget }) as c_uint;

    let pg = Pager::run(&fixed, header, &*body, footer, (*doc).image_zoom, max_drawn);
    let count = glib::printf_u(&ntr("%u page", "%u pages", pg.n_pages as u64), &[pg.n_pages]);
    let full = match glib::cstr(subtitle) {
        Some(sub) if !sub.is_empty() => [sub, " · ".as_bytes(), &count].concat(),
        _ => count,
    };
    let title = glib::cstring(glib::cstr(title).unwrap_or(b""));
    preview_doc_title(doc, title.as_ptr(), glib::cstring(&full).as_ptr());
    let n_drawn = pg.surfaces.len() as c_uint;
    for (i, &s) in pg.surfaces.iter().enumerate() {
        cairo_surface_flush(s);
        let label = glib::printf_u(&tr("Page %1$u of %2$u"), &[i as u32 + 1, pg.n_pages]);
        preview_doc_append(doc, STYLE_DIM, glib::cstring(&label).as_ptr());
        preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        let (w, h) = (cairo_image_surface_get_width(s), cairo_image_surface_get_height(s));
        let stride = cairo_image_surface_get_stride(s);
        // The surface's own memory, freed with the bytes: no copy
        let pixels = g_bytes_new_with_free_func(
            cairo_image_surface_get_data(s).cast(),
            stride as usize * h as usize,
            Some(surface_destroy_notify),
            cairo_surface_reference(s),
        );
        preview_doc_add_pixels(doc, pixels, w, h, stride, w);
        g_bytes_unref(pixels);
        preview_doc_append_len(doc, c"\n\n".as_ptr(), 2);
    }
    if n_drawn < pg.n_pages {
        let more = glib::printf_u(&tr("The first %1$u of %2$u pages are drawn; the text view (m) shows the whole document."), &[n_drawn, pg.n_pages]);
        preview_doc_note(doc, glib::cstring(&more).as_ptr());
    }
    if !note.is_null() {
        preview_doc_note(doc, note);
    }
    pg.clear();
    doc
}

/// The page view (pages) or the text view (doc_model_preview() under
/// doc_writer_page()) of a document
///
/// # Safety
/// As doc_pages_preview().
pub unsafe extern "C" fn doc_pages_or_text(pages: Gboolean, title: *const c_char, subtitle: *const c_char, setup: *const DocPageSetup, header: *const DocModel, body: *const DocModel, footer: *const DocModel, note: *const c_char, zoom: f64) -> *mut PreviewDoc {
    if pages != 0 {
        return doc_pages_preview(title, subtitle, setup, header, body, footer, note, zoom);
    }
    let h: *mut PreviewDoc = if header.is_null() { null_mut() } else { doc_model_preview(header).cast() };
    let b: *mut PreviewDoc = doc_model_preview(body).cast();
    let f: *mut PreviewDoc = if footer.is_null() { null_mut() } else { doc_model_preview(footer).cast() };
    let doc: *mut PreviewDoc = doc_writer_page(title, subtitle, h.cast(), b.cast(), f.cast(), note).cast();
    if !h.is_null() {
        preview_doc_free(h);
    }
    preview_doc_free(b);
    if !f.is_null() {
        preview_doc_free(f);
    }
    doc
}
