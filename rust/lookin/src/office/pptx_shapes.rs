//! DrawingML of PowerPoint presentations (office/pptx_shapes.rs): the
//! shape trees of masters, layouts, slides and notes read from their XML
//! into the structs of pptx_build.rs, which builds the slides. The theme
//! and colours are in pptx_theme.rs.

#![forbid(unsafe_code)]

use crate::formats::metafile;
use crate::formats::zip_reader::ZipReader;
use crate::glib::{self, MarkupFlow, MarkupHandler};
use crate::office::chart_svg::chart_read;
use crate::office::pptx_build::PlaceKind;
use crate::office::pptx_build::{
    LevelStyle, PShape, PptxTheme, PptxTree, RawCell, RawPara, RawRun, C_COUNT, C_DK1, MAX_LEVELS,
};
use crate::office::pptx_theme::{
    add_c, change_luminance, clamp_c, local, mul_c, parse_color, pptx_tint, shade, sub_c, u32_of, Attrs, BodySet,
    LevelSet, SCHEME_NAMES,
};
use crate::office::slide_render::Anchor;
use crate::office::slide_render::Geom;
use crate::office::slide_render::PathOp;
use crate::office::slide_render::SlidePathStep;
use crate::preview::preview_doc::Align;
use std::collections::HashMap;

const MAX_PART: usize = 32 * 1024 * 1024;
const MAX_PICTURE: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 96;
const EMU_PER_PT: f64 = 12700.0;
use crate::office::slide_render::SLIDE_NO_COLOR;

// SlideAlign, SlideAnchor, SlideGeometry, SlidePathOp (slide_render.rs)

/// Logical colours of the colour map, in the order of SCHEME_NAMES for the
/// last eight
const MAP_NAMES: [&[u8]; C_COUNT] = [
    b"tx1",
    b"bg1",
    b"tx2",
    b"bg2",
    b"accent1",
    b"accent2",
    b"accent3",
    b"accent4",
    b"accent5",
    b"accent6",
    b"hlink",
    b"folHlink",
];

// ---- Shape tree parser ----

/// points = t + EMU * s
#[derive(Clone, Copy)]
struct Xform {
    sx: f64,
    sy: f64,
    tx: f64,
    ty: f64,
}

/// A table of the shape being read: its rows, or rows a later tbl element
/// replaced (PShape.old_tables)
#[derive(Clone, Copy, PartialEq)]
enum Table {
    Live,
    Old(usize),
}

#[derive(Clone, Copy)]
struct RowAt {
    table: Table,
    r: usize,
}

#[derive(Clone, Copy)]
struct CellAt {
    table: Table,
    r: usize,
    c: usize,
}

/// A paragraph of the shape: of its text body, or of a cell
#[derive(Clone, Copy)]
enum ParaAt {
    Shape(usize),
    Cell(CellAt, usize),
}

#[derive(Clone, Copy)]
struct RunAt {
    para: ParaAt,
    i: usize,
}

/// Where text properties go
#[derive(Clone, Copy)]
enum LsAt {
    /// tree.styles[kind][level]
    Style(usize, usize),
    /// the shape's list style
    Lst(usize),
    Ppr(ParaAt),
    End(ParaAt),
    Rpr(RunAt),
}

#[derive(Clone, Copy)]
enum ShapeAt {
    /// the shape being read
    Cur,
    Tree(usize),
}

/// Where a colour goes
#[derive(Clone, Copy)]
enum ColorAt {
    LsColor(ShapeAt, LsAt),
    LsBullet(ShapeAt, LsAt),
    Fill(ShapeAt),
    FillEnd(ShapeAt),
    Line(ShapeAt),
    CellFill(ShapeAt, CellAt),
    RefFill(ShapeAt),
    RefLine(ShapeAt),
    RefFont(ShapeAt),
    Bg,
    BgEnd,
}

impl Table {
    fn detach(&mut self, k: usize) {
        if *self == Table::Live {
            *self = Table::Old(k);
        }
    }
}

impl ParaAt {
    fn detach(&mut self, k: usize) {
        if let ParaAt::Cell(c, _) = self {
            c.table.detach(k);
        }
    }
}

impl LsAt {
    fn detach(&mut self, k: usize) {
        match self {
            LsAt::Ppr(p) | LsAt::End(p) => p.detach(k),
            LsAt::Rpr(r) => r.para.detach(k),
            LsAt::Style(..) | LsAt::Lst(_) => {}
        }
    }
}

impl PShape {
    fn rows_mut(&mut self, t: Table) -> Option<&mut Vec<Vec<RawCell>>> {
        match t {
            Table::Live => self.rows.as_mut(),
            Table::Old(k) => self.old_tables.get_mut(k),
        }
    }

    fn last_cell(&mut self, at: CellAt) -> Option<&mut RawCell> {
        self.rows_mut(at.table)?.get_mut(at.r)?.get_mut(at.c)
    }

    fn last_para(&mut self, at: ParaAt) -> Option<&mut RawPara> {
        match at {
            ParaAt::Shape(i) => self.paras.get_mut(i),
            ParaAt::Cell(c, i) => self.last_cell(c)?.paras.get_mut(i),
        }
    }

