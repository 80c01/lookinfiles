//! The render of a minimap (widgets/minimap.rs): a scaled drawing of
//! the text view as laid out on screen (wrapped lines, font sizes, line
//! backgrounds of code panels and quotes, embedded widgets and images), not
//! the raw lines of the buffer. As in VS Code, a long document keeps a
//! readable scale and the minimap scrolls with the view (minimap_geometry);
//! only the part around what is shown is drawn, into an offscreen render
//! kept between frames (MinimapCache).
//!
//! Written on the C API of GTK, cairo and Pango, as the C was.

use crate::preview::preview_state::{preview_state_kind, preview_state_raw};
use crate::core::app_types::AppData;
use crate::core::line_diff;
use crate::theme::palette::{self, PAL_BG_VIEW, PAL_BORDER, PAL_FG, PAL_GUTTER_ADDED, PAL_GUTTER_DELETED,
                            PAL_GUTTER_MODIFIED, PAL_RULE, PAL_SCROLLBAR};
use crate::widgets::diff_gutter;
use crate::gtk_glue::get_data_ptr;
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::prelude::*;
use crate::widgets::minimap_geometry::{minimap_geometry_compute, minimap_geometry_compute_fixed, MinimapGeometry};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;
const FALSE: Gboolean = 0;

pub use crate::core::app_types::MINIMAP_WIDTH;
/// MINIMAP_MAX_SCALE (minimap_geometry.rs)
const MINIMAP_MAX_SCALE: f64 = 0.25;
/// The surface a texture was made from (set by pdf_worker)
pub const MINIMAP_TEXTURE_SOURCE: &CStr = c"minimap-source";

/// Height of the offscreen render, in minimap heights: scrolling within it
/// only repaints, past it the render is rebuilt around the new position
const CACHE_SCREENS: c_int = 3;
/// A visibility change that may come from a height estimate is checked
/// again one frame later (minimap.rs)
pub const SETTLE_MS: c_uint = 16;

/// Longest time the previous render stands in for a layout in progress
const LAYOUT_WAIT_US: i64 = 200 * 1000;
/// Pause in a resize after which the render is redrawn at the new size:
/// redrawing it at every frame of a panel drag took most of the frame
const RESIZE_SETTLE_US: i64 = 120 * 1000;
/// Lines drawn per step of the idle fill, and the time one fill call may take
const FILL_LINES: c_int = 32;
const FILL_BUDGET_US: i64 = 4000;

use crate::core::file_types::{FILE_KIND_PDF, FILE_KIND_PRESENTATION};

/// Offscreen render of the part of the document around what the minimap
/// shows (the minimap scrolls over long documents)
pub struct MinimapCache {
    surface: *mut cairo::cairo_surface_t,
    width: c_int,
    height: c_int,
    top: f64,   // minimap content y of the surface's first row
    scale: f64, // scale it was drawn at
    stale: bool, // the text changed: redraw, but the old render may stand in
    incomplete_since: i64, // monotonic time the new layout was first found incomplete
    // Drawing: the frame draws the lines shown, an idle fill the rest of
    // the render (fill_source), so a new text costs one screen in its frame
    view: *mut gtk::GtkTextView, // referenced while the render is not complete
    sx: f64,
    font_scale: f64,
    detailed: bool, // text drawn run by run (else one bar per line)
    range_first: c_int, // buffer lines of the whole render
    range_last: c_int,
    done_first: c_int, // buffer lines drawn so far
    done_last: c_int,
    done_top: f64, // their content y range
    done_bottom: f64,
    fill_source: c_uint,
    // Size or layout of the view changed (panel resize, wrapping): the
    // render is scaled to stand in until the geometry has not moved for
    // RESIZE_SETTLE_US, then redrawn once (resize_source)
    geometry_changed_at: i64,
    resize_source: c_uint,
}

impl Default for MinimapCache {
    fn default() -> Self {
        MinimapCache { surface: null_mut(), width: 0, height: 0, top: 0.0, scale: 0.0, stale: false,
                       incomplete_since: 0, view: null_mut(), sx: 0.0, font_scale: 0.0, detailed: false,
                       range_first: 0, range_last: 0, done_first: 0, done_last: 0, done_top: 0.0, done_bottom: 0.0,
                       fill_source: 0, geometry_changed_at: 0, resize_source: 0 }
    }
}

unsafe fn set_source_role(cr: *mut cairo::cairo_t, role: usize, alpha: f64) {
    let (r, g, b) = palette::rgb(role);
    cairo::cairo_set_source_rgba(cr, r, g, b, alpha);
}

extern "C" {
    fn pango_cairo_create_layout(cr: *mut c_void) -> *mut c_void;
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_buffer_get_type() -> glib::GType;
    fn gtk_source_buffer_ensure_highlight(buffer: *mut c_void, start: *const gtk::GtkTextIter,
                                          end: *const gtk::GtkTextIter);
}

/// CLAMP(): high wins over low
fn clamp<T: PartialOrd>(v: T, low: T, high: T) -> T {
    if v > high {
        high
    } else if v < low {
        low
    } else {
        v
    }
}

