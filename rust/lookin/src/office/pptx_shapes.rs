//! DrawingML of PowerPoint presentations (src/office/pptx_shapes.h): the
//! shape trees of masters, layouts, slides and notes read with GMarkup
//! into the structs of pptx_build.rs (src/office/pptx_shapes_private.h),
//! which builds the slides. The theme and colours are in pptx_theme.rs.

use crate::formats::zip_reader::{zip_reader_read, ZipReader};
use crate::formats::zip_xml::{zip_xml_parse, zip_xml_relationships};
use crate::glib::{self, cstr, GMarkupParser, GPtrArray, Gboolean};
use crate::office::odp_geometry::SlidePathStep;
use crate::office::pptx_build::{LevelStyle, PShape, PptxTheme, PptxTree, RawCell, RawPara, RawRun, SlideShape};
use crate::office::pptx_theme::{Attrs, B_ANCHOR, B_BOTTOM, B_LEFT, B_RIGHT, B_SCALE, B_TOP, B_WRAP, LS_AFTER, LS_ALIGN, LS_BASELINE, LS_BEFORE, LS_BOLD, LS_BULLET, LS_BULLET_COLOR, LS_BULLET_FONT, LS_BULLET_SCALE, LS_COLOR, LS_FONT, LS_INDENT, LS_ITALIC, LS_LINE, LS_MARL, LS_SIZE, LS_STRIKE, LS_UNDERLINE, SCHEME_NAMES, add_c, change_luminance, clamp_c, local, mul_c, parse_color, pptx_ls_clear, pptx_tint, shade, sub_c, u32_of};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const MAX_PART: usize = 32 * 1024 * 1024;
const MAX_PICTURE: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 96;
const MAX_LEVELS: usize = 9;
const EMU_PER_PT: f64 = 12700.0;
const SLIDE_NO_COLOR: u32 = 0xFFFF_FFFF;

// Scheme colours
const C_DK1: usize = 0;
const C_COUNT: usize = 12;


const KIND_TITLE: usize = 0;
const KIND_BODY: usize = 1;
const KIND_OTHER: usize = 2;

// SlideAlign, SlideAnchor, SlideGeometry, SlidePathOp (slide_render.h)
const SLIDE_ALIGN_LEFT: c_int = 0;
const SLIDE_ALIGN_CENTER: c_int = 1;
const SLIDE_ALIGN_RIGHT: c_int = 2;
const SLIDE_ALIGN_JUSTIFY: c_int = 3;
const SLIDE_ANCHOR_TOP: c_int = 0;
const SLIDE_ANCHOR_MIDDLE: c_int = 1;
const SLIDE_ANCHOR_BOTTOM: c_int = 2;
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
const PATH_MOVE: c_int = 0;
const PATH_LINE: c_int = 1;
const PATH_CURVE: c_int = 2;
const PATH_CLOSE: c_int = 3;

extern "C" {
    fn slide_shape_new() -> *mut SlideShape;
    fn slide_shape_free(shape: *mut SlideShape);
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut c_void;
    fn g_array_free(array: *mut glib::GArray, free_segment: Gboolean) -> *mut c_char;
    fn g_bytes_unref(bytes: *mut c_void);
}

/// Logical colours of the colour map, in the order of SCHEME_NAMES for the
/// last eight
const MAP_NAMES: [&CStr; C_COUNT] = [c"tx1", c"bg1", c"tx2", c"bg2", c"accent1", c"accent2", c"accent3", c"accent4", c"accent5", c"accent6", c"hlink", c"folHlink"];
unsafe extern "C" fn raw_run_free(data: *mut c_void) {
    let r = data.cast::<RawRun>();
    glib::g_free((*r).text.cast());
    pptx_ls_clear(&mut (*r).rpr);
    glib::g_free(data);
}

unsafe extern "C" fn raw_para_free(data: *mut c_void) {
    let p = data.cast::<RawPara>();
    pptx_ls_clear(&mut (*p).ppr);
    pptx_ls_clear(&mut (*p).end);
    g_ptr_array_free((*p).runs, 1);
    glib::g_free(data);
}

unsafe extern "C" fn raw_cell_free(data: *mut c_void) {
    g_ptr_array_free((*data.cast::<RawCell>()).paras, 1);
    glib::g_free(data);
}

unsafe extern "C" fn row_free(data: *mut c_void) {
    glib::g_ptr_array_unref(data.cast());
}

unsafe fn pshape_new() -> *mut PShape {
    let s = glib::g_malloc0(std::mem::size_of::<PShape>()).cast::<PShape>();
    (*s).shape = slide_shape_new();
    (*s).ref_fill = SLIDE_NO_COLOR;
    (*s).ref_line = SLIDE_NO_COLOR;
    (*s).ref_font = SLIDE_NO_COLOR;
    (*s).ph_idx = -1;
    (*s).paras = glib::g_ptr_array_new_with_free_func(Some(raw_para_free));
    s
}