    fn last_run(&mut self, at: RunAt) -> Option<&mut RawRun> {
        self.last_para(at.para)?.runs.get_mut(at.i)
    }
}

impl PptxTree {
    fn current_shape<'b>(&'b mut self, cur: &'b mut Option<PShape>, at: ShapeAt) -> Option<&'b mut PShape> {
        match at {
            ShapeAt::Cur => cur.as_mut(),
            ShapeAt::Tree(i) => self.shapes.get_mut(i),
        }
    }

    /// The text properties at a place
    fn level_style<'b>(
        &'b mut self,
        cur: &'b mut Option<PShape>,
        shape: ShapeAt,
        at: LsAt,
    ) -> Option<&'b mut LevelStyle> {
        if let LsAt::Style(k, l) = at {
            return Some(&mut self.styles[k][l]);
        }
        let s = self.current_shape(cur, shape)?;
        match at {
            LsAt::Style(..) => None,
            LsAt::Lst(l) => Some(&mut s.lst[l]),
            LsAt::Ppr(p) => Some(&mut s.last_para(p)?.ppr),
            LsAt::End(p) => Some(&mut s.last_para(p)?.end),
            LsAt::Rpr(r) => Some(&mut s.last_run(r)?.rpr),
        }
    }
}

struct Parse<'a> {
    zip: &'a ZipReader,
    rels: HashMap<Vec<u8>, Vec<u8>>,
    theme: &'a PptxTheme,
    tree: PptxTree,
    /// open elements, by local name (MAX_DEPTH at most)
    stack: Vec<Vec<u8>>,
    /// elements open past MAX_DEPTH
    extra: usize,
    /// groups
    xforms: Vec<Xform>,
    /// group xfrm being read: off, ext, chOff, chExt
    gx: [f64; 4],
    gy: [f64; 4],
    cur: Option<PShape>,
    cur_depth: usize,
    /// receiving text properties (in the shape being read)
    ls: Option<LsAt>,
    para: Option<ParaAt>,
    run: Option<RunAt>,
    in_t: bool,
    /// last colour written (for its modifiers)
    color: Option<ColorAt>,
    /// gradient stops seen
    stops: i32,
    path_w: f64,
    path_h: f64,
    cell: Option<CellAt>,
    row: Option<RowAt>,
    /// points of the curve being read
    bez_filled: usize,
}