fn iter() -> gtk::GtkTextIter {
    // SAFETY: a plain struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn now() -> i64 {
    // SAFETY: no arguments
    unsafe { glib::g_get_monotonic_time() }
}

// --- Geometry --------------------------------------------------------------

/// A view of pages (PDF, slides): a fixed scale, the width of the minimap
fn is_paged_view(view: &gtk4::TextView) -> bool {
    let buffer = view.buffer();
    if !get_data_ptr(&buffer, c"minimap_paged").is_null() || buffer.tag_table().lookup("pdf_page_badge").is_some() {
        return true;
    }
    let app = get_data_ptr(view, c"app") as *const AppData;
    // SAFETY: "app" of a view is the application's data, alive with it
    !app.is_null() && unsafe {
        preview_state_raw(app) == FALSE && matches!(preview_state_kind(app), FILE_KIND_PDF | FILE_KIND_PRESENTATION)
    }
}

/// Scale, minimap scroll and slider for the view's current position (false
/// when the view has no adjustment or nothing to show)
pub fn geometry(minimap: &gtk4::Widget, view: &gtk4::TextView) -> (bool, MinimapGeometry) {
    let mut g = MinimapGeometry::default();
    let Some(vadj) = view.vadjustment() else { return (false, g) };
    let lower = vadj.lower();
    let upper = vadj.upper() - lower;
    let page = vadj.page_size();
    let value = vadj.value() - lower;
    let height = minimap.height() as f64;
    if is_paged_view(view) {
        let view_w = view.width();
        let mut mm_w = minimap.width();
        if mm_w <= 0 {
            mm_w = MINIMAP_WIDTH;
        }
        if view_w > 0 {
            let sx = ((mm_w - 4) as f64 / view_w as f64).min(MINIMAP_MAX_SCALE);
            if sx > 0.0 {
                let ok = minimap_geometry_compute_fixed(upper, page, value, height, sx, &mut g);
                return (ok, g);
            }
        }
    }
    let ok = minimap_geometry_compute(upper, page, value, height, &mut g);
    (ok, g)
}

// --- Drawing one run, one line ---------------------------------------------

unsafe fn rgba_prop(tag: *mut gobject::GObject, name: &CStr) -> Option<gdk::GdkRGBA> {
    let mut c: *mut gdk::GdkRGBA = null_mut();
    gobject::g_object_get(tag, name.as_ptr(), &mut c as *mut *mut gdk::GdkRGBA, std::ptr::null::<c_char>());
    if c.is_null() {
        return None;
    }
    let out = *c;
    gdk::gdk_rgba_free(c);
    Some(out)
}

/// Colours applied at an iterator: text foreground and paragraph
/// background (highest-priority tag wins)
unsafe fn tag_colors(it: *const gtk::GtkTextIter) -> (Option<gdk::GdkRGBA>, Option<gdk::GdkRGBA>) {
    let (mut fg, mut bg) = (None, None);
    let tags = gtk::gtk_text_iter_get_tags(it); // ascending priority
    let mut l = tags;
    while !l.is_null() {
        let tag = (*l).data as *mut gobject::GObject;
        let (mut fg_set, mut bg_set): (Gboolean, Gboolean) = (FALSE, FALSE);
        gobject::g_object_get(tag, c"foreground-set".as_ptr(), &mut fg_set as *mut Gboolean,
                              c"paragraph-background-set".as_ptr(), &mut bg_set as *mut Gboolean,
                              std::ptr::null::<c_char>());
        if fg_set != FALSE {
            if let Some(c) = rgba_prop(tag, c"foreground-rgba") {
                fg = Some(c);
            }
        }
        if bg_set != FALSE {
            if let Some(c) = rgba_prop(tag, c"paragraph-background-rgba") {
                bg = Some(c);
            }
        }
        l = (*l).next;
    }
    glib::g_slist_free(tags);
    (fg, bg)
}

unsafe extern "C" fn surface_destroy(data: *mut c_void) {
    cairo::cairo_surface_destroy(data.cast());
}

