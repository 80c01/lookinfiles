//! Slides built from PowerPoint shape trees with their inheritance (see
//! office/pptx_shapes.rs): the shapes of a slide, its layout and its
//! master merged into a slide_render Slide; the speaker notes' text.
//! The trees come from pptx_shapes.rs: the types below are those of
//! office/pptx_shapes.rs, and mirror office/slide_render.rs.

#![forbid(unsafe_code)]

use crate::glib;
use crate::office::pptx_theme::pptx_tint;
use crate::office::pptx_theme::BodySet;
use crate::office::slide_render::Anchor;
use crate::office::slide_render::{Slide, SlideParagraph, SlideShape, SlideTable};
use crate::preview::preview_doc::symbol_text;
use crate::preview::preview_doc::Align;

const MAX_TABLE_CELLS: u32 = 4096;
pub const MAX_LEVELS: usize = 9;
use crate::office::slide_render::SLIDE_NO_COLOR;

// Scheme colours
pub const C_DK1: usize = 0;
pub const C_LT1: usize = 1;
pub const C_ACCENT1: usize = 4;
pub const C_ACCENT3: usize = 6;
pub const C_COUNT: usize = 12;

// LevelStyle.set
use crate::office::pptx_theme::LevelSet;

/// What a placeholder holds
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlaceKind {
    Title,
    Body,
    Other,
}

// SlideAlign, SlideAnchor

/// The colour scheme and fonts of a theme
#[derive(Clone, Debug)]
pub struct PptxTheme {
    pub colors: [u32; C_COUNT],
    pub major: Vec<u8>,
    pub minor: Vec<u8>,
}

/// LevelStyle: paragraph and character properties of one list level
#[derive(Clone, Debug, Default)]
pub struct LevelStyle {
    pub set: LevelSet,
    pub marl: f64,
    pub indent: f64,
    pub align: Align,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub baseline: i32,
    pub color: u32,
    pub font: Option<Vec<u8>>,
    pub bullet: Option<Vec<u8>>,
    pub bullet_font: Option<Vec<u8>>,
    pub bullet_color: u32,
    pub bullet_scale: f64,
    pub before: f64,
    pub after: f64,
    pub line: f64,
}

/// A run (text None: a line break)
#[derive(Clone, Debug, Default)]
pub struct RawRun {
    pub text: Option<Vec<u8>>,
    pub rpr: LevelStyle,
}

#[derive(Clone, Debug, Default)]
pub struct RawPara {
    pub lvl: i32,
    pub ppr: LevelStyle,
    pub end: LevelStyle,
    pub runs: Vec<RawRun>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BodyProps {
    pub set: BodySet,
    pub anchor: Anchor,
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub no_wrap: bool,
    pub font_scale: f64,
}

#[derive(Clone, Debug, Default)]
pub struct RawCell {
    pub paras: Vec<RawPara>,
    pub fill: u32,
    pub col_span: u32,
    pub row_span: u32,
    pub merged: bool,
    pub anchor: Anchor,
}

/// A shape of a tree with what its slide inherits
#[derive(Debug)]
pub struct PShape {
    pub shape: SlideShape,
    pub has_xfrm: bool,
    pub fill_set: bool,
    pub line_set: bool,
    pub ref_fill: u32,
    pub ref_line: u32,
    pub ref_font: u32,
    pub is_ph: bool,
    pub ph_type: Option<Vec<u8>>,
    pub ph_idx: i32,
    pub hidden: bool,
    pub body: BodyProps,
    pub lst: [LevelStyle; MAX_LEVELS],
    pub paras: Vec<RawPara>,
    /// column widths and row heights of the table (points)
    pub grid: Vec<f64>,
    pub heights: Vec<f64>,
    /// rows of cells (None: no table)
    pub rows: Option<Vec<Vec<RawCell>>>,
    /// tables a later tbl element replaced (still written to, never drawn)
    pub old_tables: Vec<Vec<Vec<RawCell>>>,
    pub table_styled: bool,
    pub first_row: bool,
    pub band_rows: bool,
    /// "Chart", "Diagram" or None
    pub label: Option<&'static [u8]>,
}

impl Default for PShape {
    fn default() -> PShape {
        PShape {
            shape: SlideShape::new(),
            has_xfrm: false,
            fill_set: false,
            line_set: false,
            ref_fill: SLIDE_NO_COLOR,
            ref_line: SLIDE_NO_COLOR,
            ref_font: SLIDE_NO_COLOR,
            is_ph: false,
            ph_type: None,
            ph_idx: -1,
            hidden: false,
            body: BodyProps::default(),
            lst: Default::default(),
            paras: Vec::new(),
            grid: Vec::new(),
            heights: Vec::new(),
            rows: None,
            old_tables: Vec::new(),
            table_styled: false,
            first_row: false,
            band_rows: false,
            label: None,
        }
    }
}

/// The shapes of a master, layout, slide or notes part
#[derive(Debug)]
pub struct PptxTree {
    pub shapes: Vec<PShape>,
    pub clr_map: [i32; C_COUNT],
    pub has_bg: bool,
    pub bg: u32,
    pub bg_end: u32,
    pub bg_picture: Option<::glib::Bytes>,
    pub styles: [[LevelStyle; MAX_LEVELS]; 3],
    pub show_master_sp: bool,
}

type Chain<'a> = Option<&'a [LevelStyle; MAX_LEVELS]>;

// --- Slides from the trees ---

impl PShape {
    fn kind(&self) -> PlaceKind {
        if !self.is_ph {
            return PlaceKind::Other;
        }
        match self.ph_type.as_deref() {
            Some(b"title" | b"ctrTitle") => PlaceKind::Title,
            None | Some(b"body" | b"subTitle" | b"obj") => PlaceKind::Body,
            _ => PlaceKind::Other,
        }
    }

