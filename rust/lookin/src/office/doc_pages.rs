//! Word processing documents (.docx, .doc, .odt) drawn page by page like
//! the print layout of Word or Writer (office/doc_pages.rs): the model
//! of doc_writer laid out with Pango on pages of the document's size and
//! margins, the header and footer on every page, paragraphs split across
//! pages line by line, table rows kept whole, pictures inline.

#![forbid(unsafe_code)]

use super::doc_writer::{
    doc_writer_page, DocBlock, DocCell, DocModel, DocPageSetup, DocParagraph, DocRow, DocRun, DocSeg, DocTable,
};
use crate::core::jpeg_size::jpeg_too_large;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::Align;
use crate::preview::preview_doc::OwnedDoc;
use crate::preview::preview_doc::PreviewStyle;
use gtk4::cairo;
use gtk4::gdk_pixbuf;
use gtk4::pango;
use gtk4::prelude::*;

const PX_PER_PT: f64 = 1.6; // pixels of a page per point at zoom 1 (A4: 952 px wide)
const PIXEL_BUDGET: f64 = (48u32 << 20) as f64; // pixels of all the pages drawn
/// The largest text of Word, in points: a damaged file can ask for more
const MAX_SIZE_PT: f64 = 1638.0;
const DEFAULT_FAMILY: &str = "serif";
const TAB_STEP_PT: f64 = 36.0; // default tab stops: 1.27 cm
const CELL_PAD_X_PT: f64 = 5.4; // cell margins of Word: 0.19 cm
const CELL_PAD_Y_PT: f64 = 1.5;
const RULE_PT: f64 = 0.5; // table borders
const STORY_GAP_PT: f64 = 6.0; // between the header (footer) and the body
const MAX_COLUMNS: u32 = 64;
const MIN_COLUMN_PT: f64 = 18.0;
const MAX_DRAWN: f64 = 20.0; // DOC_PAGES_MAX_DRAWN
const IMAGE_ZOOM_MAX: f64 = 3.0; // PREVIEW_DOC_IMAGE_ZOOM_MAX

const INK: u32 = 0x000000; // automatic text colour on paper
const LINK_COLOR: u32 = 0x0563C1; // Word's hyperlink colour
const MISSING_COLOR: u32 = 0x808080; // name of a picture that cannot be shown
const COLOR_NONE: u32 = 0xFFFF_FFFF; // DOC_COLOR_NONE

const PANGO_SCALE: f64 = pango::SCALE as f64;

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
fn lround(v: f64) -> i32 {
    v.round() as i64 as i32
}

// ---- Pages ----
//
// cairo latches its errors in the context: the results of its calls are
// not checked.

struct Pager<'a> {
    ctx: pango::Context,
    scale: f64, // pixels per point
    page_w: i32,
    page_h: i32,
    left: f64, // body column, pixels
    width: f64,
    top: f64, // body, pixels from the top edge
    bottom: f64,
    header_y: f64, // top of the header
    footer_y: f64, // bottom of the footer
    header_h: f64,
    footer_h: f64,
    header: Option<&'a DocModel>,
    footer: Option<&'a DocModel>,
    default_font: Option<Vec<u8>>,
    default_size: f64,
    max_drawn: u32,
    surfaces: Vec<cairo::ImageSurface>, // the pages drawn
    cr: Option<cairo::Context>,         // the page being drawn, None when not drawn
    n_pages: u32,
    y: f64,           // top of the next line
    page_empty: bool, // nothing placed on the page yet
}

fn set_color(cr: &cairo::Context, rgb: u32) {
    cr.set_source_rgb(
        ((rgb >> 16) & 0xFF) as f64 / 255.0,
        ((rgb >> 8) & 0xFF) as f64 / 255.0,
        (rgb & 0xFF) as f64 / 255.0,
    );
}

// ---- Pictures ----