unsafe extern "C" fn pshape_free(data: *mut c_void) {
    let s = &mut *data.cast::<PShape>();
    slide_shape_free(s.shape);
    glib::g_free(s.ph_type.cast());
    for ls in &mut s.lst {
        pptx_ls_clear(ls);
    }
    g_ptr_array_free(s.paras, 1);
    if !s.grid.is_null() {
        g_array_free(s.grid, 1);
    }
    if !s.heights.is_null() {
        g_array_free(s.heights, 1);
    }
    if !s.rows.is_null() {
        g_ptr_array_free(s.rows, 1);
    }
    glib::g_free(data);
}

// ---- Shape tree parser ----

/// points = t + EMU * s
#[derive(Clone, Copy)]
struct Xform {
    sx: f64,
    sy: f64,
    tx: f64,
    ty: f64,
}

struct Parse {
    zip: *mut ZipReader,
    rels: *mut glib::GHashTable,
    theme: *const PptxTheme,
    tree: *mut PptxTree,
    /// open elements, by local name (MAX_DEPTH at most)
    stack: Vec<Vec<u8>>,
    /// elements open past MAX_DEPTH
    extra: usize,
    /// groups
    xforms: Vec<Xform>,
    /// group xfrm being read: off, ext, chOff, chExt
    gx: [f64; 4],
    gy: [f64; 4],
    cur: *mut PShape,
    cur_depth: usize,
    /// receiving text properties
    ls: *mut LevelStyle,
    para: *mut RawPara,
    run: *mut RawRun,
    in_t: bool,
    /// last colour written (for its modifiers)
    color: *mut u32,
    /// gradient stops seen
    stops: c_int,
    path_w: f64,
    path_h: f64,
    cell: *mut RawCell,
    row: *mut GPtrArray,
    /// points of the curve being read
    bez_filled: usize,
}

impl Parse {
    fn up(&self, n: usize) -> &[u8] {
        let d = self.stack.len();
        if n < d {
            &self.stack[d - 1 - n]
        } else {
            b""
        }
    }

    fn inside(&self, local: &[u8]) -> bool {
        self.stack.iter().any(|s| s == local)
    }

    fn xform(&self) -> Xform {
        self.xforms[self.xforms.len() - 1]
    }

    unsafe fn theme_font(&self, face: *const c_char) -> *mut c_char {
        match cstr(face) {
            None | Some(b"") => null_mut(),
            Some(f) if f.starts_with(b"+mj") => glib::g_strdup((*self.theme).major),
            Some(f) if f.starts_with(b"+mn") => glib::g_strdup((*self.theme).minor),
            Some(_) => glib::g_strdup(face),
        }
    }

    unsafe fn scheme_color(&self, val: Option<&[u8]>) -> u32 {
        let Some(val) = val else { return 0 };
        let theme = &*self.theme;
        for i in 0..C_COUNT {
            if val == MAP_NAMES[i].to_bytes() {
                return theme.colors[(*self.tree).clr_map[i] as usize];
            }
            if val == SCHEME_NAMES[i] {
                return theme.colors[i];
            }
        }
        theme.colors[C_DK1]
    }

    /// Where a colour element writes, from the elements around it: the
    /// value, and the flags with the bit to set
    unsafe fn color_target(&mut self) -> (*mut u32, *mut c_uint, c_uint) {
        let parent = self.up(1).to_vec();
        let gp = self.up(2).to_vec();
        let s = self.cur;
        let t = &mut *self.tree;
        let mut target = (null_mut(), null_mut(), 0);
        if parent == b"solidFill" {
            if matches!(&gp[..], b"rPr" | b"defRPr" | b"endParaRPr") && !self.ls.is_null() {
                target = (&mut (*self.ls).color as *mut u32, &mut (*self.ls).set as *mut c_uint, LS_COLOR);
            } else if gp == b"ln" && !s.is_null() {
                target.0 = &mut (*(*s).shape).line;
                (*s).line_set = 1;
            } else if gp == b"spPr" && !s.is_null() {
                target.0 = &mut (*(*s).shape).fill;
                (*s).fill_set = 1;
            } else if gp == b"bgPr" {
                target.0 = &mut t.bg;
                t.has_bg = 1;
            } else if gp == b"tcPr" && !self.cell.is_null() {
                target.0 = &mut (*self.cell).fill;
            }
        } else if parent == b"gs" {
            let owner = self.up(4).to_vec();
            let first = self.stops == 0;
            self.stops += 1;
            if owner == b"spPr" && !s.is_null() {
                let sh = &mut *(*s).shape;
                target.0 = if first { &mut sh.fill } else { &mut sh.fill_end };
                (*s).fill_set = 1;
            } else if owner == b"bgPr" {
                target.0 = if first { &mut t.bg } else { &mut t.bg_end };
                t.has_bg = 1;
            }
        } else if parent == b"buClr" && !self.ls.is_null() {
            target = (&mut (*self.ls).bullet_color as *mut u32, &mut (*self.ls).set as *mut c_uint, LS_BULLET_COLOR);
        } else if !s.is_null() && parent == b"fillRef" {
            target.0 = &mut (*s).ref_fill;
        } else if !s.is_null() && parent == b"lnRef" {
            target.0 = &mut (*s).ref_line;
        } else if !s.is_null() && parent == b"fontRef" {
            target.0 = &mut (*s).ref_font;
        } else if parent == b"bgRef" {
            target.0 = &mut t.bg;
            t.has_bg = 1;
        }
        target
    }