    /// Placeholder types that match in layouts and masters
    fn ph_family(&self) -> &[u8] {
        match self.ph_type.as_deref() {
            None | Some(b"obj" | b"subTitle") => b"body",
            Some(b"ctrTitle") => b"title",
            Some(t) => t,
        }
    }
}

fn find_placeholder<'a>(tree: Option<&'a PptxTree>, s: &PShape, by_idx: bool) -> Option<&'a PShape> {
    let tree = tree?;
    if !s.is_ph {
        return None;
    }
    let shapes = &tree.shapes;
    if by_idx && s.ph_idx >= 0 {
        if let Some(o) = shapes.iter().find(|o| o.is_ph && o.ph_idx == s.ph_idx) {
            return Some(o);
        }
    }
    if let Some(o) = shapes.iter().find(|o| o.is_ph && o.ph_type == s.ph_type) {
        return Some(o);
    }
    let family = s.ph_family();
    shapes.iter().find(|o| o.is_ph && o.ph_family() == family)
}

impl PlaceKind {
    /// Built-in look of a level: the Office master
    fn default_style(
        self,
        ph_type: Option<&[u8]>,
        lvl: i32,
        theme: &PptxTheme,
        master: Option<&PptxTree>,
    ) -> LevelStyle {
        let mut out = LevelStyle {
            color: theme.colors[master.map_or(C_DK1, |m| m.clr_map[0] as usize)],
            font: Some(if self == PlaceKind::Title { theme.major.clone() } else { theme.minor.clone() }),
            ..Default::default()
        };
        if self == PlaceKind::Title {
            out.size = 44.0;
            out.line = 0.9;
        } else if self == PlaceKind::Body {
            const SIZES: [f64; 5] = [28.0, 24.0, 20.0, 18.0, 18.0];
            let l = lvl.min(4) as usize;
            out.size = SIZES[l];
            out.bullet = Some("•".as_bytes().to_vec());
            out.marl = 18.0 + 36.0 * lvl as f64;
            out.indent = -18.0;
            out.before = -0.2;
            out.line = 0.9;
        } else {
            out.size = 18.0;
        }
        // Title slide: centred title and subtitle, no bullet
        if matches!(ph_type, Some(b"ctrTitle" | b"subTitle")) {
            out.align = Align::Center;
            out.bullet = None;
            out.marl = 0.0;
            out.indent = 0.0;
            if self == PlaceKind::Title {
                out.size = 54.0;
            }
        }
        out
    }
}

