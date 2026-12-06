//! Slides built from PowerPoint shape trees with their inheritance (see
//! src/office/pptx_shapes.h): the shapes of a slide, its layout and its
//! master merged into a slide_render Slide; the speaker notes' text.
//! The trees come from pptx_shapes.rs: the types below are those of
//! src/office/pptx_shapes_private.h, and mirror src/office/slide_render.h.

use crate::glib::{self, cstr, GArray, GPtrArray, Gboolean};
use crate::office::pptx_theme::{pptx_body_merge, pptx_ls_clear, pptx_ls_merge, pptx_tint};
use crate::preview::preview_doc::preview_symbol_text;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

const MAX_TABLE_CELLS: u32 = 4096;
const MAX_LEVELS: usize = 9;
const SLIDE_NO_COLOR: u32 = 0xFFFF_FFFF;

// Scheme colours
const C_DK1: usize = 0;
const C_LT1: usize = 1;
const C_ACCENT1: usize = 4;
const C_ACCENT3: usize = 6;
const C_COUNT: usize = 12;

// LevelStyle.set
const LS_SIZE: c_uint = 1 << 3;
const LS_BULLET_COLOR: c_uint = 1 << 12;
const LS_BULLET_SCALE: c_uint = 1 << 13;

const KIND_TITLE: c_int = 0;
const KIND_BODY: c_int = 1;
const KIND_OTHER: c_int = 2;

// SlideAlign, SlideAnchor
const SLIDE_ALIGN_CENTER: c_int = 1;
const SLIDE_ANCHOR_TOP: c_int = 0;
const SLIDE_ANCHOR_MIDDLE: c_int = 1;
const SLIDE_ANCHOR_BOTTOM: c_int = 2;

/// PptxTheme (pptx_shapes_private.h)
#[repr(C)]
pub struct PptxTheme {
    pub(crate) colors: [u32; C_COUNT],
    pub(crate) major: *mut c_char,
    pub(crate) minor: *mut c_char,
}

/// LevelStyle: paragraph and character properties of one list level
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LevelStyle {
    pub(crate) set: c_uint,
    pub(crate) marl: f64,
    pub(crate) indent: f64,
    pub(crate) align: c_int,
    pub(crate) size: f64,
    pub(crate) bold: Gboolean,
    pub(crate) italic: Gboolean,
    pub(crate) underline: Gboolean,
    pub(crate) strike: Gboolean,
    pub(crate) baseline: c_int,
    pub(crate) color: u32,
    pub(crate) font: *mut c_char,
    pub(crate) bullet: *mut c_char,
    pub(crate) bullet_font: *mut c_char,
    pub(crate) bullet_color: u32,
    pub(crate) bullet_scale: f64,
    pub(crate) before: f64,
    pub(crate) after: f64,
    pub(crate) line: f64,
}

#[repr(C)]
pub(crate) struct RawRun {
    pub(crate) text: *mut c_char,
    pub(crate) rpr: LevelStyle,
}

