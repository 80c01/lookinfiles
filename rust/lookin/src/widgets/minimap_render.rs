//! The render of a minimap (widgets/minimap.rs): a scaled drawing of
//! the text view as laid out on screen (wrapped lines, font sizes, line
//! backgrounds of code panels and quotes, embedded widgets and images), not
//! the raw lines of the buffer. As in VS Code, a long document keeps a
//! readable scale and the minimap scrolls with the view (minimap_geometry);
//! only the part around what is shown is drawn, into an offscreen render
//! kept between frames (MinimapCache).
//!
//! The order of the drawing calls matters: the tests compare renders.

use crate::core::app_types::App;
use crate::core::file_types::FileKind;
use crate::core::line_diff;
use crate::gtk_glue::{get_data_ptr, rust_data, set_rust_data};
use crate::preview::pdf_page::PdfPage;
use crate::preview::preview_state::{preview_state_kind, preview_state_raw};
use crate::theme::palette::{
    self, PAL_BG_VIEW, PAL_BORDER, PAL_FG, PAL_GUTTER_ADDED, PAL_GUTTER_DELETED, PAL_GUTTER_MODIFIED, PAL_RULE,
    PAL_SCROLLBAR,
};
use crate::widgets::diff_gutter;
use crate::widgets::minimap_geometry::{minimap_geometry_compute, minimap_geometry_compute_fixed, MinimapGeometry};
use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

pub use crate::core::app_types::MINIMAP_WIDTH;
/// MINIMAP_MAX_SCALE (minimap_geometry.rs)
const MINIMAP_MAX_SCALE: f64 = 0.25;
/// The surface a texture was made from (set by pdf_worker)
pub const MINIMAP_TEXTURE_SOURCE: &std::ffi::CStr = c"minimap-source";
/// The downscaled copy of a texture, kept on it
const THUMB_KEY: &str = "lookin-minimap-thumb";

/// Height of the offscreen render, in minimap heights: scrolling within it
/// only repaints, past it the render is rebuilt around the new position
const CACHE_SCREENS: i32 = 3;
/// A visibility change that may come from a height estimate is checked
/// again one frame later (minimap.rs)
pub const SETTLE_MS: u32 = 16;

/// Longest time the previous render stands in for a layout in progress
const LAYOUT_WAIT_US: i64 = 200 * 1000;
/// Pause in a resize after which the render is redrawn at the new size:
/// redrawing it at every frame of a panel drag took most of the frame
const RESIZE_SETTLE_US: i64 = 120 * 1000;
/// Lines drawn per step of the idle fill, and the time one fill call may take
const FILL_LINES: i32 = 32;
const FILL_BUDGET_US: i64 = 4000;

/// The state of a render (fields in cells: no borrow is held across a call
/// into GTK, which may come back here)
#[derive(Default)]
struct Inner {
    surface: RefCell<Option<cairo::ImageSurface>>,
    width: Cell<i32>,
    height: Cell<i32>,
    top: Cell<f64>,              // minimap content y of the surface's first row
    scale: Cell<f64>,            // scale it was drawn at
    stale: Cell<bool>,           // the text changed: redraw, but the old render may stand in
    incomplete_since: Cell<i64>, // monotonic time the new layout was first found incomplete
    // Drawing: the frame draws the lines shown, an idle fill the rest of
    // the render (fill_source), so a new text costs one screen in its frame
    view: RefCell<Option<gtk4::TextView>>, // held while the render is not complete
    sx: Cell<f64>,
    font_scale: Cell<f64>,
    detailed: Cell<bool>,   // text drawn run by run (else one bar per line)
    range_first: Cell<i32>, // buffer lines of the whole render
    range_last: Cell<i32>,
    done_first: Cell<i32>, // buffer lines drawn so far
    done_last: Cell<i32>,
    done_top: Cell<f64>, // their content y range
    done_bottom: Cell<f64>,
    fill_source: RefCell<Option<glib::SourceId>>,
    // Size or layout of the view changed (panel resize, wrapping): the
    // render is scaled to stand in until the geometry has not moved for
    // RESIZE_SETTLE_US, then redrawn once (resize_source)
    geometry_changed_at: Cell<i64>,
    resize_source: RefCell<Option<glib::SourceId>>,
}