/// A texture (PDF page) painted at the minimap scale. The downscaled copy
/// is kept on the texture so that redraws do not download it again; it is
/// made from the texture's MINIMAP_TEXTURE_SOURCE when there is one
/// (cheap), else from the whole texture.
unsafe fn draw_texture(cc: *mut cairo::cairo_t, tex: *mut gdk::GdkTexture, x: f64, y: f64, w: f64) -> bool {
    let tw = gdk::gdk_texture_get_width(tex);
    let th = gdk::gdk_texture_get_height(tex);
    if tw <= 0 || th <= 0 || w < 1.0 {
        return false;
    }
    let dw = ((w + 0.5) as c_int).max(1);
    let scale = dw as f64 / tw as f64;
    let dh = ((th as f64 * scale + 0.5) as c_int).max(1);
    let mut small = gobject::g_object_get_data(tex.cast(), c"minimap-thumb".as_ptr()) as *mut cairo::cairo_surface_t;
    if small.is_null() || cairo::cairo_image_surface_get_width(small) != dw
       || cairo::cairo_image_surface_get_height(small) != dh
    {
        let mut src =
            gobject::g_object_get_data(tex.cast(), MINIMAP_TEXTURE_SOURCE.as_ptr()) as *mut cairo::cairo_surface_t;
        let mut full: *mut cairo::cairo_surface_t = null_mut();
        let mut src_scale = scale;
        if !src.is_null() && cairo::cairo_image_surface_get_width(src) > 0 {
            src_scale = dw as f64 / cairo::cairo_image_surface_get_width(src) as f64;
        } else {
            full = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, tw, th);
            gdk::gdk_texture_download(tex, cairo::cairo_image_surface_get_data(full),
                                      cairo::cairo_image_surface_get_stride(full) as usize);
            cairo::cairo_surface_mark_dirty(full);
            src = full;
        }
        small = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, dw, dh);
        let sc = cairo::cairo_create(small);
        cairo::cairo_scale(sc, src_scale, src_scale);
        cairo::cairo_set_source_surface(sc, src, 0.0, 0.0);
        // GOOD: a box filter when shrinking, far cheaper than BEST
        cairo::cairo_pattern_set_filter(cairo::cairo_get_source(sc), cairo::FILTER_GOOD);
        cairo::cairo_paint(sc);
        cairo::cairo_destroy(sc);
        if !full.is_null() {
            cairo::cairo_surface_destroy(full);
        }
        gobject::g_object_set_data_full(tex.cast(), c"minimap-thumb".as_ptr(), small.cast(), Some(surface_destroy));
    }
    cairo::cairo_save(cc);
    cairo::cairo_set_source_surface(cc, small, x, y);
    cairo::cairo_rectangle(cc, x, y, dw as f64, dh as f64);
    cairo::cairo_fill(cc);
    cairo::cairo_restore(cc);
    true
}

/// Whether a character is white space (g_unichar_isspace())
fn is_space(c: u32) -> bool {
    // SAFETY: a plain function
    unsafe { glib::g_unichar_isspace(c) != FALSE }
}

/// One run of text (same tags) of a display line
unsafe fn draw_run(cc: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, view: *mut gtk::GtkTextView,
                   rs: *const gtk::GtkTextIter, re: *const gtk::GtkTextIter, sx: f64, sy: f64, font_scale: f64) {
    let mut loc = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
    gtk::gtk_text_view_get_iter_location(view, rs, &mut loc);

    let anchor = gtk::gtk_text_iter_get_child_anchor(rs);
    let paintable = gtk::gtk_text_iter_get_paintable(rs);
    if !anchor.is_null() || !paintable.is_null() {
        let (mut w, mut h) = (loc.width, loc.height);
        if !anchor.is_null() {
            let mut n: c_uint = 0;
            let widgets = gtk::gtk_text_child_anchor_get_widgets(anchor, &mut n);
            if n > 0 {
                w = gtk::gtk_widget_get_width(*widgets);
                h = gtk::gtk_widget_get_height(*widgets);
            }
            glib::g_free(widgets.cast());
        }
        if !paintable.is_null()
           && gobject::g_type_check_instance_is_a(paintable.cast(), gdk::gdk_texture_get_type()) != FALSE
        {
            let tex = paintable as *mut gdk::GdkTexture;
            let tw = gdk::gdk_texture_get_width(tex);
            let th = gdk::gdk_texture_get_height(tex);
            if w <= 0 {
                w = tw;
            }
            if h <= 0 {
                h = th;
            }
            let mm_width = cairo::cairo_image_surface_get_width(cairo::cairo_get_target(cc));
            let max_w = if mm_width > 4 { (mm_width - 4) as f64 } else { w as f64 * sx };
            let tex_w = (w as f64 * sx).min(max_w);
            let tex_x = clamp(2.0 + loc.x as f64 * sx, 2.0, (mm_width - 2) as f64 - tex_w);
            if draw_texture(cc, tex, tex_x, loc.y as f64 * sy, tex_w) {
                return;
            }
        }
        set_source_role(cc, PAL_RULE, 1.0); // table / image block
        cairo::cairo_rectangle(cc, 2.0 + loc.x as f64 * sx, loc.y as f64 * sy, (w as f64 * sx).max(1.0),
                               (h as f64 * sy).max(1.0));
        cairo::cairo_fill(cc);
        return;
    }

    let raw = gtk::gtk_text_iter_get_text(rs, re);
    glib::g_strdelimit(raw, c"\n\t".as_ptr(), b' ' as c_char);
    let text = glib::g_strchomp(glib::g_strchug(raw)); // g_strstrip()
    if *text == 0 {
        glib::g_free(raw.cast());
        return;
    }
    let (fg, _) = tag_colors(rs);
    match fg {
        Some(fg) => cairo::cairo_set_source_rgba(cc, fg.red as f64, fg.green as f64, fg.blue as f64, 0.9),
        None => set_source_role(cc, PAL_FG, 0.75),
    }
    // Skip the leading spaces that were stripped: start where the text starts
    let mut first = *rs;
    while gtk::gtk_text_iter_compare(&first, re) < 0 && is_space(gtk::gtk_text_iter_get_char(&first)) {
        gtk::gtk_text_iter_forward_char(&mut first);
    }
    gtk::gtk_text_view_get_iter_location(view, &first, &mut loc);
    let px = loc.height as f64 * font_scale;
    if px >= 2.5 {
        let fd = pango::pango_font_description_from_string(c"Sans".as_ptr());
        pango::pango_font_description_set_absolute_size(fd, px * 0.8 * pango::PANGO_SCALE as f64);
        pango::pango_layout_set_font_description(layout, fd);
        pango::pango_font_description_free(fd);
        pango::pango_layout_set_text(layout, text, -1);
        cairo::cairo_move_to(cc, 2.0 + loc.x as f64 * sx,
                             loc.y as f64 * sy + (loc.height as f64 * sy - px) / 2.0);
        pango_cairo_show_layout(cc.cast(), layout.cast());
    } else {
        // Too small for glyphs: one block per word, as in VS Code, on whole
        // pixel rows so that lines stay apart (a 2 px line: 1 px of ink)
        let mut end_loc = gdk::GdkRectangle { x: 0, y: 0, width: 0, height: 0 };
        gtk::gtk_text_view_get_iter_location(view, re, &mut end_loc);
        let n = gtk::gtk_text_iter_get_offset(re) - gtk::gtk_text_iter_get_offset(&first);
        let cw = if end_loc.y == loc.y && end_loc.x > loc.x && n > 0 {
            (end_loc.x - loc.x) as f64 / n as f64
        } else {
            loc.height as f64 * 0.5
        };
        let line_h = loc.height as f64 * sy;
        let h = ((line_h * 0.6) as c_int).max(1);
        let y = (loc.y as f64 * sy + (line_h - h as f64) / 2.0 + 0.5) as c_int;
        let mut word: i32 = -1;
        let chars = CStr::from_ptr(text).to_bytes();
        let mut col: i32 = 0;
        let mut p = 0usize;
        loop {
            let at_end = p >= chars.len();
            let ink = !at_end && !is_space(glib::g_utf8_get_char(text.add(p)));
            if ink && word < 0 {
                word = col;
            } else if !ink && word >= 0 {
                cairo::cairo_rectangle(cc, 2.0 + (loc.x as f64 + word as f64 * cw) * sx, y as f64,
                                       ((col - word) as f64 * cw * sx).max(1.0), h as f64);
                word = -1;
            }
            if at_end {
                break;
            }
            p += utf8_len(chars[p]);
            col += 1;
        }
        cairo::cairo_fill(cc);
    }
    glib::g_free(raw.cast());
}