#[repr(C)]
pub(crate) struct RawPara {
    pub(crate) lvl: c_int,
    pub(crate) ppr: LevelStyle,
    pub(crate) end: LevelStyle,
    pub(crate) runs: *mut GPtrArray,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BodyProps {
    pub(crate) set: c_uint,
    pub(crate) anchor: c_int,
    pub(crate) left: f64,
    pub(crate) top: f64,
    pub(crate) right: f64,
    pub(crate) bottom: f64,
    pub(crate) no_wrap: Gboolean,
    pub(crate) font_scale: f64,
}

#[repr(C)]
pub(crate) struct RawCell {
    pub(crate) paras: *mut GPtrArray,
    pub(crate) fill: u32,
    pub(crate) col_span: c_uint,
    pub(crate) row_span: c_uint,
    pub(crate) merged: Gboolean,
    pub(crate) anchor: c_int,
}

#[repr(C)]
pub(crate) struct PShape {
    pub(crate) shape: *mut SlideShape,
    pub(crate) has_xfrm: Gboolean,
    pub(crate) fill_set: Gboolean,
    pub(crate) line_set: Gboolean,
    pub(crate) ref_fill: u32,
    pub(crate) ref_line: u32,
    pub(crate) ref_font: u32,
    pub(crate) is_ph: Gboolean,
    pub(crate) ph_type: *mut c_char,
    pub(crate) ph_idx: c_int,
    pub(crate) hidden: Gboolean,
    pub(crate) body: BodyProps,
    pub(crate) lst: [LevelStyle; MAX_LEVELS],
    pub(crate) paras: *mut GPtrArray,
    pub(crate) grid: *mut GArray,
    pub(crate) heights: *mut GArray,
    pub(crate) rows: *mut GPtrArray,
    pub(crate) table_styled: Gboolean,
    pub(crate) first_row: Gboolean,
    pub(crate) band_rows: Gboolean,
    pub(crate) label: *const c_char,
}

/// PptxTree (pptx_shapes_private.h)
#[repr(C)]
pub struct PptxTree {
    pub(crate) shapes: *mut GPtrArray,
    pub(crate) clr_map: [c_int; C_COUNT],
    pub(crate) has_bg: Gboolean,
    pub(crate) bg: u32,
    pub(crate) bg_end: u32,
    pub(crate) bg_picture: *mut c_void,
    pub(crate) styles: [[LevelStyle; MAX_LEVELS]; 3],
    pub(crate) show_master_sp: Gboolean,
}

/// SlideRun (slide_render.h; shared with odp_text)
#[repr(C)]
pub(crate) struct SlideRun {
    pub(crate) text: *mut c_char,
    pub(crate) font: *mut c_char,
    pub(crate) size: f64,
    pub(crate) bold: Gboolean,
    pub(crate) italic: Gboolean,
    pub(crate) underline: Gboolean,
    pub(crate) strike: Gboolean,
    pub(crate) baseline: c_int,
    pub(crate) color: u32,
}

/// SlideParagraph (slide_render.h)
#[repr(C)]
pub(crate) struct SlideParagraph {
    pub(crate) runs: *mut GPtrArray,
    pub(crate) align: c_int,
    pub(crate) left: f64,
    pub(crate) indent: f64,
    pub(crate) space_before: f64,
    pub(crate) space_after: f64,
    pub(crate) line_spacing: f64,
    pub(crate) bullet: *mut c_char,
    pub(crate) bullet_color: u32,
    pub(crate) bullet_scale: f64,
    pub(crate) bullet_font: *mut c_char,
    pub(crate) size: f64,
}

/// SlideCell (slide_render.h)
#[repr(C)]
pub(crate) struct SlideCell {
    pub(crate) paragraphs: *mut GPtrArray,
    pub(crate) fill: u32,
    pub(crate) col_span: c_uint,
    pub(crate) row_span: c_uint,
    pub(crate) merged: Gboolean,
    pub(crate) anchor: c_int,
}

/// SlideTable (slide_render.h)
#[repr(C)]
pub(crate) struct SlideTable {
    pub(crate) rows: c_uint,
    pub(crate) cols: c_uint,
    pub(crate) col_widths: *mut f64,
    pub(crate) row_heights: *mut f64,
    pub(crate) cells: *mut SlideCell,
    pub(crate) border: u32,
}

/// SlideShape (slide_render.h)
#[repr(C)]
pub(crate) struct SlideShape {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) w: f64,
    pub(crate) h: f64,
    pub(crate) rotation: f64,
    pub(crate) flip_h: Gboolean,
    pub(crate) flip_v: Gboolean,
    pub(crate) geometry: c_int,
    pub(crate) path: *mut GArray,
    pub(crate) path_w: f64,
    pub(crate) path_h: f64,
    pub(crate) fill: u32,
    pub(crate) fill_end: u32,
    pub(crate) gradient_angle: f64,
    pub(crate) line: u32,
    pub(crate) line_width: f64,
    pub(crate) fill_opacity: f64,
    pub(crate) line_opacity: f64,
    pub(crate) line_dashed: Gboolean,
    pub(crate) shadow: u32,
    pub(crate) shadow_dx: f64,
    pub(crate) shadow_dy: f64,
    pub(crate) shadow_opacity: f64,
    pub(crate) picture: *mut c_void,
    pub(crate) picture_tile_w: f64,
    pub(crate) picture_tile_h: f64,
    pub(crate) paragraphs: *mut GPtrArray,
    pub(crate) anchor: c_int,
    pub(crate) inset_left: f64,
    pub(crate) inset_top: f64,
    pub(crate) inset_right: f64,
    pub(crate) inset_bottom: f64,
    pub(crate) no_wrap: Gboolean,
    pub(crate) font_scale: f64,
    pub(crate) shrink_to_fit: Gboolean,
    pub(crate) table: *mut c_void, // SlideTable, as odp_reader.rs declares it
}