/// Offscreen render of the part of the document around what the minimap
/// shows (the minimap scrolls over long documents); a handle: its clones
/// share the render
#[derive(Clone, Default)]
pub struct MinimapCache(Rc<Inner>);

/// What drawing lines needs of the render
struct Params {
    surface: cairo::ImageSurface,
    width: i32,
    height: i32,
    top: f64,
    scale: f64,
    sx: f64,
    font_scale: f64,
    detailed: bool,
}

impl Inner {
    fn params(&self) -> Option<Params> {
        Some(Params {
            surface: self.surface.borrow().clone()?,
            width: self.width.get(),
            height: self.height.get(),
            top: self.top.get(),
            scale: self.scale.get(),
            sx: self.sx.get(),
            font_scale: self.font_scale.get(),
            detailed: self.detailed.get(),
        })
    }

    fn has_surface(&self) -> bool {
        self.surface.borrow().is_some()
    }
}

fn set_source_role(cr: &cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = palette::rgb(role);
    cr.set_source_rgba(r, g, b, alpha);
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

fn now() -> i64 {
    glib::monotonic_time()
}

// --- Geometry --------------------------------------------------------------

/// A view of pages (PDF, slides): a fixed scale, the width of the minimap
fn is_paged_view(view: &gtk4::TextView) -> bool {
    let buffer = view.buffer();
    if !get_data_ptr(&buffer, c"minimap_paged").is_null() || buffer.tag_table().lookup("pdf_page_badge").is_some() {
        return true;
    }
    crate::gtk_glue::rust_data::<_, App>(view, "app").is_some_and(|app| {
        !preview_state_raw(*app) && matches!(preview_state_kind(*app), FileKind::Pdf | FileKind::Presentation)
    })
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

/// Colours applied at an iterator: text foreground and paragraph
/// background (highest-priority tag wins)
fn tag_colors(it: &gtk4::TextIter) -> (Option<gdk::RGBA>, Option<gdk::RGBA>) {
    let (mut fg, mut bg) = (None, None);
    for tag in it.tags() {
        // ascending priority
        if tag.property::<bool>("foreground-set") {
            if let Some(c) = tag.property::<Option<gdk::RGBA>>("foreground-rgba") {
                fg = Some(c);
            }
        }
        if tag.property::<bool>("paragraph-background-set") {
            if let Some(c) = tag.property::<Option<gdk::RGBA>>("paragraph-background-rgba") {
                bg = Some(c);
            }
        }
    }
    (fg, bg)
}

/// The surface pdf_worker put on a texture (MINIMAP_TEXTURE_SOURCE)
pub fn texture_source(tex: &gdk::Texture) -> Option<cairo::ImageSurface> {
    let ptr = get_data_ptr(tex, MINIMAP_TEXTURE_SOURCE);
    if ptr.is_null() {
        return None;
    }
    // SAFETY: pdf_worker sets this key to a cairo surface the texture holds
    // a reference to, until the texture goes (a new reference taken here)
    unsafe { cairo::ImageSurface::from_raw_none(ptr.cast()) }.ok()
}

/// A texture (PDF page) painted at the minimap scale. The downscaled copy
/// is kept on the texture so that redraws do not download it again; it is
/// made from the texture's MINIMAP_TEXTURE_SOURCE when there is one
/// (cheap), else from the whole texture.
fn draw_texture(cc: &cairo::Context, tex: &gdk::Texture, x: f64, y: f64, w: f64) -> bool {
    let tw = tex.width();
    let th = tex.height();
    if tw <= 0 || th <= 0 || w < 1.0 {
        return false;
    }
    let dw = ((w + 0.5) as i32).max(1);
    let scale = dw as f64 / tw as f64;
    let dh = ((th as f64 * scale + 0.5) as i32).max(1);
    let mut small = rust_data::<_, cairo::ImageSurface>(tex, THUMB_KEY);
    if small.as_ref().is_none_or(|s| s.width() != dw || s.height() != dh) {
        let mut src_scale = scale;
        let src = match texture_source(tex).filter(|s| s.width() > 0) {
            Some(src) => {
                src_scale = dw as f64 / src.width() as f64;
                src
            }
            None => {
                let Ok(mut full) = cairo::ImageSurface::create(cairo::Format::ARgb32, tw, th) else { return false };
                let stride = full.stride() as usize;
                if let Ok(mut data) = full.data() {
                    tex.download(&mut data, stride);
                } // marked dirty when the data is released
                full
            }
        };
        let Ok(thumb) = cairo::ImageSurface::create(cairo::Format::ARgb32, dw, dh) else { return false };
        if let Ok(sc) = cairo::Context::new(&thumb) {
            sc.scale(src_scale, src_scale);
            let _ = sc.set_source_surface(&src, 0.0, 0.0);
            // GOOD: a box filter when shrinking, far cheaper than BEST
            sc.source().set_filter(cairo::Filter::Good);
            let _ = sc.paint();
        }
        let thumb = Rc::new(thumb);
        set_rust_data(tex, THUMB_KEY, thumb.clone());
        small = Some(thumb);
    }
    let Some(small) = small else { return false };
    let _ = cc.save();
    let _ = cc.set_source_surface(&*small, x, y);
    cc.rectangle(x, y, dw as f64, dh as f64);
    let _ = cc.fill();
    let _ = cc.restore();
    true
}

/// Whether a character is white space (g_unichar_isspace())
fn is_space(c: char) -> bool {
    crate::glib::unichar_isspace(c as u32)
}

/// One run of text (same tags) of a display line; mm_width is the
/// render's width
#[allow(clippy::too_many_arguments)]
fn draw_run(
    cc: &cairo::Context,
    layout: &pango::Layout,
    view: &gtk4::TextView,
    rs: &gtk4::TextIter,
    re: &gtk4::TextIter,
    sx: f64,
    sy: f64,
    font_scale: f64,
    mm_width: i32,
) {
    let mut loc = view.iter_location(rs);

    let anchor = rs.child_anchor();
    let paintable = rs.paintable();
    if anchor.is_some() || paintable.is_some() {
        let (mut w, mut h) = (loc.width(), loc.height());
        if let Some(first) = anchor.as_ref().and_then(|a| a.widgets().into_iter().next()) {
            w = first.width();
            h = first.height();
        }
        // A PDF page: its picture (none yet: a block, as a table)
        let picture = paintable.as_ref().and_then(|p| match p.downcast_ref::<PdfPage>() {
            Some(page) => page.texture(),
            None => p.clone().downcast::<gdk::Texture>().ok(),
        });
        if let Some(tex) = picture.as_ref() {
            let tw = tex.width();
            let th = tex.height();
            if w <= 0 {
                w = tw;
            }
            if h <= 0 {
                h = th;
            }
            let max_w = if mm_width > 4 { (mm_width - 4) as f64 } else { w as f64 * sx };
            let tex_w = (w as f64 * sx).min(max_w);
            let tex_x = clamp(2.0 + loc.x() as f64 * sx, 2.0, (mm_width - 2) as f64 - tex_w);
            if draw_texture(cc, tex, tex_x, loc.y() as f64 * sy, tex_w) {
                return;
            }
        }
        set_source_role(cc, PAL_RULE, 1.0); // table / image block
        cc.rectangle(
            2.0 + loc.x() as f64 * sx,
            loc.y() as f64 * sy,
            (w as f64 * sx).max(1.0),
            (h as f64 * sy).max(1.0),
        );
        let _ = cc.fill();
        return;
    }

    let raw: String = rs.text(re).chars().map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).collect();
    let text = crate::glib::strip(raw.as_bytes()); // g_strstrip()
    if text.is_empty() {
        return;
    }
    let text = std::str::from_utf8(text).unwrap_or_default();
    let (fg, _) = tag_colors(rs);
    match fg {
        Some(fg) => cc.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.9),
        None => set_source_role(cc, PAL_FG, 0.75),
    }
    // Skip the leading spaces that were stripped: start where the text starts
    let mut first = *rs;
    while first < *re && is_space(first.char()) {
        first.forward_char();
    }
    loc = view.iter_location(&first);
    let px = loc.height() as f64 * font_scale;
    if px >= 2.5 {
        let mut fd = pango::FontDescription::from_string("Sans");
        fd.set_absolute_size(px * 0.8 * pango::SCALE as f64);
        layout.set_font_description(Some(&fd));
        layout.set_text(text);
        cc.move_to(2.0 + loc.x() as f64 * sx, loc.y() as f64 * sy + (loc.height() as f64 * sy - px) / 2.0);
        pangocairo::functions::show_layout(cc, layout);
    } else {
        // Too small for glyphs: one block per word, as in VS Code, on whole
        // pixel rows so that lines stay apart (a 2 px line: 1 px of ink)
        let end_loc = view.iter_location(re);
        let n = re.offset() - first.offset();
        let cw = if end_loc.y() == loc.y() && end_loc.x() > loc.x() && n > 0 {
            (end_loc.x() - loc.x()) as f64 / n as f64
        } else {
            loc.height() as f64 * 0.5
        };
        let line_h = loc.height() as f64 * sy;
        let h = ((line_h * 0.6) as i32).max(1);
        let y = (loc.y() as f64 * sy + (line_h - h as f64) / 2.0 + 0.5) as i32;
        let mut word: i32 = -1;
        let mut col: i32 = 0;
        let mut chars = text.chars();
        loop {
            let c = chars.next();
            let ink = c.is_some_and(|c| !is_space(c));
            if ink && word < 0 {
                word = col;
            } else if !ink && word >= 0 {
                cc.rectangle(
                    2.0 + (loc.x() as f64 + word as f64 * cw) * sx,
                    y as f64,
                    ((col - word) as f64 * cw * sx).max(1.0),
                    h as f64,
                );
                word = -1;
            }
            if c.is_none() {
                break;
            }
            col += 1;
        }
        let _ = cc.fill();
    }
}