impl Parse<'_> {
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

    fn cur(&mut self) -> &mut PShape {
        self.cur.as_mut().expect("a shape being read")
    }

    fn ls(&mut self) -> Option<&mut LevelStyle> {
        let at = self.ls?;
        self.tree.level_style(&mut self.cur, ShapeAt::Cur, at)
    }

    fn scheme_color(&self, val: Option<&[u8]>) -> u32 {
        let Some(val) = val else { return 0 };
        let theme = self.theme;
        for i in 0..C_COUNT {
            if val == MAP_NAMES[i] {
                return theme.colors[self.tree.clr_map[i] as usize];
            }
            if val == SCHEME_NAMES[i] {
                return theme.colors[i];
            }
        }
        theme.colors[C_DK1]
    }

    /// Where a colour element writes, from the elements around it
    fn color_target(&mut self) -> Option<ColorAt> {
        let parent = self.up(1).to_vec();
        let gp = self.up(2).to_vec();
        let has = self.cur.is_some();
        let cur = ShapeAt::Cur;
        let mut target = None;
        if parent == b"solidFill" {
            if matches!(&gp[..], b"rPr" | b"defRPr" | b"endParaRPr") && self.ls.is_some() {
                target = self.ls.map(|ls| ColorAt::LsColor(cur, ls));
            } else if gp == b"ln" && has {
                target = Some(ColorAt::Line(cur));
                self.cur().line_set = true;
            } else if gp == b"spPr" && has {
                target = Some(ColorAt::Fill(cur));
                self.cur().fill_set = true;
            } else if gp == b"bgPr" {
                target = Some(ColorAt::Bg);
                self.tree.has_bg = true;
            } else if gp == b"tcPr" && self.cell.is_some() {
                target = self.cell.map(|c| ColorAt::CellFill(cur, c));
            }
        } else if parent == b"gs" {
            let owner = self.up(4).to_vec();
            let first = self.stops == 0;
            self.stops += 1;
            if owner == b"spPr" && has {
                target = Some(if first { ColorAt::Fill(cur) } else { ColorAt::FillEnd(cur) });
                self.cur().fill_set = true;
            } else if owner == b"bgPr" {
                target = Some(if first { ColorAt::Bg } else { ColorAt::BgEnd });
                self.tree.has_bg = true;
            }
        } else if parent == b"buClr" && self.ls.is_some() {
            target = self.ls.map(|ls| ColorAt::LsBullet(cur, ls));
        } else if has && parent == b"fillRef" {
            target = Some(ColorAt::RefFill(cur));
        } else if has && parent == b"lnRef" {
            target = Some(ColorAt::RefLine(cur));
        } else if has && parent == b"fontRef" {
            target = Some(ColorAt::RefFont(cur));
        } else if parent == b"bgRef" {
            target = Some(ColorAt::Bg);
            self.tree.has_bg = true;
        }
        target
    }

    /// The colour at a place, and the flags with the bit to set
    fn color_slot(&mut self, at: ColorAt) -> Option<(&mut u32, Option<(&mut LevelSet, LevelSet)>)> {
        let (tree, cur) = (&mut self.tree, &mut self.cur);
        match at {
            ColorAt::Bg => Some((&mut tree.bg, None)),
            ColorAt::BgEnd => Some((&mut tree.bg_end, None)),
            ColorAt::LsColor(sh, ls) => {
                tree.level_style(cur, sh, ls).map(|l| (&mut l.color, Some((&mut l.set, LevelSet::COLOR))))
            }
            ColorAt::LsBullet(sh, ls) => {
                tree.level_style(cur, sh, ls).map(|l| (&mut l.bullet_color, Some((&mut l.set, LevelSet::BULLET_COLOR))))
            }
            ColorAt::Fill(sh) => tree.current_shape(cur, sh).map(|s| (&mut s.shape.fill, None)),
            ColorAt::FillEnd(sh) => tree.current_shape(cur, sh).map(|s| (&mut s.shape.fill_end, None)),
            ColorAt::Line(sh) => tree.current_shape(cur, sh).map(|s| (&mut s.shape.line, None)),
            ColorAt::CellFill(sh, c) => {
                tree.current_shape(cur, sh).and_then(|s| s.last_cell(c)).map(|c| (&mut c.fill, None))
            }
            ColorAt::RefFill(sh) => tree.current_shape(cur, sh).map(|s| (&mut s.ref_fill, None)),
            ColorAt::RefLine(sh) => tree.current_shape(cur, sh).map(|s| (&mut s.ref_line, None)),
            ColorAt::RefFont(sh) => tree.current_shape(cur, sh).map(|s| (&mut s.ref_font, None)),
        }
    }

    fn start_color(&mut self, local: &[u8], a: Attrs) -> bool {
        const PRESET: [(&[u8], u32); 8] = [
            (b"black", 0x000000),
            (b"white", 0xFFFFFF),
            (b"red", 0xFF0000),
            (b"green", 0x008000),
            (b"blue", 0x0000FF),
            (b"yellow", 0xFFFF00),
            (b"gray", 0x808080),
            (b"orange", 0xFFA500),
        ];
        let rgb = match local {
            b"srgbClr" => parse_color(a.get(b"val")),
            b"schemeClr" => Some(self.scheme_color(a.get(b"val"))),
            b"sysClr" => parse_color(a.get(b"lastClr")),
            b"scrgbClr" => {
                let c = |k: &[u8]| u32_of(clamp_c(a.num(k, 0.0) / 100000.0 * 255.0, 0.0, 255.0));
                Some((c(b"r") << 16) | (c(b"g") << 8) | c(b"b"))
            }
            b"prstClr" => {
                let v = a.get(b"val");
                Some(PRESET.iter().rev().find(|(n, _)| Some(*n) == v).map_or(0, |p| p.1))
            }
            _ => return false,
        };
        let target = self.color_target();
        self.color = None;
        if let (Some(at), Some(rgb)) = (target, rgb) {
            if let Some((value, set)) = self.color_slot(at) {
                *value = rgb;
                if let Some((set, bit)) = set {
                    *set |= bit;
                }
                self.color = Some(at);
            }
        }
        true
    }

    fn start_color_modifier(&mut self, local: &[u8], a: Attrs) {
        let Some(at) = self.color else { return };
        let v = a.num(b"val", 100000.0) / 100000.0;
        let Some((c, _)) = self.color_slot(at) else { return };
        match local {
            b"lumMod" => *c = change_luminance(*c, v, 0.0),
            b"lumOff" => *c = change_luminance(*c, 1.0, v),
            b"tint" => *c = pptx_tint(*c, v),
            b"shade" => *c = shade(*c, v),
            _ => {}
        }
    }

    fn read_picture(&self, rid: Option<&[u8]>) -> Option<::glib::Bytes> {
        let part = self.rels.get(rid?)?;
        if !decodable_picture(part) {
            return None;
        }
        self.zip.read(part, MAX_PICTURE).ok().and_then(|d| metafile::decodable(part, d)).map(::glib::Bytes::from_owned)
    }

    /// The chart of a graphic frame as a picture of its size
    fn draw_chart(&mut self, rid: Option<&[u8]>) -> Option<::glib::Bytes> {
        let part = self.rels.get(rid?)?;
        let chart = chart_read(self.zip, part, self.theme)?;
        let theme = self.theme;
        let (w, h) = (self.cur().shape.w, self.cur().shape.h);
        let (w, h) = if w > 0.0 && h > 0.0 { (w, h) } else { (480.0, 270.0) };
        Some(::glib::Bytes::from_owned(chart.to_svg(theme, w, h, 2.0)))
    }

    /// Text style elements inside a pPr / lvlNpPr / rPr (ls receives them)
    fn start_text_style(&mut self, local: &[u8], a: Attrs) -> bool {
        let up1 = self.up(1).to_vec();
        let theme = self.theme;
        let Some(ls) = self.ls() else { return false };
        match local {
            b"defRPr" | b"rPr" => ls.start_run_props(a),
            b"latin" if !matches!(&up1[..], b"rPr" | b"defRPr" | b"endParaRPr") => return false,
            b"latin" => {
                if let Some(font) = theme.theme_font(a.get(b"typeface")) {
                    ls.font = Some(font);
                    ls.set |= LevelSet::FONT;
                }
            }
            b"buNone" => {
                ls.bullet = None;
                ls.set |= LevelSet::BULLET;
            }
            b"buChar" => {
                ls.bullet = a.get(b"char").map(<[u8]>::to_vec);
                ls.set |= LevelSet::BULLET;
            }
            b"buAutoNum" => {
                let ty = a.get(b"type").unwrap_or(b"arabicPeriod");
                ls.bullet = Some([b"#", ty].concat());
                ls.set |= LevelSet::BULLET;
            }
            b"buFont" => {
                ls.bullet_font = theme.theme_font(a.get(b"typeface"));
                ls.set |= LevelSet::BULLET_FONT;
            }
            b"buSzPct" => {
                ls.bullet_scale = a.num(b"val", 100000.0) / 100000.0;
                ls.set |= LevelSet::BULLET_SCALE;
            }
            b"spcPts" | b"spcPct" => {
                let pts = local == b"spcPts";
                let v = a.num(b"val", 0.0) / if pts { 100.0 } else { 100000.0 };
                match &up1[..] {
                    b"spcBef" => {
                        ls.before = if pts { v } else { -v };
                        ls.set |= LevelSet::BEFORE;
                    }
                    b"spcAft" => {
                        ls.after = if pts { v } else { -v };
                        ls.set |= LevelSet::AFTER;
                    }
                    b"lnSpc" if !pts => {
                        ls.line = v;
                        ls.set |= LevelSet::LINE;
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    fn start_xfrm_child(&mut self, local: &[u8], a: Attrs) {
        let off = local == b"off" || local == b"chOff";
        let x = a.num(if off { b"x" } else { b"cx" }, 0.0);
        let y = a.num(if off { b"y" } else { b"cy" }, 0.0);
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
        if self.cur.is_none() || k > 1 {
            return;
        }
        let t = self.xform();
        let ps = self.cur();
        let s = &mut ps.shape;
        // The product first, as gcc computes t + x * s
        if k == 0 {
            s.x = add_c(mul_c(x, t.sx), t.tx);
            s.y = add_c(mul_c(y, t.sy), t.ty);
        } else {
            s.w = mul_c(x, t.sx);
            s.h = mul_c(y, t.sy);
        }
        ps.has_xfrm = true;
    }

    fn start_shape(&mut self, local: &[u8]) {
        let mut s = PShape::default();
        if local == b"cxnSp" {
            s.shape.geometry = Geom::Line;
        }
        self.cur = Some(s);
        self.cur_depth = self.stack.len();
        self.stops = 0;
    }

    fn start_body_props(&mut self, a: Attrs) {
        let b = &mut self.cur().body;
        if let Some(v) = a.get(b"anchor") {
            b.anchor = match v {
                b"ctr" => Anchor::Middle,
                b"b" => Anchor::Bottom,
                _ => Anchor::Top,
            };
            b.set |= BodySet::ANCHOR;
        }
        for (key, bit, field) in [
            (&b"lIns"[..], BodySet::LEFT, &mut b.left),
            (b"tIns", BodySet::TOP, &mut b.top),
            (b"rIns", BodySet::RIGHT, &mut b.right),
            (b"bIns", BodySet::BOTTOM, &mut b.bottom),
        ] {
            if let Some(v) = a.strtod(key) {
                *field = v / EMU_PER_PT;
                b.set |= bit;
            }
        }
        if let Some(v) = a.get(b"wrap") {
            b.no_wrap = v == b"none";
            b.set |= BodySet::WRAP;
        }
    }

    /// A new tbl: the rows read so far stay apart, and what points into
    /// them follows them
    fn new_table(&mut self) {
        let s = self.cur.as_mut().expect("a shape being read");
        s.grid = Vec::new();
        s.heights = Vec::new();
        let Some(old) = s.rows.replace(Vec::new()) else { return };
        let k = s.old_tables.len();
        s.old_tables.push(old);
        if let Some(r) = &mut self.row {
            r.table.detach(k);
        }
        if let Some(c) = &mut self.cell {
            c.table.detach(k);
        }
        if let Some(p) = &mut self.para {
            p.detach(k);
        }
        if let Some(r) = &mut self.run {
            r.para.detach(k);
        }
        if let Some(ls) = &mut self.ls {
            ls.detach(k);
        }
        match &mut self.color {
            Some(ColorAt::LsColor(ShapeAt::Cur, ls) | ColorAt::LsBullet(ShapeAt::Cur, ls)) => ls.detach(k),
            Some(ColorAt::CellFill(ShapeAt::Cur, c)) => c.table.detach(k),
            _ => {}
        }
    }

    fn start_table_element(&mut self, local: &[u8], a: Attrs) {
        let xf = self.xform();
        match local {
            b"tbl" => self.new_table(),
            b"tblPr" => {
                let s = self.cur();
                s.first_row = a.flag(b"firstRow");
                s.band_rows = a.flag(b"bandRow");
            }
            b"tableStyleId" => self.cur().table_styled = true,
            b"gridCol" if self.cur().rows.is_some() => {
                let w = a.num(b"w", 0.0) * xf.sx;
                self.cur().grid.push(w);
            }
            b"tr" if self.cur().rows.as_ref().is_some_and(|r| r.len() < 512) => {
                let h = a.num(b"h", 0.0) * xf.sy;
                let s = self.cur();
                s.heights.push(h);
                let rows = s.rows.as_mut().expect("a table");
                rows.push(Vec::new());
                self.row = Some(RowAt { table: Table::Live, r: rows.len() - 1 });
            }
            b"tc" if self.row.is_some() => {
                let at = self.row.expect("a row");
                let cell = RawCell {
                    paras: Vec::new(),
                    fill: SLIDE_NO_COLOR,
                    col_span: u32_of(clamp_c(a.num(b"gridSpan", 1.0), 1.0, 64.0)),
                    row_span: u32_of(clamp_c(a.num(b"rowSpan", 1.0), 1.0, 512.0)),
                    merged: a.flag(b"hMerge") || a.flag(b"vMerge"),
                    anchor: Anchor::Top,
                };
                let Some(row) = self.cur().rows_mut(at.table).and_then(|rows| rows.get_mut(at.r)) else { return };
                row.push(cell);
                self.cell = Some(CellAt { table: at.table, r: at.r, c: row.len() - 1 });
            }
            b"tcPr" if self.cell.is_some() => {
                let at = self.cell.expect("a cell");
                let anchor = match a.get(b"anchor") {
                    Some(b"ctr") => Anchor::Middle,
                    Some(b"b") => Anchor::Bottom,
                    _ => Anchor::Top,
                };
                if let Some(c) = self.cur().last_cell(at) {
                    c.anchor = anchor;
                }
            }
            _ => {}
        }
    }

    fn start_path_element(&mut self, local: &[u8], a: Attrs) {
        if local == b"path" {
            self.path_w = a.num(b"w", 0.0);
            self.path_h = a.num(b"h", 0.0);
            let (w, h) = (self.path_w, self.path_h);
            let s = &mut self.cur().shape;
            if s.path.is_none() && w > 0.0 && h > 0.0 {
                s.path = Some(Vec::new());
                s.path_w = w;
                s.path_h = h;
                s.geometry = Geom::Path;
            }
            return;
        }
        let up1 = self.up(1).to_vec();
        let filled = self.bez_filled;
        let s = &mut self.cur.as_mut().expect("a shape being read").shape;
        let Some(path) = s.path.as_mut().filter(|p| p.len() <= 20000) else {
            return;
        };
        if local == b"close" {
            path.push(SlidePathStep { op: PathOp::Close, x: [0.0; 3], y: [0.0; 3] });
        } else if local == b"pt" {
            let (x, y) = (a.num(b"x", 0.0), a.num(b"y", 0.0));
            match &up1[..] {
                b"moveTo" => {
                    path.push(SlidePathStep { op: PathOp::Move, x: [x, 0.0, 0.0], y: [y, 0.0, 0.0] });
                }
                b"lnTo" => {
                    path.push(SlidePathStep { op: PathOp::Line, x: [x, 0.0, 0.0], y: [y, 0.0, 0.0] });
                }
                b"cubicBezTo" => {
                    // Three points make one curve
                    match path.last_mut() {
                        Some(last) if last.op == PathOp::Curve && filled != 3 => {
                            for k in filled..3 {
                                last.x[k] = x;
                                last.y[k] = y;
                            }
                            self.bez_filled = filled + 1;
                        }
                        _ => {
                            path.push(SlidePathStep { op: PathOp::Curve, x: [x; 3], y: [y; 3] });
                            self.bez_filled = 1;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn end_shape(&mut self) {
        let Some(s) = self.cur.take() else { return };
        self.ls = None;
        self.para = None;
        self.run = None;
        self.cell = None;
        self.row = None;
        if s.hidden {
            // A colour of the shape stays the target of later modifiers
            // inside colours the parser skips (hslClr...): the old C wrote
            // them into the freed shape
            self.color = None;
            return;
        }
        let i = self.tree.shapes.len();
        self.tree.shapes.push(s);
        // The last colour follows its shape into the tree
        if let Some(c) = &mut self.color {
            let sh = match c {
                ColorAt::LsColor(sh, _)
                | ColorAt::LsBullet(sh, _)
                | ColorAt::Fill(sh)
                | ColorAt::FillEnd(sh)
                | ColorAt::Line(sh)
                | ColorAt::CellFill(sh, _)
                | ColorAt::RefFill(sh)
                | ColorAt::RefLine(sh)
                | ColorAt::RefFont(sh) => sh,
                ColorAt::Bg | ColorAt::BgEnd => return,
            };
            if matches!(sh, ShapeAt::Cur) {
                *sh = ShapeAt::Tree(i);
            }
        }
    }

    /// A new paragraph of the shape or of its cell
    fn push_para(&mut self) -> ParaAt {
        let cell = self.cell;
        let s = self.cur();
        match cell.and_then(|c| s.last_cell(c).map(|cell| (c, cell))) {
            Some((c, cell)) => {
                cell.paras.push(RawPara::default());
                ParaAt::Cell(c, cell.paras.len() - 1)
            }
            None => {
                s.paras.push(RawPara::default());
                ParaAt::Shape(s.paras.len() - 1)
            }
        }
    }

    fn push_run(&mut self, para: ParaAt, run: RawRun) -> Option<RunAt> {
        let p = self.cur().last_para(para)?;
        p.runs.push(run);
        Some(RunAt { para, i: p.runs.len() - 1 })
    }

    /// An element inside the shape being read
    fn start_in_shape(&mut self, local: &[u8], a: Attrs) {
        match local {
            b"cNvPr" => self.cur().hidden = a.flag(b"hidden"),
            b"ph" => {
                let s = self.cur();
                s.is_ph = true;
                s.ph_type = a.get(b"type").map(<[u8]>::to_vec);
                s.ph_idx = glib::c_int_of(a.num(b"idx", -1.0));
            }
            b"xfrm" => {
                let sh = &mut self.cur().shape;
                sh.rotation = a.num(b"rot", 0.0) / 60000.0;
                sh.flip_h = a.flag(b"flipH");
                sh.flip_v = a.flag(b"flipV");
            }
            b"off" | b"ext" => {
                if self.up(1) == b"xfrm" {
                    self.start_xfrm_child(local, a);
                }
            }
            b"prstGeom" => self.cur().shape.geometry = preset_geometry(a.get(b"prst")),
            b"path" | b"pt" | b"close" if self.inside(b"custGeom") => self.start_path_element(local, a),
            b"noFill" => {
                let up1 = self.up(1).to_vec();
                let s = self.cur();
                if up1 == b"spPr" {
                    s.shape.fill = SLIDE_NO_COLOR;
                    s.fill_set = true;
                } else if up1 == b"ln" {
                    s.shape.line = SLIDE_NO_COLOR;
                    s.line_set = true;
                }
            }
            b"ln" if self.up(1) == b"spPr" => self.cur().shape.line_width = a.num(b"w", 9525.0) / EMU_PER_PT,
            b"gradFill" => self.stops = 0,
            b"lin" if self.inside(b"gradFill") && self.up(2) == b"spPr" => {
                self.cur().shape.gradient_angle = a.num(b"ang", 0.0) / 60000.0
            }
            b"blip" => {
                if let Some(pic) = self.read_picture(a.get(b"embed")) {
                    self.cur().shape.picture = Some(pic);
                }
            }
            b"graphicData" => {
                let uri = a.get(b"uri");
                let has = |w: &[u8]| uri.is_some_and(|u| u.windows(w.len()).any(|x| x == w));
                self.cur().label = if has(b"chart") {
                    Some(b"Chart")
                } else if has(b"diagram") {
                    Some(b"Diagram")
                } else {
                    None
                };
            }
            b"chart" if self.up(1) == b"graphicData" => {
                if let Some(pic) = self.draw_chart(a.get(b"id")) {
                    let cur = self.cur();
                    cur.shape.picture = Some(pic);
                    cur.label = None;
                }
            }
            b"tbl" | b"tblPr" | b"tableStyleId" | b"gridCol" | b"tr" | b"tc" | b"tcPr" => {
                self.start_table_element(local, a)
            }
            b"bodyPr" if self.cell.is_none() => self.start_body_props(a),
            b"normAutofit" if self.cell.is_none() => {
                let b = &mut self.cur().body;
                b.font_scale = a.num(b"fontScale", 100000.0) / 100000.0;
                b.set |= BodySet::SCALE;
            }
            b"p" if self.up(1) == b"txBody" => {
                let para = self.push_para();
                self.para = Some(para);
                self.ls = Some(LsAt::Ppr(para));
            }
            b"pPr" if self.para.is_some() => {
                let at = self.para.expect("a paragraph");
                if let Some(p) = self.cur().last_para(at) {
                    p.lvl = glib::c_int_of(a.num(b"lvl", 0.0)).clamp(0, MAX_LEVELS as i32 - 1);
                    p.ppr.start_paragraph_props(a);
                }
                self.ls = Some(LsAt::Ppr(at));
            }
            b"r" | b"fld" if self.para.is_some() => {
                let at = self.para.expect("a paragraph");
                self.run = self.push_run(at, RawRun { text: Some(Vec::new()), rpr: LevelStyle::default() });
                self.ls = self.run.map(LsAt::Rpr);
            }
            b"rPr" if self.run.is_some() => {
                let at = self.run.expect("a run");
                self.ls = Some(LsAt::Rpr(at));
                if let Some(ls) = self.ls() {
                    ls.start_run_props(a);
                }
            }
            b"endParaRPr" if self.para.is_some() => {
                let at = self.para.expect("a paragraph");
                self.ls = Some(LsAt::End(at));
                if let Some(ls) = self.ls() {
                    ls.start_run_props(a);
                }
            }
            b"br" if self.para.is_some() => {
                let at = self.para.expect("a paragraph");
                let br = self.push_run(at, RawRun::default());
                self.run = None;
                self.ls = br.map(LsAt::Rpr);
            }
            b"t" if self.run.is_some() => self.in_t = true,
            _ => {}
        }
    }
}

impl PptxTheme {
    /// A theme font for a typeface ("+mj-lt", "+mn-lt" or a name)
    fn theme_font(&self, face: Option<&[u8]>) -> Option<Vec<u8>> {
        match face {
            None | Some(b"") => None,
            Some(f) if f.starts_with(b"+mj") => Some(self.major.clone()),
            Some(f) if f.starts_with(b"+mn") => Some(self.minor.clone()),
            Some(f) => Some(f.to_vec()),
        }
    }
}

fn preset_geometry(prst: Option<&[u8]>) -> Geom {
    const MAP: [(&[u8], Geom); 21] = [
        (b"rect", Geom::Rect),
        (b"roundRect", Geom::RoundRect),
        (b"ellipse", Geom::Ellipse),
        (b"line", Geom::Line),
        (b"straightConnector1", Geom::Line),
        (b"triangle", Geom::Triangle),
        (b"rtTriangle", Geom::RightTriangle),
        (b"diamond", Geom::Diamond),
        (b"parallelogram", Geom::Parallelogram),
        (b"hexagon", Geom::Hexagon),
        (b"rightArrow", Geom::RightArrow),
        (b"leftArrow", Geom::LeftArrow),
        (b"upArrow", Geom::UpArrow),
        (b"downArrow", Geom::DownArrow),
        (b"chevron", Geom::Chevron),
        (b"homePlate", Geom::Pentagon),
        (b"flowChartProcess", Geom::Rect),
        (b"flowChartAlternateProcess", Geom::RoundRect),
        (b"flowChartDecision", Geom::Diamond),
        (b"snip1Rect", Geom::Rect),
        (b"round2SameRect", Geom::RoundRect),
    ];
    MAP.iter().find(|(n, _)| Some(*n) == prst).map_or(Geom::Rect, |m| m.1)
}

fn decodable_picture(part: &[u8]) -> bool {
    const EXTS: [&[u8]; 11] =
        [b".png", b".jpg", b".jpeg", b".gif", b".bmp", b".tif", b".tiff", b".webp", b".svg", b".emf", b".wmf"];
    match part.iter().rposition(|&c| c == b'.') {
        Some(dot) => EXTS.iter().any(|e| part[dot..].eq_ignore_ascii_case(e)),
        None => false,
    }
}

impl LevelStyle {
    /// Paragraph / list level properties of a pPr or lvlNpPr element
    fn start_paragraph_props(&mut self, a: Attrs) {
        if let Some(v) = a.strtod(b"marL") {
            self.marl = v / EMU_PER_PT;
            self.set |= LevelSet::MARL;
        }
        if let Some(v) = a.strtod(b"indent") {
            self.indent = v / EMU_PER_PT;
            self.set |= LevelSet::INDENT;
        }
        if let Some(v) = a.get(b"algn") {
            self.align = match v {
                b"ctr" => Align::Center,
                b"r" => Align::Right,
                b"just" | b"dist" => Align::Justify,
                _ => Align::Left,
            };
            self.set |= LevelSet::ALIGN;
        }
    }

    /// Character properties of an rPr, defRPr or endParaRPr element
    fn start_run_props(&mut self, a: Attrs) {
        if let Some(v) = a.strtod(b"sz") {
            self.size = v / 100.0;
            self.set |= LevelSet::SIZE;
        }
        if let Some(v) = a.get(b"b") {
            self.bold = matches!(v, b"1" | b"true");
            self.set |= LevelSet::BOLD;
        }
        if let Some(v) = a.get(b"i") {
            self.italic = matches!(v, b"1" | b"true");
            self.set |= LevelSet::ITALIC;
        }
        if let Some(v) = a.get(b"u") {
            self.underline = v != b"none";
            self.set |= LevelSet::UNDERLINE;
        }
        if let Some(v) = a.get(b"strike") {
            self.strike = v != b"noStrike";
            self.set |= LevelSet::STRIKE;
        }
        if let Some(b) = a.strtod(b"baseline") {
            self.baseline = if b > 0.0 {
                1
            } else if b < 0.0 {
                -1
            } else {
                0
            };
            self.set |= LevelSet::BASELINE;
        }
    }
}

impl MarkupHandler for Parse<'_> {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let a = Attrs(attrs);
        let local = local(name);
        if self.stack.len() + self.extra >= MAX_DEPTH {
            self.extra += 1;
            return MarkupFlow::Go;
        }
        self.stack.push(local.to_vec());
        if self.inside(b"Fallback") || self.inside(b"extLst") || self.inside(b"notesStyle") {
            return MarkupFlow::Go;
        }

        // Master: colour map and text styles; layout: showMasterSp
        if local == b"clrMap" && self.up(1) == b"sldMaster" {
            for i in 0..C_COUNT {
                if let Some(v) = a.get(MAP_NAMES[i]) {
                    for (k, n) in SCHEME_NAMES.iter().enumerate() {
                        if v == *n {
                            self.tree.clr_map[i] = k as i32;
                        }
                    }
                }
            }
            return MarkupFlow::Go;
        }
        if (local == b"sldLayout" || local == b"sld") && a.get(b"showMasterSp").is_some() {
            self.tree.show_master_sp = !matches!(a.get(b"showMasterSp"), Some(b"0" | b"false"));
            return MarkupFlow::Go;
        }
        if local.starts_with(b"lvl") && local.ends_with(b"pPr") && local.len() > 3 && (b'1'..=b'9').contains(&local[3])
        {
            let lvl = (local[3] - b'1') as usize;
            self.ls = match self.up(1) {
                b"titleStyle" => Some(LsAt::Style(PlaceKind::Title as usize, lvl)),
                b"bodyStyle" => Some(LsAt::Style(PlaceKind::Body as usize, lvl)),
                b"otherStyle" => Some(LsAt::Style(PlaceKind::Other as usize, lvl)),
                b"lstStyle" if self.cur.is_some() && self.cell.is_none() => Some(LsAt::Lst(lvl)),
                _ => None,
            };
            if let Some(ls) = self.ls() {
                ls.start_paragraph_props(a);
            }
            return MarkupFlow::Go;
        }
        if local == b"bgPr" || local == b"bgRef" {
            self.stops = 0;
            if local == b"bgRef" {
                self.tree.has_bg = true;
            }
        }
        if self.start_color(local, a) {
            return MarkupFlow::Go;
        }
        if matches!(local, b"lumMod" | b"lumOff" | b"tint" | b"shade") {
            self.start_color_modifier(local, a);
            return MarkupFlow::Go;
        }
        if self.ls.is_some() && self.start_text_style(local, a) {
            return MarkupFlow::Go;
        }
        if local == b"blip" && self.inside(b"bgPr") {
            if let Some(pic) = self.read_picture(a.get(b"embed")) {
                self.tree.bg_picture = Some(pic);
                self.tree.has_bg = true;
            }
            return MarkupFlow::Go;
        }

        if self.cur.is_none() {
            match local {
                b"sp" | b"pic" | b"cxnSp" | b"graphicFrame" => self.start_shape(local),
                b"grpSp" => {
                    self.gx = [0.0; 4];
                    self.gy = [0.0; 4];
                }
                b"off" | b"ext" | b"chOff" | b"chExt" => self.start_xfrm_child(local, a),
                _ => {}
            }
            return MarkupFlow::Go;
        }
        self.start_in_shape(local, a);
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        let p = self;
        if p.stack.len() + p.extra > MAX_DEPTH {
            p.extra -= 1;
            return MarkupFlow::Go;
        }
        let Some(local) = p.stack.pop() else { return MarkupFlow::Go };
        if p.cur.is_some() && p.stack.len() + 1 == p.cur_depth {
            p.end_shape();
        } else if local == b"grpSpPr" && p.up(0) == b"grpSp" && p.cur.is_none() {
            // The group's child space mapped onto its box
            let t = p.xform();
            let rx = if p.gx[3] > 0.0 && p.gx[1] > 0.0 { p.gx[1] / p.gx[3] } else { 1.0 };
            let ry = if p.gy[3] > 0.0 && p.gy[1] > 0.0 { p.gy[1] / p.gy[3] } else { 1.0 };
            // In the order of gcc's registers (NaNs keep their sign)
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
            p.run = None;
            p.ls = p.para.map(LsAt::Ppr);
        } else if local == b"rPr" || local == b"endParaRPr" || local == b"br" {
            p.ls = match (p.run, p.para) {
                (Some(r), _) => Some(LsAt::Rpr(r)),
                (None, Some(para)) => Some(LsAt::Ppr(para)),
                (None, None) => None,
            };
        } else if local == b"p" {
            p.para = None;
            p.ls = None;
        } else if local.starts_with(b"lvl") && local.ends_with(b"pPr") {
            p.ls = None;
        } else if local == b"tc" {
            p.cell = None;
        } else if local == b"tr" {
            p.row = None;
        } else if local == b"solidFill" || local == b"gs" {
            p.color = None;
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        let (Some(at), true) = (self.run, self.in_t) else { return MarkupFlow::Go };
        let Some(run) = self.cur.as_mut().and_then(|s| s.last_run(at)) else { return MarkupFlow::Go };
        let old = run.text.get_or_insert_with(Vec::new);
        if old.len() < 65536 {
            // %.*s stops at a NUL
            old.extend_from_slice(glib::until_nul(text));
        }
        MarkupFlow::Go
    }
}

/// The shape tree of a part (master: the master of a layout, slide or
/// notes part, for its colour map)
pub fn pptx_tree_read(zip: &ZipReader, part: &[u8], theme: &PptxTheme, master: Option<&PptxTree>) -> PptxTree {
    let tree = PptxTree {
        shapes: Vec::new(),
        clr_map: match master {
            Some(m) => m.clr_map,
            None => std::array::from_fn(|i| i as i32),
        },
        has_bg: false,
        bg: 0xFFFFFF,
        bg_end: SLIDE_NO_COLOR,
        bg_picture: None,
        styles: Default::default(),
        show_master_sp: true,
    };
    let mut p = Parse {
        zip,
        rels: zip.read_rels(part),
        theme,
        tree,
        stack: Vec::new(),
        extra: 0,
        xforms: vec![Xform { sx: 1.0 / EMU_PER_PT, sy: 1.0 / EMU_PER_PT, tx: 0.0, ty: 0.0 }],
        gx: [0.0; 4],
        gy: [0.0; 4],
        cur: None,
        cur_depth: 0,
        ls: None,
        para: None,
        run: None,
        in_t: false,
        color: None,
        stops: 0,
        path_w: 0.0,
        path_h: 0.0,
        cell: None,
        row: None,
        bez_filled: 0,
    };
    let _ = zip.read_xml(part, MAX_PART, true, &mut p);
    p.end_shape();
    p.tree
}