/// Slide (slide_render.h)
#[repr(C)]
pub struct Slide {
    title: *mut c_char,
    background: u32,
    background_end: u32,
    background_picture: *mut c_void,
    background_tile_w: f64,
    background_tile_h: f64,
    shapes: *mut GPtrArray,
    notes: *mut c_char,
}

extern "C" {
    fn slide_new() -> *mut Slide;
    fn slide_shape_new() -> *mut SlideShape;
    fn slide_paragraph_new() -> *mut SlideParagraph;
    fn slide_paragraph_add_run(para: *mut SlideParagraph, text: *const c_char, len: isize) -> *mut SlideRun;
    fn slide_table_new(rows: c_uint, cols: c_uint) -> *mut SlideTable;
    fn slide_table_cell(table: *mut SlideTable, row: c_uint, col: c_uint) -> *mut SlideCell;
    fn slide_shape_text(shape: *const SlideShape) -> *mut c_char;
    fn g_array_copy(array: *mut GArray) -> *mut GArray;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
}

/// The items of a GPtrArray as T pointers
unsafe fn items<'a, T>(a: *mut GPtrArray) -> &'a [*mut T] {
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata.cast::<*mut T>(), (*a).len as usize)
    }
}

unsafe fn garray_f64(a: *mut GArray, i: usize) -> f64 {
    *(*a).data.cast::<f64>().add(i)
}

fn eq(p: *const c_char, s: &[u8]) -> bool {
    // SAFETY: p is NULL or a C string
    let v = unsafe { cstr(p) };
    v == Some(s)
}

// --- Slides from the trees ---

unsafe fn kind_of(s: &PShape) -> c_int {
    if s.is_ph == 0 {
        return KIND_OTHER;
    }
    let t = s.ph_type;
    if eq(t, b"title") || eq(t, b"ctrTitle") {
        return KIND_TITLE;
    }
    if t.is_null() || eq(t, b"body") || eq(t, b"subTitle") || eq(t, b"obj") {
        return KIND_BODY;
    }
    KIND_OTHER
}

/// Placeholder types that match in layouts and masters
unsafe fn ph_family(s: &PShape) -> &[u8] {
    let t = s.ph_type;
    if t.is_null() || eq(t, b"obj") || eq(t, b"subTitle") {
        return b"body";
    }
    if eq(t, b"ctrTitle") {
        return b"title";
    }
    cstr(t).unwrap_or_default()
}