// --- The render ------------------------------------------------------------

impl Inner {
    fn stop_fill(&self) {
        if let Some(id) = self.fill_source.take() {
            id.remove();
        }
        self.view.take();
    }
}

impl MinimapCache {
    /// Drop the render: its surface, its sources, the view it holds
    pub fn clear(&self) {
        let c = &*self.0;
        c.stop_fill();
        if let Some(id) = c.resize_source.take() {
            id.remove();
        }
        c.surface.take();
        c.width.set(0);
        c.height.set(0);
        c.top.set(0.0);
        c.scale.set(0.0);
        c.stale.set(false);
        c.incomplete_since.set(0);
        c.sx.set(0.0);
        c.font_scale.set(0.0);
        c.detailed.set(false);
        c.range_first.set(0);
        c.range_last.set(0);
        c.done_first.set(0);
        c.done_last.set(0);
        c.done_top.set(0.0);
        c.done_bottom.set(0.0);
        c.geometry_changed_at.set(0);
    }

    /// The text changed: the render is redrawn on the next draw, but stays
    /// available to stand in while the new layout is incomplete
    pub fn mark_stale(&self) {
        self.0.stop_fill();
        self.0.stale.set(true);
    }
}

impl Inner {
    /// Does the render cover what the minimap shows now (drawn lines only)?
    fn covers(&self, g: &MinimapGeometry, width: i32, height: i32) -> bool {
        let height = height as f64;
        self.has_surface()
            && !self.stale.get()
            && self.width.get() == width
            && self.scale.get() == g.scale
            && g.offset >= self.top.get() - 0.5
            && g.offset + height <= self.top.get() + self.height.get() as f64 + 0.5
            && g.offset >= self.done_top.get() - 0.5
            && g.offset + height <= self.done_bottom.get() + 0.5
    }
}