/// Bytes of the UTF-8 character starting with b (g_utf8_next_char())
fn utf8_len(b: u8) -> usize {
    match b {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

// --- The render ------------------------------------------------------------

unsafe fn cache_stop_fill(cache: &mut MinimapCache) {
    if cache.fill_source != 0 {
        glib::g_source_remove(cache.fill_source);
        cache.fill_source = 0;
    }
    if !cache.view.is_null() {
        gobject::g_object_unref(cache.view.cast());
        cache.view = null_mut();
    }
}

/// Drop the render: its surface, its sources, the view it holds
pub fn cache_clear(cache: &mut MinimapCache) {
    // SAFETY: the cache's own sources, reference and surface
    unsafe {
        cache_stop_fill(cache);
        if cache.resize_source != 0 {
            glib::g_source_remove(cache.resize_source);
        }
        if !cache.surface.is_null() {
            cairo::cairo_surface_destroy(cache.surface);
        }
    }
    *cache = MinimapCache::default();
}

/// The text changed: the render is redrawn on the next draw, but stays
/// available to stand in while the new layout is incomplete
pub fn cache_mark_stale(cache: &mut MinimapCache) {
    // SAFETY: the cache's own source and reference
    unsafe { cache_stop_fill(cache) };
    cache.stale = true;
}

/// Does the render cover what the minimap shows now (drawn lines only)?
fn cache_covers(c: &MinimapCache, g: &MinimapGeometry, width: c_int, height: c_int) -> bool {
    let height = height as f64;
    !c.surface.is_null() && !c.stale && c.width == width && c.scale == g.scale && g.offset >= c.top - 0.5
    && g.offset + height <= c.top + c.height as f64 + 0.5 && g.offset >= c.done_top - 0.5
    && g.offset + height <= c.done_bottom + 0.5
}

/// Whether a line is hidden on purpose (folded Org heading): its zero
/// height is final
unsafe fn line_invisible(it: *const gtk::GtkTextIter) -> bool {
    let mut hidden = false;
    let tags = gtk::gtk_text_iter_get_tags(it);
    let mut l = tags;
    while !l.is_null() {
        let (mut set, mut invisible): (Gboolean, Gboolean) = (FALSE, FALSE);
        gobject::g_object_get((*l).data.cast(), c"invisible-set".as_ptr(), &mut set as *mut Gboolean,
                              c"invisible".as_ptr(), &mut invisible as *mut Gboolean, std::ptr::null::<c_char>());
        if set != FALSE {
            hidden = invisible != FALSE;
        }
        l = (*l).next;
    }
    glib::g_slist_free(tags);
    hidden
}

unsafe fn line_yrange(view: *mut gtk::GtkTextView, it: *const gtk::GtkTextIter) -> (c_int, c_int) {
    let (mut ly, mut lh) = (0, 0);
    gtk::gtk_text_view_get_line_yrange(view, it, &mut ly, &mut lh);
    (ly, lh)
}

unsafe fn iter_at_line(buffer: *mut gtk::GtkTextBuffer, line: c_int) -> gtk::GtkTextIter {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut it, line);
    it
}

unsafe fn line_at_y(view: *mut gtk::GtkTextView, y: c_int) -> c_int {
    let mut it = iter();
    gtk::gtk_text_view_get_line_at_y(view, &mut it, y, null_mut());
    gtk::gtk_text_iter_get_line(&it)
}

/// Whether GtkTextView has laid out every line the minimap would draw for
/// g. After new text is set it measures the lines in the background: a
/// line not measured yet has no height, so it and every line after it would
/// be drawn piled at one spot, and the minimap would flash a cut-off
/// document.
unsafe fn layout_complete(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, g: &MinimapGeometry,
                          height: c_int) -> bool {
    let sy = g.scale;
    let top = (g.offset - height as f64 * (CACHE_SCREENS - 1) as f64 / 2.0).max(0.0);
    let bottom = g.offset + height as f64 * (CACHE_SCREENS + 1) as f64 / 2.0;
    let lines = gtk::gtk_text_buffer_get_line_count(buffer);
    for i in line_at_y(view, (top / sy) as c_int)..lines {
        let it = iter_at_line(buffer, i);
        let (ly, lh) = line_yrange(view, &it);
        if lh == 0 && !line_invisible(&it) {
            return false;
        }
        if (ly + lh) as f64 * sy > bottom {
            break;
        }
    }
    true
}

/// Draw buffer line i into the render (cc in content coordinates)
unsafe fn draw_line(cc: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, buffer: *mut gtk::GtkTextBuffer,
                    view: *mut gtk::GtkTextView, c: &MinimapCache, i: c_int) {
    let (sx, sy, font_scale) = (c.sx, c.scale, c.font_scale);
    let width = c.width as f64;
    let ls = iter_at_line(buffer, i);
    let (ly, lh) = line_yrange(view, &ls);
    // A hidden line (folded, invisible text) draws nothing; walking its
    // display lines would also trip GTK, which skips a line of height 0
    // and then checks the iter against the next line's layout
    if lh <= 0 || (ly + lh) as f64 * sy < c.top || ly as f64 * sy > c.top + c.height as f64 {
        return;
    }
    if let (_, Some(bg)) = tag_colors(&ls) {
        cairo::cairo_set_source_rgba(cc, bg.red as f64, bg.green as f64, bg.blue as f64, bg.alpha as f64);
        cairo::cairo_rectangle(cc, 0.0, ly as f64 * sy, width, (lh as f64 * sy).max(1.0));
        cairo::cairo_fill(cc);
    }
    let mut lend = ls;
    if gtk::gtk_text_iter_ends_line(&lend) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut lend);
    }
    if !c.detailed {
        let len = gtk::gtk_text_iter_get_line_offset(&lend);
        if len > 0 {
            set_source_role(cc, PAL_FG, 0.6);
            cairo::cairo_rectangle(cc, 2.0, (ly as f64 * sy + 0.5) as c_int as f64,
                                   (len as f64 * 7.0 * sx).min(width - 2.0),
                                   ((lh as f64 * sy * 0.5) as c_int).max(1) as f64);
            cairo::cairo_fill(cc);
        }
        return;
    }
    // Each display (wrapped) line, run by run
    let mut ds = ls;
    loop {
        let mut de = ds;
        gtk::gtk_text_view_forward_display_line_end(view, &mut de);
        if gtk::gtk_text_iter_compare(&de, &lend) > 0 || gtk::gtk_text_iter_get_line(&de) != i {
            de = lend;
        }
        let mut rs = ds;
        while gtk::gtk_text_iter_compare(&rs, &de) < 0 {
            let mut re = rs;
            if !gtk::gtk_text_iter_get_child_anchor(&rs).is_null() || !gtk::gtk_text_iter_get_paintable(&rs).is_null() {
                gtk::gtk_text_iter_forward_char(&mut re);
            } else {
                gtk::gtk_text_iter_forward_to_tag_toggle(&mut re, null_mut());
                // stop before an embedded object so it is drawn as a block
                let mut scan = rs;
                while gtk::gtk_text_iter_compare(&scan, &re) < 0 && gtk::gtk_text_iter_compare(&scan, &de) < 0 {
                    if gtk::gtk_text_iter_get_char(&scan) == 0xFFFC && gtk::gtk_text_iter_equal(&scan, &rs) == FALSE {
                        re = scan;
                        break;
                    }
                    gtk::gtk_text_iter_forward_char(&mut scan);
                }
            }
            if gtk::gtk_text_iter_compare(&re, &de) > 0 {
                re = de;
            }
            if gtk::gtk_text_iter_equal(&re, &rs) != FALSE {
                break;
            }
            draw_run(cc, layout, view, &rs, &re, sx, sy, font_scale);
            rs = re;
        }
        let mut next = ds;
        if gtk::gtk_text_view_forward_display_line(view, &mut next) == FALSE || gtk::gtk_text_iter_get_line(&next) != i
           || gtk::gtk_text_iter_compare(&next, &ds) <= 0
        {
            break;
        }
        ds = next;
    }
}