unsafe fn find_placeholder(tree: *const PptxTree, s: &PShape, by_idx: bool) -> *const PShape {
    let Some(tree) = tree.as_ref() else { return null() };
    if s.is_ph == 0 {
        return null();
    }
    let shapes = items::<PShape>(tree.shapes);
    if by_idx && s.ph_idx >= 0 {
        if let Some(o) = shapes.iter().find(|o| (***o).is_ph != 0 && (***o).ph_idx == s.ph_idx) {
            return *o;
        }
    }
    if let Some(o) = shapes.iter().find(|o| (***o).is_ph != 0 && cstr((***o).ph_type) == cstr(s.ph_type)) {
        return *o;
    }
    let family = ph_family(s);
    shapes.iter().find(|o| (***o).is_ph != 0 && ph_family(&***o) == family).map_or(null(), |o| *o)
}

/// Built-in look of a level: the Office master
unsafe fn default_style(kind: c_int, ph_type: *const c_char, lvl: c_int, theme: &PptxTheme, master: Option<&PptxTree>) -> LevelStyle {
    let mut out: LevelStyle = std::mem::zeroed();
    out.color = theme.colors[master.map_or(C_DK1, |m| m.clr_map[0] as usize)];
    out.font = glib::g_strdup(if kind == KIND_TITLE { theme.major } else { theme.minor });
    if kind == KIND_TITLE {
        out.size = 44.0;
        out.line = 0.9;
    } else if kind == KIND_BODY {
        const SIZES: [f64; 5] = [28.0, 24.0, 20.0, 18.0, 18.0];
        let l = lvl.min(4) as usize;
        out.size = SIZES[l];
        out.bullet = glib::strdup("•".as_bytes());
        out.marl = 18.0 + 36.0 * lvl as f64;
        out.indent = -18.0;
        out.before = -0.2;
        out.line = 0.9;
    } else {
        out.size = 18.0;
    }
    // Title slide: centred title and subtitle, no bullet
    if eq(ph_type, b"ctrTitle") || eq(ph_type, b"subTitle") {
        out.align = SLIDE_ALIGN_CENTER;
        glib::g_free(out.bullet.cast());
        out.bullet = null_mut();
        out.marl = 0.0;
        out.indent = 0.0;
        if kind == KIND_TITLE {
            out.size = 54.0;
        }
    }
    out
}

fn auto_number(scheme: &[u8], n: c_int) -> Vec<u8> {
    let has = |w: &[u8]| scheme.windows(w.len()).any(|x| x == w);
    let (alpha, roman, upper) = (has(b"alpha"), has(b"roman"), has(b"Uc"));
    let mut s = if alpha {
        vec![(if upper { b'A' } else { b'a' }).wrapping_add(((n - 1) % 26) as u8)]
    } else if roman {
        const R: [&str; 20] = ["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv", "xv", "xvi", "xvii", "xviii", "xix", "xx"];
        let r = if (1..=20).contains(&n) { R[n as usize - 1] } else { "x" };
        if upper {
            r.to_ascii_uppercase().into_bytes()
        } else {
            r.as_bytes().to_vec()
        }
    } else {
        n.to_string().into_bytes()
    };
    if scheme.ends_with(b"ParenBoth") {
        s.insert(0, b'(');
        s.push(b')');
    } else if scheme.ends_with(b"ParenR") {
        s.push(b')');
    } else if scheme.ends_with(b"Period") {
        s.push(b'.');
    }
    s
}