/// An encoded picture decoded at the size it is drawn (premultiplied
/// ARGB): width_px wide (0: its own width at 96 dpi), at most max_px
fn picture_surface(data: &gtk4::glib::Bytes, width_px: f64, max_px: f64, scale: f64) -> Option<cairo::ImageSurface> {
    if jpeg_too_large(data) {
        return None;
    }
    let max_px = cmax(max_px, 1.0);
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.connect_size_prepared(move |loader, w, h| {
        let mut nw = if width_px > 0.0 { width_px } else { w as f64 * 0.75 * scale };
        nw = cmin(nw, max_px);
        let nh = if w > 0 { nw * h as f64 / w as f64 } else { h as f64 };
        let iw = lround(nw).max(1);
        let ih = lround(nh).max(1);
        if iw != w || ih != h {
            loader.set_size(iw, ih);
        }
    });
    let ok = loader.write(data).is_ok();
    let ok = loader.close().is_ok() && ok;
    let pix = if ok { loader.pixbuf()? } else { return None };
    let (w, h) = (pix.width(), pix.height());
    let n = pix.n_channels() as usize;
    let stride = pix.rowstride() as usize;
    let alpha = pix.has_alpha();
    let src = pix.read_pixel_bytes();
    // Over cairo's limits (a thin picture drawn wide: taller than 32767
    // pixels): its name is shown instead
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    let dstride = surface.stride() as usize;
    {
        let mut dst = surface.data().ok()?;
        for y in 0..h.max(0) as usize {
            for x in 0..w.max(0) as usize {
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
    Some(surface)
}

/// The pictures of a layout: the byte index of each U+FFFC standing for
/// one (a shape attribute keeps its room), and the picture
type Pictures = Vec<(i32, cairo::ImageSurface)>;

// ---- Paragraphs ----

fn add_attr(list: &pango::AttrList, attr: impl Into<pango::Attribute>, start: usize, end: usize) {
    let mut attr: pango::Attribute = attr.into();
    attr.set_start_index(start as u32);
    attr.set_end_index(end as u32);
    list.insert(attr);
}

fn color_attr(rgb: u32, background: bool) -> pango::AttrColor {
    let r = (((rgb >> 16) & 0xFF) * 257) as u16;
    let g = (((rgb >> 8) & 0xFF) * 257) as u16;
    let b = ((rgb & 0xFF) * 257) as u16;
    if background {
        pango::AttrColor::new_background(r, g, b)
    } else {
        pango::AttrColor::new_foreground(r, g, b)
    }
}

fn non_empty(s: Option<&[u8]>) -> Option<&[u8]> {
    s.filter(|s| !s.is_empty())
}

impl Pager<'_> {
    fn font_of(&self, family: Option<&[u8]>, size_pt: f64) -> pango::FontDescription {
        let mut fd = pango::FontDescription::new();
        let f = non_empty(family).or(non_empty(self.default_font.as_deref())).unwrap_or(DEFAULT_FAMILY.as_bytes());
        fd.set_family(&String::from_utf8_lossy(glib::until_nul(f)));
        fd.set_absolute_size(cmax(size_pt.min(MAX_SIZE_PT) * self.scale, 1.0) * PANGO_SCALE);
        fd
    }

    /// A run of text with its attributes (color: the run's own, else this)
    fn add_run(&self, text: &mut Vec<u8>, attrs: &pango::AttrList, s: &[u8], r: &DocRun) {
        let start = text.len();
        text.extend_from_slice(s);
        let end = text.len();
        if end == start {
            return;
        }
        let mut size = if r.size > 0.0 { r.size } else { self.default_size }.min(MAX_SIZE_PT);
        if r.vert != 0 {
            let rise = size * if r.vert > 0 { 0.33 } else { -0.12 } * self.scale * PANGO_SCALE;
            add_attr(attrs, pango::AttrInt::new_rise(rise as i32), start, end);
            size *= 0.65;
        }
        let mut fd = self.font_of(r.font.as_deref(), size);
        fd.set_weight(if r.bold { pango::Weight::Bold } else { pango::Weight::Normal });
        fd.set_style(if r.italic { pango::Style::Italic } else { pango::Style::Normal });
        add_attr(attrs, pango::AttrFontDesc::new(&fd), start, end);
        if r.underline || r.link {
            add_attr(attrs, pango::AttrInt::new_underline(pango::Underline::Single), start, end);
        }
        if r.strike {
            add_attr(attrs, pango::AttrInt::new_strikethrough(true), start, end);
        }
        let color = if r.color != COLOR_NONE {
            r.color
        } else if r.link {
            LINK_COLOR
        } else {
            INK
        };
        add_attr(attrs, color_attr(color, false), start, end);
        if r.highlight != COLOR_NONE {
            add_attr(attrs, color_attr(r.highlight, true), start, end);
        }
    }

    fn add_picture(
        &self,
        text: &mut Vec<u8>,
        attrs: &pango::AttrList,
        pictures: &mut Pictures,
        s: &DocSeg,
        max_px: f64,
    ) {
        let pic =
            s.image.as_ref().and_then(|image| picture_surface(image, s.image_width * self.scale, max_px, self.scale));
        let Some(pic) = pic else {
            let label = [&b"["[..], &s.image_name, b"]"].concat();
            let mut run = s.run.clone();
            run.color = MISSING_COLOR;
            self.add_run(text, attrs, &label, &run);
            return;
        };
        let w = pic.width() as f64;
        let h = pic.height() as f64;
        let rect =
            pango::Rectangle::new(0, -((h * PANGO_SCALE) as i32), (w * PANGO_SCALE) as i32, (h * PANGO_SCALE) as i32);
        let start = text.len();
        text.extend_from_slice("\u{FFFC}".as_bytes());
        add_attr(attrs, pango::AttrShape::new(&rect, &rect), start, text.len());
        pictures.push((start as i32, pic));
    }

    /// A paragraph laid out in a column width_px wide, where the layout's left
    /// edge is in the column, and its pictures
    fn paragraph_layout(
        &self,
        p: &DocParagraph,
        width_px: f64,
        wrap: pango::WrapMode,
        unwrapped: bool,
    ) -> (pango::Layout, f64, Pictures) {
        let pp = &p.layout;
        let left = cmax(pp.left, 0.0) * self.scale;
        let right = cmax(pp.right, 0.0) * self.scale;
        let first = cmax(pp.first, -cmax(pp.left, 0.0)) * self.scale;
        let avail = cmax(width_px - left - right, 8.0);
        let x_off = if first < 0.0 { left + first } else { left };
        let layout_w = if first < 0.0 { avail - first } else { avail };

        let mut text = Vec::new();
        let attrs = pango::AttrList::new();
        let mut pictures = Pictures::new();
        for s in &p.segs {
            match s.text.as_deref() {
                Some(t) => self.add_run(&mut text, &attrs, t, &s.run),
                None => self.add_picture(&mut text, &attrs, &mut pictures, s, avail),
            }
        }
        let layout = pango::Layout::new(&self.ctx);
        layout.set_font_description(Some(&self.font_of(None, self.default_size)));
        // (the model's text is valid UTF-8: doc_writer made it so)
        layout.set_text(&String::from_utf8_lossy(&text));
        layout.set_attributes(Some(&attrs));
        let mut tabs = pango::TabArray::new(1, false);
        tabs.set_tab(0, pango::TabAlign::Left, (TAB_STEP_PT * self.scale * PANGO_SCALE) as i32);
        layout.set_tabs(Some(&tabs));
        if !unwrapped {
            layout.set_width((layout_w * PANGO_SCALE) as i32);
            layout.set_wrap(wrap);
            layout.set_indent((first * PANGO_SCALE) as i32);
            let align = match pp.align {
                Align::Center => pango::Alignment::Center,
                Align::Right => pango::Alignment::Right,
                _ => pango::Alignment::Left,
            };
            layout.set_alignment(align);
            layout.set_justify(pp.align == Align::Justify);
        }
        (layout, x_off, pictures)
    }
}

/// Origin of the iterator's line, its baseline and height, in the layout
fn line_metrics(it: &mut pango::LayoutIter) -> (f64, f64, f64) {
    let (_, logical) = it.line_extents();
    let own = it.line_readonly().map_or(logical, |l| l.extents().1);
    let origin = (logical.x() - own.x()) as f64 / PANGO_SCALE;
    // (both wrap in Pango when a paragraph is very high: not their difference)
    let baseline = it.baseline().wrapping_sub(logical.y()) as f64 / PANGO_SCALE;
    (origin, baseline, logical.height() as f64 / PANGO_SCALE)
}

/// The line of the iterator drawn with its top at y, and its pictures
fn draw_line(cr: &cairo::Context, it: &mut pango::LayoutIter, pictures: &Pictures, x: f64, y: f64, baseline: f64) {
    let Some(line) = it.line_readonly() else { return };
    cr.move_to(x, y + baseline);
    pangocairo::functions::show_layout_line(cr, &line);
    if pictures.is_empty() {
        return;
    }
    // The pictures where their glyphs are: the runs in visual order, each
    // glyph as wide as its geometry (as Pango draws shapes)
    let mut x_off = 0;
    for run in line.runs() {
        let offset = run.item().offset();
        let glyphs = run.glyph_string();
        let mut gx = x_off;
        for (info, &cluster) in glyphs.glyph_info().iter().zip(glyphs.log_clusters()) {
            if let Some((_, pic)) = pictures.iter().find(|(at, _)| *at == offset + cluster) {
                let (pw, ph) = (pic.width() as f64, pic.height() as f64);
                if pw > 0.0 && ph > 0.0 {
                    let _ = cr.save();
                    cr.translate(x + gx as f64 / PANGO_SCALE, y + baseline - ph);
                    let _ = cr.set_source_surface(pic, 0.0, 0.0);
                    let _ = cr.paint();
                    let _ = cr.restore();
                }
            }
            gx += info.geometry().width();
        }
        x_off += glyphs.width();
    }
}

impl Pager<'_> {
    /// A paragraph in a box (no page breaks): its height, drawn when cr is set
    fn paragraph_box(
        &self,
        cr: Option<&cairo::Context>,
        p: &DocParagraph,
        x: f64,
        mut y: f64,
        width: f64,
        first_in_box: bool,
    ) -> f64 {
        let top = y;
        if !first_in_box {
            y += cmax(p.layout.before, 0.0) * self.scale;
        }
        let (layout, x_off, pictures) = self.paragraph_layout(p, width, pango::WrapMode::WordChar, false);
        let mut it = layout.iter();
        loop {
            let (origin, baseline, h) = line_metrics(&mut it);
            if let Some(cr) = cr {
                draw_line(cr, &mut it, &pictures, x + x_off + origin, y, baseline);
            }
            y += h;
            if !it.next_line() {
                break;
            }
        }
        y += cmax(p.layout.after, 0.0) * self.scale;
        y - top
    }

    fn paragraphs_box(
        &self,
        cr: Option<&cairo::Context>,
        paras: &[DocParagraph],
        x: f64,
        mut y: f64,
        width: f64,
    ) -> f64 {
        let top = y;
        for (i, p) in paras.iter().enumerate() {
            y += self.paragraph_box(cr, p, x, y, width, i == 0);
        }
        y - top
    }
}

// ---- Tables ----

struct Grid {
    ncols: u32,
    widths: Vec<f64>, // pixels, cell margins included
}

fn cells(r: &DocRow) -> &[DocCell] {
    &r.cells
}

fn row_columns(r: &DocRow) -> u32 {
    cells(r).iter().map(|c| c.span.max(1)).sum()
}

impl Pager<'_> {
    /// Width of a cell's text laid out without wrapping (natural) and at its
    /// longest word (min)
    fn cell_widths(&self, c: &DocCell) -> (f64, f64) {
        let (mut min_w, mut max_w) = (0.0, 0.0);
        for p in &c.paras {
            let indents = (cmax(p.layout.left, 0.0) + cmax(p.layout.right, 0.0)) * self.scale;
            let (natural, _, _) = self.paragraph_layout(p, 1e6, pango::WrapMode::Word, true);
            max_w = cmax(max_w, natural.extents().1.width() as f64 / PANGO_SCALE + indents);
            let (narrow, _, _) = self.paragraph_layout(p, 1.0, pango::WrapMode::Word, false);
            min_w = cmax(min_w, narrow.extents().1.width() as f64 / PANGO_SCALE + indents);
        }
        (min_w, max_w)
    }

    /// Column widths filling the body column: each column between the width
    /// of its longest word and that of its text unwrapped
    fn table_grid(&self, t: &DocTable, avail: f64) -> Grid {
        let rows = &t.rows;
        let ncols = rows.iter().map(row_columns).max().unwrap_or(0).min(MAX_COLUMNS);
        if ncols == 0 {
            return Grid { ncols: 0, widths: Vec::new() };
        }
        let n = ncols as usize;
        let pad = 2.0 * CELL_PAD_X_PT * self.scale;
        let floor_w = MIN_COLUMN_PT * self.scale;
        let (mut lo, mut hi) = (vec![0.0; n], vec![0.0; n]);
        for row in rows {
            let mut col = 0;
            for cell in cells(row) {
                if col >= ncols {
                    break;
                }
                let span = cell.span.max(1);
                if span == 1 {
                    let (mn, mx) = self.cell_widths(cell);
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

    fn cell_rule(&self, cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
        set_color(cr, INK);
        cr.set_line_width(RULE_PT * self.scale);
        cr.rectangle(x, y, w, h);
        let _ = cr.stroke();
    }

    /// Height of a row, drawn at (x, y) when cr is set
    fn row_box(&self, cr: Option<&cairo::Context>, row: &DocRow, g: &Grid, x: f64, y: f64, height: f64) -> f64 {
        let pad_x = CELL_PAD_X_PT * self.scale;
        let pad_y = CELL_PAD_Y_PT * self.scale;
        let (mut tallest, mut cx) = (0.0, x);
        let mut col = 0;
        for cell in cells(row) {
            if col >= g.ncols {
                break;
            }
            let span = cell.span.max(1).min(g.ncols - col);
            let w: f64 = g.widths[col as usize..(col + span) as usize].iter().sum();
            let h =
                self.paragraphs_box(cr, &cell.paras, cx + pad_x, y + pad_y, cmax(w - 2.0 * pad_x, 4.0)) + 2.0 * pad_y;
            tallest = cmax(tallest, h);
            if let Some(cr) = cr {
                self.cell_rule(cr, cx, y, w, height);
            }
            cx += w;
            col += span;
        }
        while let Some(cr) = cr.filter(|_| col < g.ncols) {
            // Cells missing at the end of the row: empty
            self.cell_rule(cr, cx, y, g.widths[col as usize], height);
            cx += g.widths[col as usize];
            col += 1;
        }
        cmax(tallest, self.default_size * self.scale)
    }

    fn row_draw(&self, cr: Option<&cairo::Context>, row: &DocRow, g: &Grid, x: f64, y: f64) -> f64 {
        let h = self.row_box(None, row, g, x, y, 0.0);
        if cr.is_some() {
            self.row_box(cr, row, g, x, y, h);
        }
        h
    }

    /// A table in a box (headers, footers): its height
    fn table_box(&self, cr: Option<&cairo::Context>, t: &DocTable, x: f64, mut y: f64, width: f64) -> f64 {
        let g = self.table_grid(t, width);
        let top = y;
        if g.ncols > 0 {
            for r in &t.rows {
                y += self.row_draw(cr, r, &g, x, y);
            }
        }
        y - top
    }

    /// Header or footer: its height, drawn when cr is set
    fn story_box(&self, cr: Option<&cairo::Context>, story: Option<&DocModel>, mut y: f64) -> f64 {
        let top = y;
        if let Some(story) = story {
            for (i, b) in story.blocks.iter().enumerate() {
                match b {
                    DocBlock::Paragraph(p) => y += self.paragraph_box(cr, p, self.left, y, self.width, i == 0),
                    DocBlock::Table(t) => y += self.table_box(cr, t, self.left, y, self.width),
                    DocBlock::PageBreak => {}
                }
            }
        }
        y - top
    }
}

// ---- Flow ----

impl<'a> Pager<'a> {
    fn finish_page(&mut self) {
        self.cr = None;
    }

    fn new_page(&mut self) {
        self.finish_page();
        self.n_pages += 1;
        if self.n_pages <= self.max_drawn {
            // (a page over cairo's limits is not drawn)
            let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, self.page_w, self.page_h).ok();
            let cr = surface.as_ref().and_then(|s| cairo::Context::new(s).ok());
            if let (Some(surface), Some(cr)) = (surface, cr) {
                self.surfaces.push(surface);
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let _ = cr.paint();
                if self.header_h > 0.0 {
                    self.story_box(Some(&cr), self.header, self.header_y);
                }
                if self.footer_h > 0.0 {
                    self.story_box(Some(&cr), self.footer, self.footer_y - self.footer_h);
                }
                self.cr = Some(cr);
            }
        }
        self.y = self.top;
        self.page_empty = true;
    }

    /// Room for h more pixels on the page, else a new page (unless the
    /// page is still empty: what does not fit on a page is cut)
    fn need(&mut self, h: f64) {
        if self.y + h > self.bottom + 0.5 && !self.page_empty {
            self.new_page();
        }
    }

    fn flow_paragraph(&mut self, p: &DocParagraph) {
        if !self.page_empty {
            self.y += cmax(p.layout.before, 0.0) * self.scale;
        }
        let (layout, x_off, pictures) = self.paragraph_layout(p, self.width, pango::WrapMode::WordChar, false);
        let mut it = layout.iter();
        loop {
            let (origin, baseline, h) = line_metrics(&mut it);
            self.need(h);
            if let Some(cr) = &self.cr {
                draw_line(cr, &mut it, &pictures, self.left + x_off + origin, self.y, baseline);
            }
            self.y += h;
            self.page_empty = false;
            if !it.next_line() {
                break;
            }
        }
        self.y += cmax(p.layout.after, 0.0) * self.scale;
    }

    fn flow_table(&mut self, t: &DocTable) {
        let g = self.table_grid(t, self.width);
        if g.ncols == 0 {
            return;
        }
        for row in &t.rows {
            let h = self.row_box(None, row, &g, self.left, self.y, 0.0);
            self.need(h);
            if let Some(cr) = &self.cr {
                self.row_box(Some(cr), row, &g, self.left, self.y, h);
            }
            self.y += h;
            self.page_empty = false;
        }
    }

    /// Lay out the body on pages, drawing the first max_drawn
    fn run(
        given: &DocPageSetup,
        header: Option<&'a DocModel>,
        body: &DocModel,
        footer: Option<&'a DocModel>,
        zoom: f64,
        max_drawn: u32,
    ) -> Pager<'a> {
        let mut setup = DocPageSetup { ..*given };
        setup.fix();
        let ctx = pangocairo::FontMap::default().create_context();
        if let Ok(mut fo) = cairo::FontOptions::new() {
            fo.set_antialias(cairo::Antialias::Gray);
            fo.set_hint_style(cairo::HintStyle::Slight);
            fo.set_hint_metrics(cairo::HintMetrics::Off);
            pangocairo::functions::context_set_font_options(&ctx, Some(&fo));
        }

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
            header: header.filter(|m| m.has_content()),
            footer: footer.filter(|m| m.has_content()),
            default_font: body.default_font.clone(),
            default_size: if body.default_size > 0.0 { body.default_size } else { 11.0 },
            max_drawn: 0,
            surfaces: Vec::new(),
            cr: None,
            n_pages: 0,
            y: 0.0,
            page_empty: false,
        };
        pg.header_h = if pg.header.is_none() { 0.0 } else { pg.story_box(None, pg.header, pg.header_y) };
        pg.footer_h = if pg.footer.is_none() { 0.0 } else { pg.story_box(None, pg.footer, 0.0) };
        let gap = STORY_GAP_PT * scale;
        pg.top = cmax(setup.top * scale, if pg.header_h > 0.0 { pg.header_y + pg.header_h + gap } else { 0.0 });
        pg.bottom = cmin(
            (setup.height - setup.bottom) * scale,
            if pg.footer_h > 0.0 { pg.footer_y - pg.footer_h - gap } else { page_h as f64 },
        );
        if pg.bottom - pg.top < page_h as f64 / 4.0 {
            // Header and footer leave no room: the margins only
            pg.top = setup.top * scale;
            pg.bottom = (setup.height - setup.bottom) * scale;
        }
        pg.max_drawn = max_drawn;

        pg.new_page();
        let mut placed = false;
        for b in &body.blocks {
            match b {
                DocBlock::Paragraph(p) => {
                    pg.flow_paragraph(p);
                    placed = true;
                }
                DocBlock::Table(t) => {
                    pg.flow_table(t);
                    placed = true;
                }
                DocBlock::PageBreak => {
                    if placed {
                        pg.new_page();
                    }
                }
            }
        }
        pg.finish_page();
        pg
    }
}

impl DocPageSetup {
    /// Pages the body fills (nothing drawn)
    pub fn page_count(&self, header: Option<&DocModel>, body: &DocModel, footer: Option<&DocModel>) -> u32 {
        Pager::run(self, header, body, footer, 1.0, 0).n_pages
    }
}

/// The preview: title, subtitle and page count, then the pages drawn at
/// zoom (0: 1), then the note
#[allow(clippy::too_many_arguments)]
pub fn doc_pages_preview(
    title: &[u8],
    subtitle: Option<&[u8]>,
    setup: &DocPageSetup,
    header: Option<&DocModel>,
    body: &DocModel,
    footer: Option<&DocModel>,
    note: Option<&[u8]>,
    zoom: f64,
) -> OwnedDoc {
    let mut out = OwnedDoc::new();
    {
        let mut doc = out.writer();
        doc.set_paged(true);
        let image_zoom = if zoom > 0.0 { cmin(zoom, IMAGE_ZOOM_MAX) } else { 1.0 };
        doc.set_image_zoom(image_zoom);
        let mut fixed = *setup;
        fixed.fix();
        let scale = PX_PER_PT * image_zoom;
        let page_px = cmax(fixed.width * scale * fixed.height * scale, 1.0);
        let budget = PIXEL_BUDGET / page_px;
        // CLAMP(budget, 1, DOC_PAGES_MAX_DRAWN)
        let max_drawn = (if budget > MAX_DRAWN {
            MAX_DRAWN
        } else if budget < 1.0 {
            1.0
        } else {
            budget
        }) as u32;

        let mut pg = Pager::run(&fixed, header, body, footer, image_zoom, max_drawn);
        let count = glib::printf_u(&ntr("%u page", "%u pages", pg.n_pages as u64), &[pg.n_pages]);
        let full = match subtitle {
            Some(sub) if !glib::until_nul(sub).is_empty() => [glib::until_nul(sub), " · ".as_bytes(), &count].concat(),
            _ => count,
        };
        doc.title(title, Some(&full));
        let n_pages = pg.n_pages;
        let surfaces = std::mem::take(&mut pg.surfaces);
        let n_drawn = surfaces.len() as u32;
        drop(pg); // the pages' contexts gone: the surfaces are ours alone
        for (i, s) in surfaces.into_iter().enumerate() {
            s.flush();
            let label = glib::printf_u(&tr("Page %1$u of %2$u"), &[i as u32 + 1, n_pages]);
            doc.append_styled(PreviewStyle::Dim, &label);
            doc.append(b"\n");
            let (w, h, stride) = (s.width(), s.height(), s.stride());
            // The surface's own memory, freed with the bytes: no copy
            if let Ok(data) = s.take_data() {
                doc.add_pixels(&gtk4::glib::Bytes::from_owned(data), w, h, stride, w);
            }
            doc.append(b"\n\n");
        }
        if n_drawn < n_pages {
            let more = glib::printf_u(
                &tr("The first %1$u of %2$u pages are drawn; the text view (m) shows the whole document."),
                &[n_drawn, n_pages],
            );
            doc.note(&more);
        }
        if let Some(note) = note {
            doc.note(note);
        }
    }
    out
}

/// The page view (pages) or the text view (DocModel::preview() under
/// doc_writer_page()) of a document
#[allow(clippy::too_many_arguments)]
pub fn doc_pages_or_text(
    pages: bool,
    title: &[u8],
    subtitle: Option<&[u8]>,
    setup: &DocPageSetup,
    header: Option<&DocModel>,
    body: &DocModel,
    footer: Option<&DocModel>,
    note: Option<&[u8]>,
    zoom: f64,
) -> OwnedDoc {
    if pages {
        return doc_pages_preview(title, subtitle, setup, header, body, footer, note, zoom);
    }
    let h = header.map(DocModel::preview);
    let b = body.preview();
    let f = footer.map(DocModel::preview);
    doc_writer_page(title, subtitle, h.as_ref(), Some(&b), f.as_ref(), note)
}