/// Draw buffer lines first..last into the render
unsafe fn draw_lines(c: &MinimapCache, buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, first: c_int,
                     last: c_int) {
    if first > last {
        return;
    }
    // GtkSourceView colours only what has been shown: colour the drawn lines
    #[cfg(have_gsv)]
    if c.detailed && gobject::g_type_check_instance_is_a(buffer.cast(), gtk_source_buffer_get_type()) != FALSE {
        let hs = iter_at_line(buffer, first);
        let mut he = iter_at_line(buffer, last);
        if gtk::gtk_text_iter_ends_line(&he) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut he);
        }
        gtk_source_buffer_ensure_highlight(buffer.cast(), &hs, &he);
    }
    let cc = cairo::cairo_create(c.surface);
    cairo::cairo_translate(cc, 0.0, -c.top);
    let layout = pango_cairo_create_layout(cc.cast()) as *mut pango::PangoLayout;
    for i in first..=last {
        draw_line(cc, layout, buffer, view, c, i);
    }
    gobject::g_object_unref(layout.cast());
    cairo::cairo_destroy(cc);
}

/// Content y of the top of line i, or of its bottom
unsafe fn line_edge(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, sy: f64, i: c_int, bottom: bool)
                    -> f64 {
    let it = iter_at_line(buffer, i);
    let (ly, lh) = line_yrange(view, &it);
    (if bottom { ly + lh } else { ly }) as f64 * sy
}