/// Paragraphs with their inherited styles: chain = master text style, then
/// the master and layout placeholders' list styles, then the shape's
#[allow(clippy::too_many_arguments)]
unsafe fn build_paragraphs(raw: *mut GPtrArray, out: *mut GPtrArray, kind: c_int, ph_type: *const c_char, chains: &[*const LevelStyle], theme: &PptxTheme, master: Option<&PptxTree>, font_color: u32, bold: bool) {
    let mut counters = [0 as c_int; MAX_LEVELS];
    for &rp in items::<RawPara>(raw) {
        let rp = &*rp;
        let lvl = rp.lvl as usize;
        let mut eff = default_style(kind, ph_type, rp.lvl, theme, master);
        for (k, &chain) in chains.iter().enumerate() {
            if !chain.is_null() {
                pptx_ls_merge(&mut eff, chain.add(lvl));
            }
            if k == 0 && font_color != SLIDE_NO_COLOR {
                eff.color = font_color;
            }
        }
        if bold {
            eff.bold = 1;
        }
        pptx_ls_merge(&mut eff, &rp.ppr);
        let sp = &mut *slide_paragraph_new();
        sp.align = eff.align;
        sp.left = eff.marl;
        sp.indent = eff.indent;
        sp.line_spacing = eff.line;
        sp.size = if rp.end.set & LS_SIZE != 0 { rp.end.size } else { eff.size };
        sp.space_before = if eff.before >= 0.0 { eff.before } else { -eff.before * eff.size * 1.2 };
        sp.space_after = if eff.after >= 0.0 { eff.after } else { -eff.after * eff.size * 1.2 };
        let mut has_text = false;
        for &rr in items::<RawRun>(rp.runs) {
            let rr = &*rr;
            let mut rs = eff;
            rs.font = glib::g_strdup(eff.font);
            rs.bullet = glib::g_strdup(eff.bullet);
            rs.bullet_font = glib::g_strdup(eff.bullet_font);
            pptx_ls_merge(&mut rs, &rr.rpr);
            let text = if rr.text.is_null() { c"\n".as_ptr() } else { rr.text };
            let run = &mut *slide_paragraph_add_run(sp, text, -1);
            run.font = glib::g_strdup(rs.font);
            run.size = if rs.size > 0.0 { rs.size } else { 18.0 };
            run.bold = rs.bold;
            run.italic = rs.italic;
            run.underline = rs.underline;
            run.strike = rs.strike;
            run.baseline = rs.baseline;
            run.color = rs.color;
            has_text |= !rr.text.is_null() && *rr.text != 0;
            pptx_ls_clear(&mut rs);
        }
        if let (Some(bullet), true) = (cstr(eff.bullet), has_text) {
            if bullet.first() == Some(&b'#') {
                counters[lvl] += 1;
                sp.bullet = glib::strdup(&auto_number(&bullet[1..], counters[lvl]));
            } else {
                sp.bullet = preview_symbol_text(eff.bullet, eff.bullet_font);
                sp.bullet_font = null_mut();
            }
            if eff.set & LS_BULLET_COLOR != 0 {
                sp.bullet_color = eff.bullet_color;
            }
            sp.bullet_scale = if eff.set & LS_BULLET_SCALE != 0 { eff.bullet_scale } else { 0.0 };
        }
        for c in counters.iter_mut().skip(lvl + 1) {
            *c = 0;
        }
        glib::g_ptr_array_add(out, (sp as *mut SlideParagraph).cast());
        pptx_ls_clear(&mut eff);
    }
}

/// Box of a placeholder nobody positioned: the Office layouts
unsafe fn default_box(s: &PShape, w: f64, h: f64, out: &mut SlideShape) {
    let t = cstr(s.ph_type).unwrap_or(b"body");
    let b = match t {
        b"ctrTitle" => [0.075, 0.31, 0.85, 0.215],
        b"subTitle" => [0.15, 0.57, 0.7, 0.25],
        b"title" => [0.05, 0.04, 0.9, 0.167],
        _ => [0.05, 0.233, 0.9, 0.66],
    };
    out.x = b[0] * w;
    out.y = b[1] * h;
    out.w = b[2] * w;
    out.h = b[3] * h;
}