fn auto_number(scheme: &[u8], n: i32) -> Vec<u8> {
    let has = |w: &[u8]| scheme.windows(w.len()).any(|x| x == w);
    let (alpha, roman, upper) = (has(b"alpha"), has(b"roman"), has(b"Uc"));
    let mut s = if alpha {
        vec![(if upper { b'A' } else { b'a' }).wrapping_add(((n - 1) % 26) as u8)]
    } else if roman {
        const R: [&str; 20] = [
            "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv", "xv", "xvi",
            "xvii", "xviii", "xix", "xx",
        ];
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
fn build_paragraphs(
    raw: &[RawPara],
    out: &mut Vec<SlideParagraph>,
    kind: PlaceKind,
    ph_type: Option<&[u8]>,
    chains: &[Chain],
    theme: &PptxTheme,
    master: Option<&PptxTree>,
    font_color: u32,
    bold: bool,
) {
    let mut counters = [0 as i32; MAX_LEVELS];
    for rp in raw {
        let lvl = rp.lvl as usize;
        let mut eff = kind.default_style(ph_type, rp.lvl, theme, master);
        for (k, chain) in chains.iter().enumerate() {
            if let Some(chain) = chain {
                eff.merge(&chain[lvl]);
            }
            if k == 0 && font_color != SLIDE_NO_COLOR {
                eff.color = font_color;
            }
        }
        if bold {
            eff.bold = true;
        }
        eff.merge(&rp.ppr);
        let mut sp = SlideParagraph::new();
        sp.align = eff.align;
        sp.left = eff.marl;
        sp.indent = eff.indent;
        sp.line_spacing = eff.line;
        sp.size = if rp.end.set.contains(LevelSet::SIZE) { rp.end.size } else { eff.size };
        sp.space_before = if eff.before >= 0.0 { eff.before } else { -eff.before * eff.size * 1.2 };
        sp.space_after = if eff.after >= 0.0 { eff.after } else { -eff.after * eff.size * 1.2 };
        let mut has_text = false;
        for rr in &rp.runs {
            let mut rs = eff.clone();
            rs.merge(&rr.rpr);
            let text = rr.text.as_deref().unwrap_or(b"\n");
            let run = sp.add_run(text);
            run.font = rs.font.clone();
            run.size = if rs.size > 0.0 { rs.size } else { 18.0 };
            run.bold = rs.bold;
            run.italic = rs.italic;
            run.underline = rs.underline;
            run.strike = rs.strike;
            run.baseline = rs.baseline;
            run.color = rs.color;
            has_text |= rr.text.as_ref().is_some_and(|t| !t.is_empty());
        }
        if let (Some(bullet), true) = (eff.bullet.as_deref(), has_text) {
            if bullet.first() == Some(&b'#') {
                counters[lvl] += 1;
                sp.bullet = Some(glib::until_nul(&auto_number(&bullet[1..], counters[lvl])).to_vec());
            } else {
                sp.bullet = Some(symbol_text(Some(bullet), eff.bullet_font.as_deref()));
                sp.bullet_font = None;
            }
            if eff.set.contains(LevelSet::BULLET_COLOR) {
                sp.bullet_color = eff.bullet_color;
            }
            sp.bullet_scale = if eff.set.contains(LevelSet::BULLET_SCALE) { eff.bullet_scale } else { 0.0 };
        }
        for c in counters.iter_mut().skip(lvl + 1) {
            *c = 0;
        }
        out.push(sp);
    }
}

impl PShape {
    /// Box of a placeholder nobody positioned: the Office layouts
    fn default_box(&self, w: f64, h: f64, out: &mut SlideShape) {
        let t = self.ph_type.as_deref().unwrap_or(b"body");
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

    fn build_table(
        &self,
        rows_a: &[Vec<RawCell>],
        theme: &PptxTheme,
        master: Option<&PptxTree>,
    ) -> Option<Box<SlideTable>> {
        let grid_len = self.grid.len() as u32;
        let rows = rows_a.len() as u32;
        let mut cols = grid_len;
        for r in rows_a {
            cols = cols.max(r.len() as u32);
        }
        if rows == 0 || cols == 0 || rows.wrapping_mul(cols) > MAX_TABLE_CELLS {
            return None;
        }
        let mut t = Box::new(SlideTable::new(rows, cols));
        let width = if self.shape.w > 0.0 { self.shape.w } else { 400.0 };
        for c in 0..cols as usize {
            let g = if c < grid_len as usize { self.grid[c] } else { 0.0 };
            t.col_widths[c] = if c < grid_len as usize && g > 0.0 { g } else { width / cols as f64 };
        }
        let styled = self.table_styled || self.first_row;
        let accent = theme.colors[C_ACCENT1];
        t.border = if styled { theme.colors[C_LT1] } else { theme.colors[C_DK1] };
        let chain: [Chain; 1] = [master.map(|m| &m.styles[PlaceKind::Other as usize])];
        for (r, row) in rows_a.iter().enumerate() {
            t.row_heights[r] = self.heights.get(r).copied().unwrap_or(0.0);
            let header = styled && self.first_row && r == 0;
            for (c, rc) in row.iter().enumerate().take(cols as usize) {
                let Some(cell) = t.cell(r as u32, c as u32) else { continue };
                cell.col_span = rc.col_span;
                cell.row_span = rc.row_span;
                cell.merged = rc.merged;
                cell.anchor = rc.anchor;
                cell.fill = rc.fill;
                if cell.fill == SLIDE_NO_COLOR && styled {
                    // Medium Style 2: a header row, then banded rows
                    let band = r as i32 - if self.first_row { 1 } else { 0 };
                    cell.fill = if header {
                        accent
                    } else {
                        pptx_tint(accent, if self.band_rows && band % 2 == 0 { 0.4 } else { 0.2 })
                    };
                }
                build_paragraphs(
                    &rc.paras,
                    &mut cell.paragraphs,
                    PlaceKind::Other,
                    None,
                    &chain,
                    theme,
                    master,
                    if header { theme.colors[C_LT1] } else { SLIDE_NO_COLOR },
                    header,
                );
            }
        }
        Some(t)
    }

    /// The first of the shape and its layout and master placeholders with `has`
    fn first_with<'a>(
        &'a self,
        lp: Option<&'a PShape>,
        mp: Option<&'a PShape>,
        has: impl Fn(&PShape) -> bool,
    ) -> Option<&'a PShape> {
        if has(self) {
            Some(self)
        } else {
            lp.filter(|p| has(p)).or(mp.filter(|p| has(p)))
        }
    }

    /// A slide shape from the shape and its layout and master placeholders
    fn build_shape(
        &self,
        lp: Option<&PShape>,
        mp: Option<&PShape>,
        master: Option<&PptxTree>,
        theme: &PptxTheme,
        width: f64,
        height: f64,
    ) -> SlideShape {
        let mut out = SlideShape::new();
        let src = &self.shape;
        out.rotation = src.rotation;
        out.flip_h = src.flip_h;
        out.flip_v = src.flip_v;
        out.geometry = src.geometry;
        if src.path.is_some() {
            out.path = src.path.clone();
            out.path_w = src.path_w;
            out.path_h = src.path_h;
        }
        if let Some(pos) = self.first_with(lp, mp, |p| p.has_xfrm) {
            let ps = &pos.shape;
            out.x = ps.x;
            out.y = ps.y;
            out.w = ps.w;
            out.h = ps.h;
        } else if self.is_ph {
            self.default_box(width, height, &mut out);
        }
        // Fill and outline: the shape's, its placeholders', its style
        let fill = self.first_with(lp, mp, |p| p.fill_set);
        out.fill = fill.map_or(self.ref_fill, |f| f.shape.fill);
        out.fill_end = fill.map_or(SLIDE_NO_COLOR, |f| f.shape.fill_end);
        out.gradient_angle = fill.map_or(0.0, |f| f.shape.gradient_angle);
        out.line = self.first_with(lp, mp, |p| p.line_set).map_or(self.ref_line, |l| l.shape.line);
        out.line_width = src.line_width;
        out.picture = src.picture.clone();

        let kind = self.kind();
        let mut body = BodyProps {
            set: BodySet::empty(),
            anchor: if kind == PlaceKind::Title { Anchor::Middle } else { Anchor::Top },
            left: 7.2,
            top: 3.6,
            right: 7.2,
            bottom: 3.6,
            no_wrap: false,
            font_scale: 1.0,
        };
        if self.ph_type.as_deref() == Some(b"ctrTitle") {
            body.anchor = Anchor::Bottom;
        }
        if let Some(mp) = mp {
            body.merge(&mp.body);
        }
        if let Some(lp) = lp {
            body.merge(&lp.body);
        }
        body.merge(&self.body);
        out.anchor = body.anchor;
        out.inset_left = body.left;
        out.inset_top = body.top;
        out.inset_right = body.right;
        out.inset_bottom = body.bottom;
        out.no_wrap = body.no_wrap;
        out.font_scale = if body.font_scale > 0.0 { body.font_scale } else { 1.0 };

        let chain: [Chain; 4] =
            [master.map(|m| &m.styles[kind as usize]), mp.map(|p| &p.lst), lp.map(|p| &p.lst), Some(&self.lst)];
        build_paragraphs(
            &self.paras,
            &mut out.paragraphs,
            kind,
            self.ph_type.as_deref(),
            &chain,
            theme,
            master,
            self.ref_font,
            false,
        );
        if let Some(rows) = &self.rows {
            out.table = self.build_table(rows, theme, master);
        }
        if let (Some(label), true) = (self.label, out.table.is_none()) {
            let mut para = SlideParagraph::new();
            para.align = Align::Center;
            let run = para.add_run(label);
            run.color = theme.colors[C_ACCENT3];
            run.font = Some(theme.minor.clone());
            out.paragraphs.push(para);
            out.anchor = Anchor::Middle;
            out.line = theme.colors[C_ACCENT3];
        }
        out
    }
}

impl Slide {
    /// Shapes of a master or layout: their placeholders are prompts, not content
    fn add_tree_shapes(
        &mut self,
        tree: &PptxTree,
        master: Option<&PptxTree>,
        theme: &PptxTheme,
        width: f64,
        height: f64,
    ) {
        for s in &tree.shapes {
            if !s.is_ph && s.has_xfrm {
                self.shapes.push(s.build_shape(None, None, master, theme, width, height));
            }
        }
    }
}

impl PptxTree {
    /// The slide of a tree over its layout and master
    pub fn slide(
        &self,
        layout: Option<&PptxTree>,
        master: Option<&PptxTree>,
        theme: &PptxTheme,
        width: f64,
        height: f64,
    ) -> Slide {
        let (layout_r, master_r) = (layout, master);
        let mut slide = Slide::new();
        let bg = if self.has_bg { Some(self) } else { layout_r.filter(|l| l.has_bg).or(master_r.filter(|m| m.has_bg)) };
        if let Some(bg) = bg {
            slide.background = bg.bg;
            slide.background_end = bg.bg_end;
            if bg.bg_picture.is_some() {
                slide.background_picture = bg.bg_picture.clone();
            }
        } else {
            slide.background = theme.colors[master_r.map_or(C_LT1, |m| m.clr_map[1] as usize)];
        }
        let show_layout = self.show_master_sp;
        let show_master = show_layout && layout_r.shows_master();
        if let (Some(m), true) = (master_r, show_master) {
            slide.add_tree_shapes(m, master_r, theme, width, height);
        }
        if let (Some(l), true) = (layout_r, show_layout) {
            slide.add_tree_shapes(l, master_r, theme, width, height);
        }

        // Shapes nobody positioned (minimal files) share the body's area
        let mut loose: Vec<SlideShape> = Vec::new();
        let mut body_box: Option<usize> = None; // in slide.shapes
        for s in &self.shapes {
            let lp = find_placeholder(layout, s, true);
            let mp = find_placeholder(master, lp.unwrap_or(s), false);
            let out = s.build_shape(lp, mp, master_r, theme, width, height);
            let positioned = s.has_xfrm || lp.is_some_and(|p| p.has_xfrm) || mp.is_some_and(|p| p.has_xfrm);
            let kind = s.kind();
            if slide.title.is_none() && kind == PlaceKind::Title {
                let text = out.text();
                if !text.is_empty() {
                    slide.title = Some(text);
                }
            }
            if !s.is_ph && !positioned {
                loose.push(out);
            } else {
                if s.is_ph && !positioned && kind == PlaceKind::Body {
                    body_box = Some(slide.shapes.len());
                }
                slide.shapes.push(out);
            }
        }
        if !loose.is_empty() {
            let mut b = [0.05 * width, 0.233 * height, 0.9 * width, 0.66 * height];
            if let Some(body) = body_box.map(|i| &mut slide.shapes[i]).filter(|b| !b.paragraphs.is_empty()) {
                body.w = b[2] / 2.0 - 9.0;
                b[0] += b[2] / 2.0 + 9.0;
                b[2] = b[2] / 2.0 - 9.0;
            }
            let n = loose.len();
            let each = b[3] / n as f64;
            for (i, mut s) in loose.into_iter().enumerate() {
                s.x = b[0];
                s.y = b[1] + each * i as f64;
                s.w = b[2];
                s.h = each - 9.0;
                let w = s.w;
                if let Some(t) = s.table.as_mut() {
                    for c in 0..t.cols as usize {
                        t.col_widths[c] = w / t.cols as f64;
                    }
                }
                slide.shapes.push(s);
            }
        }
        slide
    }
}

trait LayoutShown {
    fn shows_master(self) -> bool;
}

impl LayoutShown for Option<&PptxTree> {
    /// No layout, or one that shows the master's shapes
    fn shows_master(self) -> bool {
        self.is_none_or(|l| l.show_master_sp)
    }
}

impl PptxTree {
    /// The text of the body placeholder of a notes tree
    pub fn notes(&self) -> Option<Vec<u8>> {
        for s in &self.shapes {
            if !s.is_ph || s.ph_type.as_deref() != Some(b"body") {
                continue;
            }
            let mut out: Vec<u8> = Vec::new();
            for p in &s.paras {
                let mut line = Vec::new();
                for run in &p.runs {
                    line.extend_from_slice(run.text.as_deref().unwrap_or(b" "));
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
                return Some(out);
            }
        }
        None
    }
}