/// Idle: draw the rest of the render, below the lines shown then above, a
/// few milliseconds at a time (input and frames go first)
unsafe extern "C" fn on_fill_idle(data: *mut c_void) -> Gboolean {
    let c = &mut *(data as *mut MinimapCache);
    let view = c.view;
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let lines = gtk::gtk_text_buffer_get_line_count(buffer);
    c.range_last = c.range_last.min(lines - 1);
    let deadline = now() + FILL_BUDGET_US;
    while now() < deadline {
        if c.done_last < c.range_last {
            let to = (c.done_last + FILL_LINES).min(c.range_last);
            draw_lines(c, buffer, view, c.done_last + 1, to);
            c.done_last = to;
            c.done_bottom = line_edge(buffer, view, c.scale, to, true);
        } else if c.done_first > c.range_first {
            let from = (c.done_first - FILL_LINES).max(c.range_first);
            draw_lines(c, buffer, view, from, c.done_first - 1);
            c.done_first = from;
            c.done_top = line_edge(buffer, view, c.scale, from, false);
        } else {
            break;
        }
    }
    if c.done_last < c.range_last || c.done_first > c.range_first {
        return glib::G_SOURCE_CONTINUE;
    }
    c.fill_source = 0;
    gobject::g_object_unref(c.view.cast());
    c.view = null_mut();
    glib::G_SOURCE_REMOVE
}

/// Make the offscreen render of the document lines around the minimap's
/// position (cached): the lines shown now, the others by the idle fill
unsafe fn build_cache(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView, c: &mut MinimapCache, width: c_int,
                      height: c_int, g: &MinimapGeometry) {
    cache_clear(c);
    let view_w = gtk::gtk_widget_get_width(view.cast());
    if width <= 0 || height <= 0 || g.scale <= 0.0 || view_w <= 0 {
        return;
    }
    let sy = g.scale;
    let want = g.content.min(height as f64 * CACHE_SCREENS as f64);
    let mut ch = want as c_int + if ((want as c_int) as f64) < want { 1 } else { 0 };
    ch = ch.max(height);
    c.surface = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, width, ch);
    c.width = width;
    c.height = ch;
    c.scale = sy;
    // Centered on the shown part, within the content
    c.top = if g.content <= ch as f64 {
        0.0
    } else {
        clamp(g.offset - (ch - height) as f64 / 2.0, 0.0, g.content - ch as f64) as c_int as f64
    };
    c.sx = (width - 4) as f64 / view_w as f64;
    c.font_scale = c.sx.min(sy);

    // Background identical to the preview pane
    let cc = cairo::cairo_create(c.surface);
    set_source_role(cc, PAL_BG_VIEW, 1.0);
    cairo::cairo_paint(cc);
    cairo::cairo_destroy(cc);

    // Buffer lines of the whole render, and of the part shown
    c.range_first = line_at_y(view, (c.top / sy) as c_int);
    c.range_last = line_at_y(view, ((c.top + ch as f64) / sy) as c_int);
    c.detailed = c.range_last - c.range_first <= 5000; // very dense: one bar per line
    let shown_first = clamp(line_at_y(view, (g.offset.max(c.top) / sy) as c_int), c.range_first, c.range_last);
    let shown_last =
        clamp(line_at_y(view, ((g.offset + height as f64).min(c.top + ch as f64) / sy) as c_int), shown_first,
              c.range_last);
    draw_lines(c, buffer, view, shown_first, shown_last);
    c.done_first = shown_first;
    c.done_last = shown_last;
    c.done_top = line_edge(buffer, view, sy, shown_first, false);
    c.done_bottom = line_edge(buffer, view, sy, shown_last, true);
    if shown_first > c.range_first || shown_last < c.range_last {
        c.view = gobject::g_object_ref(view.cast()).cast();
        c.fill_source = glib::g_idle_add_full(glib::G_PRIORITY_LOW, Some(on_fill_idle), (c as *mut MinimapCache).cast(),
                                              None);
    }
}