    unsafe fn start_color(&mut self, local: &[u8], a: Attrs) -> bool {
        const PRESET: [(&[u8], u32); 8] = [(b"black", 0x000000), (b"white", 0xFFFFFF), (b"red", 0xFF0000), (b"green", 0x008000), (b"blue", 0x0000FF), (b"yellow", 0xFFFF00), (b"gray", 0x808080), (b"orange", 0xFFA500)];
        let rgb = match local {
            b"srgbClr" => parse_color(a.raw(c"val")),
            b"schemeClr" => Some(self.scheme_color(a.get(c"val"))),
            b"sysClr" => parse_color(a.raw(c"lastClr")),
            b"scrgbClr" => {
                let c = |k: &CStr| u32_of(clamp_c(a.num(k, 0.0) / 100000.0 * 255.0, 0.0, 255.0));
                Some((c(c"r") << 16) | (c(c"g") << 8) | c(c"b"))
            }
            b"prstClr" => {
                let v = a.get(c"val");
                Some(PRESET.iter().rev().find(|(n, _)| Some(*n) == v).map_or(0, |p| p.1))
            }
            _ => return false,
        };
        let (value, set, bit) = self.color_target();
        self.color = null_mut();
        if let (false, Some(rgb)) = (value.is_null(), rgb) {
            *value = rgb;
            if !set.is_null() {
                *set |= bit;
            }
            self.color = value;
        }
        true
    }

    unsafe fn start_color_modifier(&mut self, local: &[u8], a: Attrs) {
        if self.color.is_null() {
            return;
        }
        let v = a.num(c"val", 100000.0) / 100000.0;
        let c = &mut *self.color;
        match local {
            b"lumMod" => *c = change_luminance(*c, v, 0.0),
            b"lumOff" => *c = change_luminance(*c, 1.0, v),
            b"tint" => *c = pptx_tint(*c, v),
            b"shade" => *c = shade(*c, v),
            _ => {}
        }
    }

    unsafe fn read_picture(&self, rid: *const c_char) -> *mut c_void {
        let part = if rid.is_null() { null() } else { glib::g_hash_table_lookup(self.rels, rid.cast()).cast::<c_char>().cast_const() };
        match cstr(part) {
            Some(p) if decodable_picture(p) => zip_reader_read(self.zip, part, MAX_PICTURE, null_mut()),
            _ => null_mut(),
        }
    }