unsafe fn build_table(s: &PShape, theme: &PptxTheme, master: Option<&PptxTree>) -> *mut SlideTable {
    let rows_a = items::<GPtrArray>(s.rows);
    let grid_len = (*s.grid).len;
    let rows = rows_a.len() as c_uint;
    let mut cols = grid_len;
    for &r in rows_a {
        cols = cols.max((*r).len);
    }
    if rows == 0 || cols == 0 || rows.wrapping_mul(cols) > MAX_TABLE_CELLS {
        return null_mut();
    }
    let t = &mut *slide_table_new(rows, cols);
    let width = if (*s.shape).w > 0.0 { (*s.shape).w } else { 400.0 };
    for c in 0..cols as usize {
        let g = if c < grid_len as usize { garray_f64(s.grid, c) } else { 0.0 };
        *t.col_widths.add(c) = if c < grid_len as usize && g > 0.0 { g } else { width / cols as f64 };
    }
    let styled = s.table_styled != 0 || s.first_row != 0;
    let accent = theme.colors[C_ACCENT1];
    t.border = if styled { theme.colors[C_LT1] } else { theme.colors[C_DK1] };
    let chain = [master.map_or(null(), |m| m.styles[KIND_OTHER as usize].as_ptr())];
    for (r, &row) in rows_a.iter().enumerate() {
        *t.row_heights.add(r) = if r < (*s.heights).len as usize { garray_f64(s.heights, r) } else { 0.0 };
        let header = styled && s.first_row != 0 && r == 0;
        for (c, &rc) in items::<RawCell>(row).iter().enumerate().take(cols as usize) {
            let rc = &*rc;
            let cell = &mut *slide_table_cell(t, r as c_uint, c as c_uint);
            cell.col_span = rc.col_span;
            cell.row_span = rc.row_span;
            cell.merged = rc.merged;
            cell.anchor = rc.anchor;
            cell.fill = rc.fill;
            if cell.fill == SLIDE_NO_COLOR && styled {
                // Medium Style 2: a header row, then banded rows
                let band = r as c_int - if s.first_row != 0 { 1 } else { 0 };
                cell.fill = if header { accent } else { pptx_tint(accent, if s.band_rows != 0 && band % 2 == 0 { 0.4 } else { 0.2 }) };
            }
            build_paragraphs(rc.paras, cell.paragraphs, KIND_OTHER, null(), &chain, theme, master, if header { theme.colors[C_LT1] } else { SLIDE_NO_COLOR }, header);
        }
    }
    t
}

/// The first of the shape and its layout and master placeholders with `has`
fn first<'a>(s: &'a PShape, lp: Option<&'a PShape>, mp: Option<&'a PShape>, has: impl Fn(&PShape) -> bool) -> Option<&'a PShape> {
    if has(s) {
        Some(s)
    } else {
        lp.filter(|p| has(p)).or(mp.filter(|p| has(p)))
    }
}