// --- Change marks, resizes, the frame ---------------------------------------

/// Git change marks (diff_gutter) as a bar along the left edge, like VS
/// Code: runs of added / modified lines in one rectangle, deletions as a
/// red tick
unsafe fn draw_change_marks(cr: *mut cairo::cairo_t, view: *mut gtk::GtkTextView, g: &MinimapGeometry, height: c_int) {
    let sy = g.scale;
    let shown_end = g.offset + height as f64;
    let view_ref: Borrowed<gtk4::TextView> = from_glib_borrow(view);
    let marks = diff_gutter::marks(&*view_ref);
    if marks.is_empty() || sy <= 0.0 {
        return;
    }
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let n = marks.len().min(gtk::gtk_text_buffer_get_line_count(buffer).max(0) as usize);
    const X: f64 = 1.0;
    const W: f64 = 3.0;
    const CHANGE: u8 = line_diff::ADDED | line_diff::MODIFIED;
    const DELETED: u8 = line_diff::DELETED_ABOVE | line_diff::DELETED_BELOW;
    let mut i = 0usize;
    while i < n {
        let kind = marks[i] & CHANGE;
        if marks[i] & DELETED != 0 {
            let it = iter_at_line(buffer, i as c_int);
            let (ly, lh) = line_yrange(view, &it);
            let dy = (if marks[i] & line_diff::DELETED_ABOVE != 0 { ly } else { ly + lh }) as f64 * sy;
            if dy >= g.offset - 2.0 && dy <= shown_end + 2.0 {
                set_source_role(cr, PAL_GUTTER_DELETED, 1.0);
                cairo::cairo_rectangle(cr, X, (dy - 1.0).min(g.content - 2.0), W, 2.0);
                cairo::cairo_fill(cr);
            }
        }
        if kind == 0 {
            i += 1;
            continue;
        }
        // Run of lines with the same mark
        let mut j = i;
        while j + 1 < n && marks[j + 1] & CHANGE == kind && marks[j + 1] & DELETED == 0 {
            j += 1;
        }
        let it = iter_at_line(buffer, i as c_int);
        let (mut ly, mut lh) = line_yrange(view, &it);
        let y0 = ly as f64 * sy;
        if j != i {
            let it = iter_at_line(buffer, j as c_int);
            (ly, lh) = line_yrange(view, &it);
        }
        let y1 = (ly + lh) as f64 * sy;
        i = j + 1;
        if y1 < g.offset || y0 > shown_end {
            continue;
        }
        set_source_role(cr, if kind & line_diff::ADDED != 0 { PAL_GUTTER_ADDED } else { PAL_GUTTER_MODIFIED }, 1.0);
        cairo::cairo_rectangle(cr, X, y0, W, (y1 - y0).max(2.0));
        cairo::cairo_fill(cr);
    }
}