/// Whether a line is hidden on purpose (folded Org heading): its zero
/// height is final
fn line_invisible(it: &gtk4::TextIter) -> bool {
    let mut hidden = false;
    for tag in it.tags() {
        if tag.property::<bool>("invisible-set") {
            hidden = tag.property::<bool>("invisible");
        }
    }
    hidden
}

/// The start of line (the end of the buffer past its last line)
fn iter_at_line(buffer: &gtk4::TextBuffer, line: i32) -> gtk4::TextIter {
    buffer.iter_at_line(line).unwrap_or_else(|| buffer.end_iter())
}

fn line_at_y(view: &gtk4::TextView, y: i32) -> i32 {
    view.line_at_y(y).0.line()
}

/// Whether GtkTextView has laid out every line the minimap would draw for
/// g. After new text is set it measures the lines in the background: a
/// line not measured yet has no height, so it and every line after it would
/// be drawn piled at one spot, and the minimap would flash a cut-off
/// document.
fn layout_complete(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, g: &MinimapGeometry, height: i32) -> bool {
    let sy = g.scale;
    let top = (g.offset - height as f64 * (CACHE_SCREENS - 1) as f64 / 2.0).max(0.0);
    let bottom = g.offset + height as f64 * (CACHE_SCREENS + 1) as f64 / 2.0;
    let lines = buffer.line_count();
    for i in line_at_y(view, (top / sy) as i32)..lines {
        let it = iter_at_line(buffer, i);
        let (ly, lh) = view.line_yrange(&it);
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
fn draw_line(
    cc: &cairo::Context,
    layout: &pango::Layout,
    buffer: &gtk4::TextBuffer,
    view: &gtk4::TextView,
    c: &Params,
    i: i32,
) {
    let (sx, sy, font_scale) = (c.sx, c.scale, c.font_scale);
    let width = c.width as f64;
    let ls = iter_at_line(buffer, i);
    let (ly, lh) = view.line_yrange(&ls);
    // A hidden line (folded, invisible text) draws nothing; walking its
    // display lines would also trip GTK, which skips a line of height 0
    // and then checks the iter against the next line's layout
    if lh <= 0 || (ly + lh) as f64 * sy < c.top || ly as f64 * sy > c.top + c.height as f64 {
        return;
    }
    if let (_, Some(bg)) = tag_colors(&ls) {
        cc.set_source_rgba(bg.red() as f64, bg.green() as f64, bg.blue() as f64, bg.alpha() as f64);
        cc.rectangle(0.0, ly as f64 * sy, width, (lh as f64 * sy).max(1.0));
        let _ = cc.fill();
    }
    let mut lend = ls;
    if !lend.ends_line() {
        lend.forward_to_line_end();
    }
    if !c.detailed {
        let len = lend.line_offset();
        if len > 0 {
            set_source_role(cc, PAL_FG, 0.6);
            cc.rectangle(
                2.0,
                (ly as f64 * sy + 0.5) as i32 as f64,
                (len as f64 * 7.0 * sx).min(width - 2.0),
                ((lh as f64 * sy * 0.5) as i32).max(1) as f64,
            );
            let _ = cc.fill();
        }
        return;
    }
    // Each display (wrapped) line, run by run
    let mut ds = ls;
    loop {
        let mut de = ds;
        view.forward_display_line_end(&mut de);
        if de > lend || de.line() != i {
            de = lend;
        }
        let mut rs = ds;
        while rs < de {
            let mut re = rs;
            if rs.child_anchor().is_some() || rs.paintable().is_some() {
                re.forward_char();
            } else {
                re.forward_to_tag_toggle(None::<&gtk4::TextTag>);
                // stop before an embedded object so it is drawn as a block
                let mut scan = rs;
                while scan < re && scan < de {
                    if scan.char() == '\u{FFFC}' && scan != rs {
                        re = scan;
                        break;
                    }
                    scan.forward_char();
                }
            }
            if re > de {
                re = de;
            }
            if re == rs {
                break;
            }
            draw_run(cc, layout, view, &rs, &re, sx, sy, font_scale, c.width);
            rs = re;
        }
        let mut next = ds;
        if !view.forward_display_line(&mut next) || next.line() != i || next <= ds {
            break;
        }
        ds = next;
    }
}

impl Params {
    /// Draw buffer lines first..last into the render
    fn draw_lines(&self, buffer: &gtk4::TextBuffer, view: &gtk4::TextView, first: i32, last: i32) {
        if first > last {
            return;
        }
        // GtkSourceView colours only what has been shown: colour the drawn lines
        #[cfg(have_gsv)]
        if let Some(sb) = buffer.downcast_ref::<sourceview5::Buffer>().filter(|_| self.detailed) {
            use sourceview5::prelude::*;
            let hs = iter_at_line(buffer, first);
            let mut he = iter_at_line(buffer, last);
            if !he.ends_line() {
                he.forward_to_line_end();
            }
            sb.ensure_highlight(&hs, &he);
        }
        let Ok(cc) = cairo::Context::new(&self.surface) else { return };
        cc.translate(0.0, -self.top);
        let layout = pangocairo::functions::create_layout(&cc);
        for i in first..=last {
            draw_line(&cc, &layout, buffer, view, self, i);
        }
    }
}

/// Content y of the top of line i, or of its bottom
fn line_edge(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, sy: f64, i: i32, bottom: bool) -> f64 {
    let it = iter_at_line(buffer, i);
    let (ly, lh) = view.line_yrange(&it);
    (if bottom { ly + lh } else { ly }) as f64 * sy
}

impl Inner {
    /// Idle: draw the rest of the render, below the lines shown then above, a
    /// few milliseconds at a time (input and frames go first)
    fn on_fill_idle(&self) -> glib::ControlFlow {
        let view = self.view.borrow().clone();
        let (Some(view), Some(p)) = (view, self.params()) else {
            self.fill_source.take(); // the source ends with this run
            self.view.take();
            return glib::ControlFlow::Break;
        };
        let buffer = view.buffer();
        let lines = buffer.line_count();
        self.range_last.set(self.range_last.get().min(lines - 1));
        let deadline = now() + FILL_BUDGET_US;
        while now() < deadline {
            if self.done_last.get() < self.range_last.get() {
                let to = (self.done_last.get() + FILL_LINES).min(self.range_last.get());
                p.draw_lines(&buffer, &view, self.done_last.get() + 1, to);
                self.done_last.set(to);
                self.done_bottom.set(line_edge(&buffer, &view, p.scale, to, true));
            } else if self.done_first.get() > self.range_first.get() {
                let from = (self.done_first.get() - FILL_LINES).max(self.range_first.get());
                p.draw_lines(&buffer, &view, from, self.done_first.get() - 1);
                self.done_first.set(from);
                self.done_top.set(line_edge(&buffer, &view, p.scale, from, false));
            } else {
                break;
            }
        }
        if self.done_last.get() < self.range_last.get() || self.done_first.get() > self.range_first.get() {
            return glib::ControlFlow::Continue;
        }
        self.fill_source.take(); // the source ends with this run
        self.view.take();
        glib::ControlFlow::Break
    }
}

/// Make the offscreen render of the document lines around the minimap's
/// position (cached): the lines shown now, the others by the idle fill
fn build_cache(
    buffer: &gtk4::TextBuffer,
    view: &gtk4::TextView,
    cache: &MinimapCache,
    width: i32,
    height: i32,
    g: &MinimapGeometry,
) {
    cache.clear();
    let c = &*cache.0;
    let view_w = view.width();
    if width <= 0 || height <= 0 || g.scale <= 0.0 || view_w <= 0 {
        return;
    }
    let sy = g.scale;
    let want = g.content.min(height as f64 * CACHE_SCREENS as f64);
    let mut ch = want as i32 + if ((want as i32) as f64) < want { 1 } else { 0 };
    ch = ch.max(height);
    let Ok(surface) = cairo::ImageSurface::create(cairo::Format::ARgb32, width, ch) else { return };
    // Background identical to the preview pane
    if let Ok(cc) = cairo::Context::new(&surface) {
        set_source_role(&cc, PAL_BG_VIEW, 1.0);
        let _ = cc.paint();
    }
    c.surface.replace(Some(surface));
    c.width.set(width);
    c.height.set(ch);
    c.scale.set(sy);
    // Centered on the shown part, within the content
    let top = if g.content <= ch as f64 {
        0.0
    } else {
        clamp(g.offset - (ch - height) as f64 / 2.0, 0.0, g.content - ch as f64) as i32 as f64
    };
    c.top.set(top);
    let sx = (width - 4) as f64 / view_w as f64;
    c.sx.set(sx);
    c.font_scale.set(sx.min(sy));

    // Buffer lines of the whole render, and of the part shown
    let range_first = line_at_y(view, (top / sy) as i32);
    let range_last = line_at_y(view, ((top + ch as f64) / sy) as i32);
    c.range_first.set(range_first);
    c.range_last.set(range_last);
    c.detailed.set(range_last - range_first <= 5000); // very dense: one bar per line
    let shown_first = clamp(line_at_y(view, (g.offset.max(top) / sy) as i32), range_first, range_last);
    let shown_last =
        clamp(line_at_y(view, ((g.offset + height as f64).min(top + ch as f64) / sy) as i32), shown_first, range_last);
    if let Some(p) = c.params() {
        p.draw_lines(buffer, view, shown_first, shown_last);
    }
    c.done_first.set(shown_first);
    c.done_last.set(shown_last);
    c.done_top.set(line_edge(buffer, view, sy, shown_first, false));
    c.done_bottom.set(line_edge(buffer, view, sy, shown_last, true));
    if shown_first > range_first || shown_last < range_last {
        c.view.replace(Some(view.clone()));
        let weak: Weak<Inner> = Rc::downgrade(&cache.0);
        let id = glib::idle_add_local_full(glib::Priority::LOW, move || match weak.upgrade() {
            Some(c) => c.on_fill_idle(),
            None => glib::ControlFlow::Break,
        });
        c.fill_source.replace(Some(id));
    }
}

// --- Change marks, resizes, the frame ---------------------------------------

/// Git change marks (diff_gutter) as a bar along the left edge, like VS
/// Code: runs of added / modified lines in one rectangle, deletions as a
/// red tick
fn draw_change_marks(cr: &cairo::Context, view: &gtk4::TextView, g: &MinimapGeometry, height: i32) {
    let sy = g.scale;
    let shown_end = g.offset + height as f64;
    let marks = diff_gutter::marks(view);
    if marks.is_empty() || sy <= 0.0 {
        return;
    }
    let buffer = view.buffer();
    let n = marks.len().min(buffer.line_count().max(0) as usize);
    const X: f64 = 1.0;
    const W: f64 = 3.0;
    const CHANGE: u8 = line_diff::ADDED | line_diff::MODIFIED;
    const DELETED: u8 = line_diff::DELETED_ABOVE | line_diff::DELETED_BELOW;
    let mut i = 0usize;
    while i < n {
        let kind = marks[i] & CHANGE;
        if marks[i] & DELETED != 0 {
            let it = iter_at_line(&buffer, i as i32);
            let (ly, lh) = view.line_yrange(&it);
            let dy = (if marks[i] & line_diff::DELETED_ABOVE != 0 { ly } else { ly + lh }) as f64 * sy;
            if dy >= g.offset - 2.0 && dy <= shown_end + 2.0 {
                set_source_role(cr, PAL_GUTTER_DELETED, 1.0);
                cr.rectangle(X, (dy - 1.0).min(g.content - 2.0), W, 2.0);
                let _ = cr.fill();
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
        let it = iter_at_line(&buffer, i as i32);
        let (mut ly, mut lh) = view.line_yrange(&it);
        let y0 = ly as f64 * sy;
        if j != i {
            let it = iter_at_line(&buffer, j as i32);
            (ly, lh) = view.line_yrange(&it);
        }
        let y1 = (ly + lh) as f64 * sy;
        i = j + 1;
        if y1 < g.offset || y0 > shown_end {
            continue;
        }
        set_source_role(cr, if kind & line_diff::ADDED != 0 { PAL_GUTTER_ADDED } else { PAL_GUTTER_MODIFIED }, 1.0);
        cr.rectangle(X, y0, W, (y1 - y0).max(2.0));
        let _ = cr.fill();
    }
}

/// Check again when the geometry has not moved for RESIZE_SETTLE_US
fn schedule_resize_check(widget: &gtk4::Widget, cache: &Rc<Inner>) {
    let waited = now() - cache.geometry_changed_at.get();
    let ms = ((RESIZE_SETTLE_US - waited).max(0) / 1000) as u64 + 1;
    let (widget, weak) = (widget.clone(), Rc::downgrade(cache));
    let id = glib::timeout_add_local_full(Duration::from_millis(ms), glib::Priority::DEFAULT, move || {
        if let Some(cache) = weak.upgrade() {
            on_resize_settled(&widget, &cache);
        }
        glib::ControlFlow::Break
    });
    cache.resize_source.replace(Some(id));
}

fn on_resize_settled(widget: &gtk4::Widget, cache: &Rc<Inner>) {
    cache.resize_source.take(); // the source ends with this run
    if now() - cache.geometry_changed_at.get() < RESIZE_SETTLE_US {
        schedule_resize_check(widget, cache); // changed again meanwhile
        return;
    }
    // Lines may wrap differently at the new width: draw everything again
    cache.geometry_changed_at.set(0);
    cache.stop_fill();
    cache.stale.set(true);
    widget.queue_draw();
}

/// The view's size or layout changed: the render stands in (scaled to the
/// new content scale) while it keeps changing, and is drawn again once it
/// settles
pub fn cache_mark_resized(widget: &gtk4::Widget, cache: &MinimapCache) {
    let c = &cache.0;
    if !c.has_surface() {
        return;
    }
    c.stop_fill();
    c.geometry_changed_at.set(now());
    if c.resize_source.borrow().is_none() {
        schedule_resize_check(widget, c);
    }
}

/// While the view's geometry keeps changing, paint the existing render
/// scaled to the new content scale instead of drawing it again (a copy,
/// not text layout). False: draw the render now.
fn paint_resize_stand_in(cr: &cairo::Context, c: &Inner, g: &MinimapGeometry) -> bool {
    let Some(surface) = c.surface.borrow().clone() else { return false };
    if c.stale.get() || c.resize_source.borrow().is_none() || c.scale.get() <= 0.0 || g.scale <= 0.0 {
        return false;
    }
    let k = g.scale / c.scale.get();
    let _ = cr.save();
    cr.translate(0.0, c.top.get() * k - g.offset);
    cr.scale(1.0, k);
    let _ = cr.set_source_surface(&surface, 0.0, 0.0);
    cr.source().set_filter(cairo::Filter::Fast);
    let _ = cr.paint();
    let _ = cr.restore();
    true
}

/// Scaled drawing of text_view as displayed (wrapped lines, sizes,
/// backgrounds, tables, images) with the visible range; scrolls over long
/// documents, as in VS Code. The drawn part is cached in cache.
pub fn draw_content(
    widget: &gtk4::Widget,
    cr: &cairo::Context,
    width: i32,
    height: i32,
    text_view: Option<&gtk4::TextView>,
    cache: &MinimapCache,
) {
    let Some(text_view) = text_view else { return };
    if width <= 0 || height <= 0 {
        return;
    }
    let buffer = text_view.buffer();
    let c = &*cache.0;
    let (ok, g) = geometry(widget, text_view);
    if ok {
        // Rebuilt on resize, rescale, or when scrolled out of the render.
        // While GtkTextView is still laying out changed text, the previous
        // render stands in (at most LAYOUT_WAIT_US), checked again next frame.
        let mut stand_in = false;
        if !c.covers(&g, width, height) {
            stand_in = paint_resize_stand_in(cr, c, &g);
        }
        if !stand_in && !c.covers(&g, width, height) {
            let mut wait = false;
            if c.has_surface() && c.stale.get() && !layout_complete(&buffer, text_view, &g, height) {
                let t = now();
                if c.incomplete_since.get() == 0 {
                    c.incomplete_since.set(t);
                }
                wait = t - c.incomplete_since.get() < LAYOUT_WAIT_US;
            }
            if wait {
                let widget = widget.clone();
                glib::timeout_add_local_full(
                    Duration::from_millis(SETTLE_MS as u64),
                    glib::Priority::DEFAULT,
                    move || {
                        widget.queue_draw();
                        glib::ControlFlow::Break
                    },
                );
            } else {
                build_cache(&buffer, text_view, cache, width, height, &g);
            }
        }
        let surface = c.surface.borrow().clone();
        if let (false, Some(surface)) = (stand_in, surface) {
            // Whole pixels: no blurry resampling
            let dy = c.top.get() - g.offset;
            let y = if dy >= 0.0 { (dy + 0.5) as i32 } else { -((-dy + 0.5) as i32) };
            let _ = cr.set_source_surface(&surface, 0.0, y as f64);
            let _ = cr.paint();
        }
        // Slider: the view's visible range
        set_source_role(cr, PAL_SCROLLBAR, 0.35);
        cr.rectangle(0.0, g.slider_top, width as f64, g.slider_height);
        let _ = cr.fill();

        let _ = cr.save();
        cr.translate(0.0, -g.offset);
        draw_change_marks(cr, text_view, &g, height);
        let _ = cr.restore();
    }
    // Thin border on the viewer/editor side
    set_source_role(cr, PAL_BORDER, 1.0);
    cr.rectangle(0.0, 0.0, 1.0, height as f64);
    let _ = cr.fill();
}