/// A slide shape from the shape and its layout and master placeholders
unsafe fn build_shape(s: &PShape, lp: Option<&PShape>, mp: Option<&PShape>, master: Option<&PptxTree>, theme: &PptxTheme, width: f64, height: f64) -> *mut SlideShape {
    let out = &mut *slide_shape_new();
    let src = &*s.shape;
    out.rotation = src.rotation;
    out.flip_h = src.flip_h;
    out.flip_v = src.flip_v;
    out.geometry = src.geometry;
    if !src.path.is_null() {
        out.path = g_array_copy(src.path);
        out.path_w = src.path_w;
        out.path_h = src.path_h;
    }
    if let Some(pos) = first(s, lp, mp, |p| p.has_xfrm != 0) {
        let ps = &*pos.shape;
        out.x = ps.x;
        out.y = ps.y;
        out.w = ps.w;
        out.h = ps.h;
    } else if s.is_ph != 0 {
        default_box(s, width, height, out);
    }
    // Fill and outline: the shape's, its placeholders', its style
    let fill = first(s, lp, mp, |p| p.fill_set != 0);
    out.fill = fill.map_or(s.ref_fill, |f| (*f.shape).fill);
    out.fill_end = fill.map_or(SLIDE_NO_COLOR, |f| (*f.shape).fill_end);
    out.gradient_angle = fill.map_or(0.0, |f| (*f.shape).gradient_angle);
    out.line = first(s, lp, mp, |p| p.line_set != 0).map_or(s.ref_line, |l| (*l.shape).line);
    out.line_width = src.line_width;
    if !src.picture.is_null() {
        out.picture = g_bytes_ref(src.picture);
    }

    let kind = kind_of(s);
    let mut body = BodyProps {
        set: 0,
        anchor: if kind == KIND_TITLE { SLIDE_ANCHOR_MIDDLE } else { SLIDE_ANCHOR_TOP },
        left: 7.2,
        top: 3.6,
        right: 7.2,
        bottom: 3.6,
        no_wrap: 0,
        font_scale: 1.0,
    };
    if eq(s.ph_type, b"ctrTitle") {
        body.anchor = SLIDE_ANCHOR_BOTTOM;
    }
    if let Some(mp) = mp {
        pptx_body_merge(&mut body, &mp.body);
    }
    if let Some(lp) = lp {
        pptx_body_merge(&mut body, &lp.body);
    }
    pptx_body_merge(&mut body, &s.body);
    out.anchor = body.anchor;
    out.inset_left = body.left;
    out.inset_top = body.top;
    out.inset_right = body.right;
    out.inset_bottom = body.bottom;
    out.no_wrap = body.no_wrap;
    out.font_scale = if body.font_scale > 0.0 { body.font_scale } else { 1.0 };

    let chain = [
        master.map_or(null(), |m| m.styles[kind as usize].as_ptr()),
        mp.map_or(null(), |p| p.lst.as_ptr()),
        lp.map_or(null(), |p| p.lst.as_ptr()),
        s.lst.as_ptr(),
    ];
    build_paragraphs(s.paras, out.paragraphs, kind, s.ph_type, &chain, theme, master, s.ref_font, false);
    if !s.rows.is_null() {
        out.table = build_table(s, theme, master).cast();
    }
    if !s.label.is_null() && out.table.is_null() {
        let para = slide_paragraph_new();
        (*para).align = SLIDE_ALIGN_CENTER;
        let run = &mut *slide_paragraph_add_run(para, s.label, -1);
        run.color = theme.colors[C_ACCENT3];
        run.font = glib::g_strdup(theme.minor);
        glib::g_ptr_array_add(out.paragraphs, para.cast());
        out.anchor = SLIDE_ANCHOR_MIDDLE;
        out.line = theme.colors[C_ACCENT3];
    }
    out
}

/// Shapes of a master or layout: their placeholders are prompts, not content
unsafe fn add_tree_shapes(slide: &mut Slide, tree: &PptxTree, master: Option<&PptxTree>, theme: &PptxTheme, width: f64, height: f64) {
    for &s in items::<PShape>(tree.shapes) {
        let s = &*s;
        if s.is_ph == 0 && s.has_xfrm != 0 {
            glib::g_ptr_array_add(slide.shapes, build_shape(s, None, None, master, theme, width, height).cast());
        }
    }
}