unsafe extern "C" fn redraw_later(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_queue_draw(data.cast());
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn object_unref(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

struct ResizeRedraw {
    widget: *mut gtk::GtkWidget,
    cache: *mut MinimapCache,
}

unsafe extern "C" fn resize_redraw_free(data: *mut c_void) {
    let r = Box::from_raw(data as *mut ResizeRedraw);
    gobject::g_object_unref(r.widget.cast());
}

/// Check again when the geometry has not moved for RESIZE_SETTLE_US
unsafe fn schedule_resize_check(widget: *mut gtk::GtkWidget, cache: *mut MinimapCache) {
    let waited = now() - (*cache).geometry_changed_at;
    let ms = ((RESIZE_SETTLE_US - waited).max(0) / 1000) as c_uint + 1;
    let r = Box::into_raw(Box::new(ResizeRedraw { widget: gobject::g_object_ref(widget.cast()).cast(), cache }));
    (*cache).resize_source =
        glib::g_timeout_add_full(glib::G_PRIORITY_DEFAULT, ms, Some(on_resize_settled), r.cast(), Some(resize_redraw_free));
}

unsafe extern "C" fn on_resize_settled(data: *mut c_void) -> Gboolean {
    let r = &*(data as *const ResizeRedraw);
    let cache = &mut *r.cache;
    cache.resize_source = 0;
    if now() - cache.geometry_changed_at < RESIZE_SETTLE_US {
        schedule_resize_check(r.widget, cache); // changed again meanwhile
        return glib::G_SOURCE_REMOVE;
    }
    // Lines may wrap differently at the new width: draw everything again
    cache.geometry_changed_at = 0;
    cache_mark_stale(cache);
    gtk::gtk_widget_queue_draw(r.widget);
    glib::G_SOURCE_REMOVE
}

/// The view's size or layout changed: the render stands in (scaled to the
/// new content scale) while it keeps changing, and is drawn again once it
/// settles
///
/// # Safety
/// `widget` is a live widget; cache stays at this address until
/// cache_clear() (its sources keep a pointer to it).
pub unsafe fn cache_mark_resized(widget: *mut gtk::GtkWidget, cache: &mut MinimapCache) {
    if cache.surface.is_null() {
        return;
    }
    cache_stop_fill(cache);
    cache.geometry_changed_at = now();
    if cache.resize_source == 0 {
        schedule_resize_check(widget, cache);
    }
}

/// While the view's geometry keeps changing, paint the existing render
/// scaled to the new content scale instead of drawing it again (a copy,
/// not text layout). FALSE: draw the render now.
unsafe fn paint_resize_stand_in(cr: *mut cairo::cairo_t, cache: &MinimapCache, g: &MinimapGeometry) -> bool {
    if cache.surface.is_null() || cache.stale || cache.resize_source == 0 || cache.scale <= 0.0 || g.scale <= 0.0 {
        return false;
    }
    let k = g.scale / cache.scale;
    cairo::cairo_save(cr);
    cairo::cairo_translate(cr, 0.0, cache.top * k - g.offset);
    cairo::cairo_scale(cr, 1.0, k);
    cairo::cairo_set_source_surface(cr, cache.surface, 0.0, 0.0);
    cairo::cairo_pattern_set_filter(cairo::cairo_get_source(cr), cairo::FILTER_FAST);
    cairo::cairo_paint(cr);
    cairo::cairo_restore(cr);
    true
}

/// Scaled drawing of text_view as displayed (wrapped lines, sizes,
/// backgrounds, tables, images) with the visible range; scrolls over long
/// documents, as in VS Code. The drawn part is cached in cache.
///
/// # Safety
/// `widget`, `cr`, `buffer` and `text_view` are live (buffer and view may
/// be NULL); cache stays at this address until cache_clear() (its sources
/// keep a pointer to it).
pub unsafe fn draw_content(widget: *mut gtk::GtkWidget, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                           buffer: *mut gtk::GtkTextBuffer, text_view: *mut gtk::GtkTextView, cache: &mut MinimapCache) {
    if width <= 0 || height <= 0 || buffer.is_null() || text_view.is_null() {
        return;
    }
    let (ok, g) = geometry(&from_glib_borrow(widget), &from_glib_borrow(text_view));
    if ok {
        // Rebuilt on resize, rescale, or when scrolled out of the render.
        // While GtkTextView is still laying out changed text, the previous
        // render stands in (at most LAYOUT_WAIT_US), checked again next frame.
        let mut stand_in = false;
        if !cache_covers(cache, &g, width, height) {
            stand_in = paint_resize_stand_in(cr, cache, &g);
        }
        if !stand_in && !cache_covers(cache, &g, width, height) {
            let mut wait = false;
            if !cache.surface.is_null() && cache.stale && !layout_complete(buffer, text_view, &g, height) {
                let t = now();
                if cache.incomplete_since == 0 {
                    cache.incomplete_since = t;
                }
                wait = t - cache.incomplete_since < LAYOUT_WAIT_US;
            }
            if wait {
                glib::g_timeout_add_full(glib::G_PRIORITY_DEFAULT, SETTLE_MS, Some(redraw_later),
                                         gobject::g_object_ref(widget.cast()).cast(), Some(object_unref));
            } else {
                build_cache(buffer, text_view, cache, width, height, &g);
            }
        }
        if !stand_in && !cache.surface.is_null() {
            // Whole pixels: no blurry resampling
            let dy = cache.top - g.offset;
            let y = if dy >= 0.0 { (dy + 0.5) as c_int } else { -((-dy + 0.5) as c_int) };
            cairo::cairo_set_source_surface(cr, cache.surface, 0.0, y as f64);
            cairo::cairo_paint(cr);
        }
        // Slider: the view's visible range
        set_source_role(cr, PAL_SCROLLBAR, 0.35);
        cairo::cairo_rectangle(cr, 0.0, g.slider_top, width as f64, g.slider_height);
        cairo::cairo_fill(cr);

        cairo::cairo_save(cr);
        cairo::cairo_translate(cr, 0.0, -g.offset);
        draw_change_marks(cr, text_view, &g, height);
        cairo::cairo_restore(cr);
    }
    // Thin border on the viewer/editor side
    set_source_role(cr, PAL_BORDER, 1.0);
    cairo::cairo_rectangle(cr, 0.0, 0.0, 1.0, height as f64);
    cairo::cairo_fill(cr);
}