    /// Text style elements inside a pPr / lvlNpPr / rPr (ls receives them)
    unsafe fn start_text_style(&mut self, local: &[u8], a: Attrs) -> bool {
        let Some(ls) = self.ls.as_mut() else { return false };
        match local {
            b"defRPr" | b"rPr" => start_run_props(ls, a),
            b"latin" if !matches!(self.up(1), b"rPr" | b"defRPr" | b"endParaRPr") => return false,
            b"latin" => {
                let font = self.theme_font(a.raw(c"typeface"));
                if !font.is_null() {
                    glib::g_free(ls.font.cast());
                    ls.font = font;
                    ls.set |= LS_FONT;
                }
            }
            b"buNone" => {
                glib::g_free(ls.bullet.cast());
                ls.bullet = null_mut();
                ls.set |= LS_BULLET;
            }
            b"buChar" => {
                glib::g_free(ls.bullet.cast());
                ls.bullet = glib::g_strdup(a.raw(c"char"));
                ls.set |= LS_BULLET;
            }
            b"buAutoNum" => {
                glib::g_free(ls.bullet.cast());
                let ty = a.get(c"type").unwrap_or(b"arabicPeriod");
                ls.bullet = glib::strdup(&[b"#", ty].concat());
                ls.set |= LS_BULLET;
            }
            b"buFont" => {
                glib::g_free(ls.bullet_font.cast());
                ls.bullet_font = self.theme_font(a.raw(c"typeface"));
                ls.set |= LS_BULLET_FONT;
            }
            b"buSzPct" => {
                ls.bullet_scale = a.num(c"val", 100000.0) / 100000.0;
                ls.set |= LS_BULLET_SCALE;
            }
            b"spcPts" | b"spcPct" => {
                let pts = local == b"spcPts";
                let v = a.num(c"val", 0.0) / if pts { 100.0 } else { 100000.0 };
                match self.up(1) {
                    b"spcBef" => {
                        ls.before = if pts { v } else { -v };
                        ls.set |= LS_BEFORE;
                    }
                    b"spcAft" => {
                        ls.after = if pts { v } else { -v };
                        ls.set |= LS_AFTER;
                    }
                    b"lnSpc" if !pts => {
                        ls.line = v;
                        ls.set |= LS_LINE;
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    unsafe fn start_xfrm_child(&mut self, local: &[u8], a: Attrs) {
        let off = local == b"off" || local == b"chOff";
        let x = a.num(if off { c"x" } else { c"cx" }, 0.0);
        let y = a.num(if off { c"y" } else { c"cy" }, 0.0);
        let k = match local {
            b"off" => 0,
            b"ext" => 1,
            b"chOff" => 2,
            _ => 3,
        };
        if self.up(2) == b"grpSpPr" && self.up(3) == b"grpSp" {
            self.gx[k] = x;
            self.gy[k] = y;
            return;
        }
        if self.cur.is_null() || k > 1 {
            return;
        }
        let t = self.xform();
        let s = &mut *(*self.cur).shape;
        // The product first, as gcc computes t + x * s
        if k == 0 {
            s.x = add_c(mul_c(x, t.sx), t.tx);
            s.y = add_c(mul_c(y, t.sy), t.ty);
        } else {
            s.w = mul_c(x, t.sx);
            s.h = mul_c(y, t.sy);
        }
        (*self.cur).has_xfrm = 1;
    }

    unsafe fn start_shape(&mut self, local: &[u8]) {
        self.cur = pshape_new();
        self.cur_depth = self.stack.len();
        if local == b"cxnSp" {
            (*(*self.cur).shape).geometry = GEOM_LINE;
        }
        self.stops = 0;
    }

    unsafe fn start_body_props(&mut self, a: Attrs) {
        let b = &mut (*self.cur).body;
        if let Some(v) = a.get(c"anchor") {
            b.anchor = match v {
                b"ctr" => SLIDE_ANCHOR_MIDDLE,
                b"b" => SLIDE_ANCHOR_BOTTOM,
                _ => SLIDE_ANCHOR_TOP,
            };
            b.set |= B_ANCHOR;
        }
        for (key, bit, field) in [(c"lIns", B_LEFT, &mut b.left), (c"tIns", B_TOP, &mut b.top), (c"rIns", B_RIGHT, &mut b.right), (c"bIns", B_BOTTOM, &mut b.bottom)] {
            if let Some(v) = a.strtod(key) {
                *field = v / EMU_PER_PT;
                b.set |= bit;
            }
        }
        if let Some(v) = a.get(c"wrap") {
            b.no_wrap = (v == b"none") as Gboolean;
            b.set |= B_WRAP;
        }
    }

    unsafe fn start_table_element(&mut self, local: &[u8], a: Attrs) {
        let s = &mut *self.cur;
        match local {
            b"tbl" => {
                s.grid = glib::g_array_new(0, 0, 8);
                s.heights = glib::g_array_new(0, 0, 8);
                s.rows = glib::g_ptr_array_new_with_free_func(Some(row_free));
            }
            b"tblPr" => {
                s.first_row = a.flag(c"firstRow") as Gboolean;
                s.band_rows = a.flag(c"bandRow") as Gboolean;
            }
            b"tableStyleId" => s.table_styled = 1,
            b"gridCol" if !s.grid.is_null() => {
                let w = a.num(c"w", 0.0) * self.xform().sx;
                glib::g_array_append_vals(s.grid, (&w as *const f64).cast(), 1);
            }
            b"tr" if !s.rows.is_null() && (*s.rows).len < 512 => {
                let h = a.num(c"h", 0.0) * self.xform().sy;
                glib::g_array_append_vals(s.heights, (&h as *const f64).cast(), 1);
                self.row = glib::g_ptr_array_new_with_free_func(Some(raw_cell_free));
                glib::g_ptr_array_add(s.rows, self.row.cast());
            }
            b"tc" if !self.row.is_null() => {
                let c = glib::g_malloc0(std::mem::size_of::<RawCell>()).cast::<RawCell>();
                (*c).paras = glib::g_ptr_array_new_with_free_func(Some(raw_para_free));
                (*c).fill = SLIDE_NO_COLOR;
                (*c).col_span = u32_of(clamp_c(a.num(c"gridSpan", 1.0), 1.0, 64.0));
                (*c).row_span = u32_of(clamp_c(a.num(c"rowSpan", 1.0), 1.0, 512.0));
                (*c).merged = (a.flag(c"hMerge") || a.flag(c"vMerge")) as Gboolean;
                glib::g_ptr_array_add(self.row, c.cast());
                self.cell = c;
            }
            b"tcPr" if !self.cell.is_null() => {
                (*self.cell).anchor = match a.get(c"anchor") {
                    Some(b"ctr") => SLIDE_ANCHOR_MIDDLE,
                    Some(b"b") => SLIDE_ANCHOR_BOTTOM,
                    _ => SLIDE_ANCHOR_TOP,
                };
            }
            _ => {}
        }
    }

    unsafe fn start_path_element(&mut self, local: &[u8], a: Attrs) {
        let s = &mut *(*self.cur).shape;
        if local == b"path" {
            self.path_w = a.num(c"w", 0.0);
            self.path_h = a.num(c"h", 0.0);
            if s.path.is_null() && self.path_w > 0.0 && self.path_h > 0.0 {
                s.path = glib::g_array_new(0, 1, std::mem::size_of::<SlidePathStep>() as u32);
                s.path_w = self.path_w;
                s.path_h = self.path_h;
                s.geometry = GEOM_PATH;
            }
            return;
        }
        if s.path.is_null() || (*s.path).len > 20000 {
            return;
        }
        let push = |st: SlidePathStep| glib::g_array_append_vals(s.path, (&st as *const SlidePathStep).cast(), 1);
        if local == b"close" {
            push(SlidePathStep { op: PATH_CLOSE, x: [0.0; 3], y: [0.0; 3] });
        } else if local == b"pt" {
            let (x, y) = (a.num(c"x", 0.0), a.num(c"y", 0.0));
            match self.up(1) {
                b"moveTo" => {
                    push(SlidePathStep { op: PATH_MOVE, x: [x, 0.0, 0.0], y: [y, 0.0, 0.0] });
                }
                b"lnTo" => {
                    push(SlidePathStep { op: PATH_LINE, x: [x, 0.0, 0.0], y: [y, 0.0, 0.0] });
                }
                b"cubicBezTo" => {
                    // Three points make one curve
                    let n = (*s.path).len as usize;
                    let last = if n > 0 { (*s.path).data.cast::<SlidePathStep>().add(n - 1) } else { null_mut() };
                    let filled = self.bez_filled;
                    if last.is_null() || (*last).op != PATH_CURVE || filled == 3 {
                        push(SlidePathStep { op: PATH_CURVE, x: [x; 3], y: [y; 3] });
                        self.bez_filled = 1;
                    } else {
                        for k in filled..3 {
                            (*last).x[k] = x;
                            (*last).y[k] = y;
                        }
                        self.bez_filled = filled + 1;
                    }
                }
                _ => {}
            }
        }
    }

    unsafe fn end_shape(&mut self) {
        let s = self.cur;
        self.cur = null_mut();
        self.ls = null_mut();
        self.para = null_mut();
        self.run = null_mut();
        self.cell = null_mut();
        self.row = null_mut();
        if (*s).hidden != 0 {
            // A colour of the shape stays the target of later modifiers
            // inside colours the parser skips (hslClr...): the old C wrote
            // them into the freed shape
            self.color = null_mut();
            pshape_free(s.cast());
            return;
        }
        glib::g_ptr_array_add((*self.tree).shapes, s.cast());
    }
}

fn preset_geometry(prst: Option<&[u8]>) -> c_int {
    const MAP: [(&[u8], c_int); 21] = [
        (b"rect", GEOM_RECT),
        (b"roundRect", GEOM_ROUND_RECT),
        (b"ellipse", GEOM_ELLIPSE),
        (b"line", GEOM_LINE),
        (b"straightConnector1", GEOM_LINE),
        (b"triangle", GEOM_TRIANGLE),
        (b"rtTriangle", GEOM_RIGHT_TRIANGLE),
        (b"diamond", GEOM_DIAMOND),
        (b"parallelogram", GEOM_PARALLELOGRAM),
        (b"hexagon", GEOM_HEXAGON),
        (b"rightArrow", GEOM_RIGHT_ARROW),
        (b"leftArrow", GEOM_LEFT_ARROW),
        (b"upArrow", GEOM_UP_ARROW),
        (b"downArrow", GEOM_DOWN_ARROW),
        (b"chevron", GEOM_CHEVRON),
        (b"homePlate", GEOM_PENTAGON),
        (b"flowChartProcess", GEOM_RECT),
        (b"flowChartAlternateProcess", GEOM_ROUND_RECT),
        (b"flowChartDecision", GEOM_DIAMOND),
        (b"snip1Rect", GEOM_RECT),
        (b"round2SameRect", GEOM_ROUND_RECT),
    ];
    MAP.iter().find(|(n, _)| Some(*n) == prst).map_or(GEOM_RECT, |m| m.1)
}

fn decodable_picture(part: &[u8]) -> bool {
    const EXTS: [&[u8]; 9] = [b".png", b".jpg", b".jpeg", b".gif", b".bmp", b".tif", b".tiff", b".webp", b".svg"];
    match part.iter().rposition(|&c| c == b'.') {
        Some(dot) => EXTS.iter().any(|e| part[dot..].eq_ignore_ascii_case(e)),
        None => false,
    }
}

/// Paragraph / list level properties of a pPr or lvlNpPr element
unsafe fn start_paragraph_props(ls: &mut LevelStyle, a: Attrs) {
    if let Some(v) = a.strtod(c"marL") {
        ls.marl = v / EMU_PER_PT;
        ls.set |= LS_MARL;
    }
    if let Some(v) = a.strtod(c"indent") {
        ls.indent = v / EMU_PER_PT;
        ls.set |= LS_INDENT;
    }
    if let Some(v) = a.get(c"algn") {
        ls.align = match v {
            b"ctr" => SLIDE_ALIGN_CENTER,
            b"r" => SLIDE_ALIGN_RIGHT,
            b"just" | b"dist" => SLIDE_ALIGN_JUSTIFY,
            _ => SLIDE_ALIGN_LEFT,
        };
        ls.set |= LS_ALIGN;
    }
}

/// Character properties of an rPr, defRPr or endParaRPr element
unsafe fn start_run_props(ls: &mut LevelStyle, a: Attrs) {
    if let Some(v) = a.strtod(c"sz") {
        ls.size = v / 100.0;
        ls.set |= LS_SIZE;
    }
    if let Some(v) = a.get(c"b") {
        ls.bold = matches!(v, b"1" | b"true") as Gboolean;
        ls.set |= LS_BOLD;
    }
    if let Some(v) = a.get(c"i") {
        ls.italic = matches!(v, b"1" | b"true") as Gboolean;
        ls.set |= LS_ITALIC;
    }
    if let Some(v) = a.get(c"u") {
        ls.underline = (v != b"none") as Gboolean;
        ls.set |= LS_UNDERLINE;
    }
    if let Some(v) = a.get(c"strike") {
        ls.strike = (v != b"noStrike") as Gboolean;
        ls.set |= LS_STRIKE;
    }
    if let Some(b) = a.strtod(c"baseline") {
        ls.baseline = if b > 0.0 {
            1
        } else if b < 0.0 {
            -1
        } else {
            0
        };
        ls.set |= LS_BASELINE;
    }
}

unsafe extern "C" fn tree_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let p = &mut *data.cast::<Parse>();
    let a = Attrs { names, values };
    let local = local(name);
    if p.stack.len() + p.extra >= MAX_DEPTH {
        p.extra += 1;
        return;
    }
    p.stack.push(local.to_vec());
    if p.inside(b"Fallback") || p.inside(b"extLst") || p.inside(b"notesStyle") {
        return;
    }
    let s = p.cur;

    // Master: colour map and text styles; layout: showMasterSp
    if local == b"clrMap" && p.up(1) == b"sldMaster" {
        for i in 0..C_COUNT {
            if let Some(v) = a.get(MAP_NAMES[i]) {
                for (k, n) in SCHEME_NAMES.iter().enumerate() {
                    if v == *n {
                        (*p.tree).clr_map[i] = k as c_int;
                    }
                }
            }
        }
        return;
    }
    if (local == b"sldLayout" || local == b"sld") && !a.raw(c"showMasterSp").is_null() {
        (*p.tree).show_master_sp = !matches!(a.get(c"showMasterSp"), Some(b"0" | b"false")) as Gboolean;
        return;
    }
    if local.starts_with(b"lvl") && local.ends_with(b"pPr") && local.len() > 3 && (b'1'..=b'9').contains(&local[3]) {
        let lvl = (local[3] - b'1') as usize;
        p.ls = match p.up(1) {
            b"titleStyle" => &mut (*p.tree).styles[KIND_TITLE][lvl],
            b"bodyStyle" => &mut (*p.tree).styles[KIND_BODY][lvl],
            b"otherStyle" => &mut (*p.tree).styles[KIND_OTHER][lvl],
            b"lstStyle" if !s.is_null() && p.cell.is_null() => &mut (*s).lst[lvl],
            _ => null_mut(),
        };
        if let Some(ls) = p.ls.as_mut() {
            start_paragraph_props(ls, a);
        }
        return;
    }
    if local == b"bgPr" || local == b"bgRef" {
        p.stops = 0;
        if local == b"bgRef" {
            (*p.tree).has_bg = 1;
        }
    }
    if p.start_color(local, a) {
        return;
    }
    if matches!(local, b"lumMod" | b"lumOff" | b"tint" | b"shade") {
        p.start_color_modifier(local, a);
        return;
    }
    if !p.ls.is_null() && p.start_text_style(local, a) {
        return;
    }
    if local == b"blip" && p.inside(b"bgPr") {
        let pic = p.read_picture(a.raw(c"embed"));
        if !pic.is_null() {
            if !(*p.tree).bg_picture.is_null() {
                g_bytes_unref((*p.tree).bg_picture);
            }
            (*p.tree).bg_picture = pic;
            (*p.tree).has_bg = 1;
        }
        return;
    }

    let Some(s) = s.as_mut() else {
        match local {
            b"sp" | b"pic" | b"cxnSp" | b"graphicFrame" => p.start_shape(local),
            b"grpSp" => {
                p.gx = [0.0; 4];
                p.gy = [0.0; 4];
            }
            b"off" | b"ext" | b"chOff" | b"chExt" => p.start_xfrm_child(local, a),
            _ => {}
        }
        return;
    };

    // Inside a shape
    let sh = &mut *s.shape;
    match local {
        b"cNvPr" => s.hidden = a.flag(c"hidden") as Gboolean,
        b"ph" => {
            s.is_ph = 1;
            glib::g_free(s.ph_type.cast());
            s.ph_type = glib::g_strdup(a.raw(c"type"));
            s.ph_idx = glib::c_int_of(a.num(c"idx", -1.0));
        }
        b"xfrm" => {
            sh.rotation = a.num(c"rot", 0.0) / 60000.0;
            sh.flip_h = a.flag(c"flipH") as Gboolean;
            sh.flip_v = a.flag(c"flipV") as Gboolean;
        }
        b"off" | b"ext" => {
            if p.up(1) == b"xfrm" {
                p.start_xfrm_child(local, a);
            }
        }
        b"prstGeom" => sh.geometry = preset_geometry(a.get(c"prst")),
        b"path" | b"pt" | b"close" if p.inside(b"custGeom") => p.start_path_element(local, a),
        b"noFill" => {
            if p.up(1) == b"spPr" {
                sh.fill = SLIDE_NO_COLOR;
                s.fill_set = 1;
            } else if p.up(1) == b"ln" {
                sh.line = SLIDE_NO_COLOR;
                s.line_set = 1;
            }
        }
        b"ln" if p.up(1) == b"spPr" => sh.line_width = a.num(c"w", 9525.0) / EMU_PER_PT,
        b"gradFill" => p.stops = 0,
        b"lin" if p.inside(b"gradFill") && p.up(2) == b"spPr" => sh.gradient_angle = a.num(c"ang", 0.0) / 60000.0,
        b"blip" => {
            let pic = p.read_picture(a.raw(c"embed"));
            if !pic.is_null() {
                if !sh.picture.is_null() {
                    g_bytes_unref(sh.picture);
                }
                sh.picture = pic;
            }
        }
        b"graphicData" => {
            let uri = a.get(c"uri");
            let has = |w: &[u8]| uri.is_some_and(|u| u.windows(w.len()).any(|x| x == w));
            s.label = if has(b"chart") {
                c"Chart".as_ptr()
            } else if has(b"diagram") {
                c"Diagram".as_ptr()
            } else {
                null()
            };
        }
        b"tbl" | b"tblPr" | b"tableStyleId" | b"gridCol" | b"tr" | b"tc" | b"tcPr" => p.start_table_element(local, a),
        b"bodyPr" if p.cell.is_null() => p.start_body_props(a),
        b"normAutofit" if p.cell.is_null() => {
            s.body.font_scale = a.num(c"fontScale", 100000.0) / 100000.0;
            s.body.set |= B_SCALE;
        }
        b"p" if p.up(1) == b"txBody" => {
            let para = glib::g_malloc0(std::mem::size_of::<RawPara>()).cast::<RawPara>();
            (*para).runs = glib::g_ptr_array_new_with_free_func(Some(raw_run_free));
            glib::g_ptr_array_add(if p.cell.is_null() { s.paras } else { (*p.cell).paras }, para.cast());
            p.para = para;
            p.ls = &mut (*para).ppr;
        }
        b"pPr" if !p.para.is_null() => {
            (*p.para).lvl = glib::c_int_of(a.num(c"lvl", 0.0)).clamp(0, MAX_LEVELS as c_int - 1);
            p.ls = &mut (*p.para).ppr;
            start_paragraph_props(&mut *p.ls, a);
        }
        b"r" | b"fld" if !p.para.is_null() => {
            let run = glib::g_malloc0(std::mem::size_of::<RawRun>()).cast::<RawRun>();
            (*run).text = glib::g_strdup(c"".as_ptr());
            glib::g_ptr_array_add((*p.para).runs, run.cast());
            p.run = run;
            p.ls = &mut (*run).rpr;
        }
        b"rPr" if !p.run.is_null() => {
            p.ls = &mut (*p.run).rpr;
            start_run_props(&mut *p.ls, a);
        }
        b"endParaRPr" if !p.para.is_null() => {
            p.ls = &mut (*p.para).end;
            start_run_props(&mut *p.ls, a);
        }
        b"br" if !p.para.is_null() => {
            let br = glib::g_malloc0(std::mem::size_of::<RawRun>()).cast::<RawRun>();
            glib::g_ptr_array_add((*p.para).runs, br.cast());
            p.run = null_mut();
            p.ls = &mut (*br).rpr;
        }
        b"t" if !p.run.is_null() => p.in_t = true,
        _ => {}
    }
}

unsafe extern "C" fn tree_end(_ctx: *mut c_void, _name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let p = &mut *data.cast::<Parse>();
    if p.stack.len() + p.extra > MAX_DEPTH {
        p.extra -= 1;
        return;
    }
    let Some(local) = p.stack.pop() else { return };
    if !p.cur.is_null() && p.stack.len() + 1 == p.cur_depth {
        p.end_shape();
    } else if local == b"grpSpPr" && p.up(0) == b"grpSp" && p.cur.is_null() {
        // The group's child space mapped onto its box
        let t = p.xform();
        let rx = if p.gx[3] > 0.0 && p.gx[1] > 0.0 { p.gx[1] / p.gx[3] } else { 1.0 };
        let ry = if p.gy[3] > 0.0 && p.gy[1] > 0.0 { p.gy[1] / p.gy[3] } else { 1.0 };
        // In the order of gcc's registers (NaNs keep their sign as in C)
        p.xforms.push(Xform {
            sx: mul_c(t.sx, rx),
            sy: mul_c(t.sy, ry),
            tx: add_c(mul_c(sub_c(p.gx[0], mul_c(p.gx[2], rx)), t.sx), t.tx),
            ty: add_c(mul_c(sub_c(p.gy[0], mul_c(p.gy[2], ry)), t.sy), t.ty),
        });
    } else if local == b"grpSp" && p.xforms.len() > 1 {
        p.xforms.pop();
    } else if local == b"t" {
        p.in_t = false;
    } else if local == b"r" || local == b"fld" {
        p.run = null_mut();
        p.ls = if p.para.is_null() { null_mut() } else { &mut (*p.para).ppr };
    } else if local == b"rPr" || local == b"endParaRPr" || local == b"br" {
        p.ls = if !p.run.is_null() {
            &mut (*p.run).rpr
        } else if !p.para.is_null() {
            &mut (*p.para).ppr
        } else {
            null_mut()
        };
    } else if local == b"p" {
        p.para = null_mut();
        p.ls = null_mut();
    } else if local.starts_with(b"lvl") && local.ends_with(b"pPr") {
        p.ls = null_mut();
    } else if local == b"tc" {
        p.cell = null_mut();
    } else if local == b"tr" {
        p.row = null_mut();
    } else if local == b"solidFill" || local == b"gs" {
        p.color = null_mut();
    }
}

unsafe extern "C" fn tree_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _error: *mut *mut c_void) {
    let p = &mut *data.cast::<Parse>();
    let Some(run) = p.run.as_mut() else { return };
    let old = cstr(run.text).unwrap_or_default();
    if p.in_t && old.len() < 65536 {
        let bytes: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
        // %.*s stops at a NUL
        let joined = [old, glib::until_nul(bytes)].concat();
        glib::g_free(run.text.cast());
        run.text = glib::strdup(&joined);
    }
}

static TREE_PARSER: GMarkupParser = GMarkupParser { start_element: Some(tree_start), end_element: Some(tree_end), text: Some(tree_text), ..GMarkupParser::NONE };

/// # Safety
/// `zip` is a ZipReader; `part` a C string; `theme` a PptxTheme; `master`
/// NULL or a tree of pptx_tree_read()
#[no_mangle]
pub unsafe extern "C" fn pptx_tree_read(zip: *mut ZipReader, part: *const c_char, theme: *const PptxTheme, master: *const PptxTree) -> *mut PptxTree {
    let t = glib::g_malloc0(std::mem::size_of::<PptxTree>()).cast::<PptxTree>();
    (*t).shapes = glib::g_ptr_array_new_with_free_func(Some(pshape_free));
    (*t).bg = 0xFFFFFF;
    (*t).bg_end = SLIDE_NO_COLOR;
    (*t).show_master_sp = 1;
    (*t).clr_map = match master.as_ref() {
        Some(m) => m.clr_map,
        None => std::array::from_fn(|i| i as c_int),
    };
    let mut p = Parse {
        zip,
        rels: zip_xml_relationships(zip.cast(), part),
        theme,
        tree: t,
        stack: Vec::new(),
        extra: 0,
        xforms: vec![Xform { sx: 1.0 / EMU_PER_PT, sy: 1.0 / EMU_PER_PT, tx: 0.0, ty: 0.0 }],
        gx: [0.0; 4],
        gy: [0.0; 4],
        cur: null_mut(),
        cur_depth: 0,
        ls: null_mut(),
        para: null_mut(),
        run: null_mut(),
        in_t: false,
        color: null_mut(),
        stops: 0,
        path_w: 0.0,
        path_h: 0.0,
        cell: null_mut(),
        row: null_mut(),
        bez_filled: 0,
    };
    zip_xml_parse(zip.cast(), part, MAX_PART, 1, &TREE_PARSER, (&mut p as *mut Parse).cast(), null_mut());
    if !p.cur.is_null() {
        p.end_shape();
    }
    glib::g_hash_table_destroy(p.rels);
    t
}

/// # Safety
/// `tree` is NULL or a tree of pptx_tree_read()
#[no_mangle]
pub unsafe extern "C" fn pptx_tree_free(tree: *mut PptxTree) {
    let Some(t) = tree.as_mut() else { return };
    g_ptr_array_free(t.shapes, 1);
    if !t.bg_picture.is_null() {
        g_bytes_unref(t.bg_picture);
    }
    for kind in &mut t.styles {
        for ls in kind {
            pptx_ls_clear(ls);
        }
    }
    glib::g_free(tree.cast());
}