/// # Safety
/// `tree` and `theme` are valid; `layout` and `master` NULL or valid
#[no_mangle]
pub unsafe extern "C" fn pptx_build_slide(tree: *const PptxTree, layout: *const PptxTree, master: *const PptxTree, theme: *const PptxTheme, width: f64, height: f64) -> *mut Slide {
    let (tree, layout_r, master_r, theme) = (&*tree, layout.as_ref(), master.as_ref(), &*theme);
    let slide = &mut *slide_new();
    let bg = if tree.has_bg != 0 { Some(tree) } else { layout_r.filter(|l| l.has_bg != 0).or(master_r.filter(|m| m.has_bg != 0)) };
    if let Some(bg) = bg {
        slide.background = bg.bg;
        slide.background_end = bg.bg_end;
        if !bg.bg_picture.is_null() {
            slide.background_picture = g_bytes_ref(bg.bg_picture);
        }
    } else {
        slide.background = theme.colors[master_r.map_or(C_LT1, |m| m.clr_map[1] as usize)];
    }
    let show_layout = tree.show_master_sp != 0;
    let show_master = show_layout && layout_r.is_none_or_shown();
    if let (Some(m), true) = (master_r, show_master) {
        add_tree_shapes(slide, m, master_r, theme, width, height);
    }
    if let (Some(l), true) = (layout_r, show_layout) {
        add_tree_shapes(slide, l, master_r, theme, width, height);
    }

    // Shapes nobody positioned (minimal files) share the body's area
    let mut loose: Vec<*mut SlideShape> = Vec::new();
    let mut body_box: *mut SlideShape = null_mut();
    for &s in items::<PShape>(tree.shapes) {
        let s = &*s;
        let lp = find_placeholder(layout, s, true).as_ref();
        let mp = find_placeholder(master, lp.unwrap_or(s), false).as_ref();
        let out = build_shape(s, lp, mp, master_r, theme, width, height);
        let positioned = s.has_xfrm != 0 || lp.is_some_and(|p| p.has_xfrm != 0) || mp.is_some_and(|p| p.has_xfrm != 0);
        let kind = kind_of(s);
        if s.is_ph == 0 && !positioned {
            loose.push(out);
        } else {
            if s.is_ph != 0 && !positioned && kind == KIND_BODY {
                body_box = out;
            }
            glib::g_ptr_array_add(slide.shapes, out.cast());
        }
        if slide.title.is_null() && kind == KIND_TITLE {
            let text = slide_shape_text(out);
            if *text != 0 {
                slide.title = text;
            } else {
                glib::g_free(text.cast());
            }
        }
    }
    if !loose.is_empty() {
        let mut b = [0.05 * width, 0.233 * height, 0.9 * width, 0.66 * height];
        if !body_box.is_null() && (*(*body_box).paragraphs).len > 0 {
            (*body_box).w = b[2] / 2.0 - 9.0;
            b[0] += b[2] / 2.0 + 9.0;
            b[2] = b[2] / 2.0 - 9.0;
        }
        let each = b[3] / loose.len() as f64;
        for (i, &s) in loose.iter().enumerate() {
            let s = &mut *s;
            s.x = b[0];
            s.y = b[1] + each * i as f64;
            s.w = b[2];
            s.h = each - 9.0;
            if let Some(t) = s.table.cast::<SlideTable>().as_mut() {
                for c in 0..t.cols as usize {
                    *t.col_widths.add(c) = s.w / t.cols as f64;
                }
            }
            glib::g_ptr_array_add(slide.shapes, (s as *mut SlideShape).cast());
        }
    }
    slide
}

trait LayoutShown {
    fn is_none_or_shown(self) -> bool;
}

impl LayoutShown for Option<&PptxTree> {
    /// No layout, or one that shows the master's shapes (Option::is_none_or is past the MSRV)
    fn is_none_or_shown(self) -> bool {
        self.map_or(true, |l| l.show_master_sp != 0)
    }
}

/// # Safety
/// `notes` is a valid tree
#[no_mangle]
pub unsafe extern "C" fn pptx_tree_notes(notes: *const PptxTree) -> *mut c_char {
    for &s in items::<PShape>((*notes).shapes) {
        let s = &*s;
        if s.is_ph == 0 || !eq(s.ph_type, b"body") {
            continue;
        }
        let mut out: Vec<u8> = Vec::new();
        for &p in items::<RawPara>(s.paras) {
            let mut line = Vec::new();
            for &run in items::<RawRun>((*p).runs) {
                line.extend_from_slice(cstr((*run).text).unwrap_or(b" "));
            }
            let line = glib::strip(&line);
            if !line.is_empty() {
                if !out.is_empty() {
                    out.push(b'\n');
                }
                out.extend_from_slice(line);
            }
        }
        if !out.is_empty() {
            return glib::strdup(&out);
        }
    }
    null_mut()
}
