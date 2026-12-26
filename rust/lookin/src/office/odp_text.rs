//! Text and tables of OpenDocument drawings (office/odp_text.rs): text:p
//! and text:h with their spans, lists with bullets and numbers, fields;
//! table:table with columns, rows, spans, cell styles and templates; as
//! slide_render paragraphs and tables.

#![forbid(unsafe_code)]

use crate::glib;
use crate::office::odp_styles::{
    odp_cascade_add, odp_cascade_append, odp_cascade_font_size, odp_cascade_get, odp_cascade_get_either, odp_color,
    odp_first_family, odp_length, odp_list_label, odp_percent, odp_styles_font, odp_styles_list,
    odp_styles_template_part, OdpCascade, OdpList, OdpListLevel, OdpNode, OdpStyles, LIST_LEVELS,
};
use crate::office::slide_render::{SlideParagraph, SlideRun, SlideTable};
use std::ffi::{c_int, c_uint};

const DEFAULT_SIZE: f64 = 18.0;
const DEFAULT_LABEL_WIDTH: f64 = 17.0; // 0.6 cm
const MAX_CELLS: u32 = 4096;
const MAX_COLUMNS: u32 = 64;
const MAX_REPEAT: c_int = 256;
use crate::office::slide_render::SLIDE_NO_COLOR;

// SlideAlign, SlideAnchor
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;
const ANCHOR_TOP: c_int = 0;
const ANCHOR_MIDDLE: c_int = 1;
const ANCHOR_BOTTOM: c_int = 2;

/// What the text of a shape needs from its slide
#[derive(Clone, Copy)]
pub struct OdpTextContext<'a> {
    pub styles: &'a OdpStyles<'a>,
    pub base: OdpCascade<'a>, // the shape's styles, most specific first
    pub outline_prefix: Option<&'a [u8]>,
    pub list: Option<&'a OdpList>,
    pub page_number: c_uint,
    pub footer: Option<&'a [u8]>,
    pub date_time: Option<&'a [u8]>,
    pub header: Option<&'a [u8]>,
    pub background: u32,
    pub default_size: f64,
}

fn atoi(p: Option<&[u8]>) -> c_int {
    glib::atoi(p.unwrap_or_default())
}

fn default_size(ctx: &OdpTextContext) -> f64 {
    if ctx.default_size > 0.0 {
        ctx.default_size
    } else {
        DEFAULT_SIZE
    }
}

// --- Runs ---

struct Inline<'c, 'a> {
    ctx: &'c OdpTextContext<'a>,
    para: &'c mut SlideParagraph,
    last_space: bool, // collapse spaces, none at the start
}

fn is_dark(rgb: u32) -> bool {
    let lum = 0.299 * ((rgb >> 16) & 0xFF) as f64 + 0.587 * ((rgb >> 8) & 0xFF) as f64 + 0.114 * (rgb & 0xFF) as f64;
    lum < 128.0
}

/// Run properties from a cascade
fn style_run(ctx: &OdpTextContext, c: &OdpCascade, r: &mut SlideRun) {
    let get = |key: &[u8]| odp_cascade_get(c, key);
    let (font, is_family) = odp_cascade_get_either(c, b"style:font-name", b"fo:font-family");
    r.font = if is_family { odp_first_family(font) } else { odp_styles_font(ctx.styles, font).map(<[u8]>::to_vec) };
    r.size = odp_cascade_font_size(c, default_size(ctx));
    let weight = get(b"fo:font-weight");
    r.bold = weight.is_some_and(|w| w == b"bold" || glib::atoi(w) >= 600);
    let style = get(b"fo:font-style");
    r.italic = style == Some(b"italic") || style == Some(b"oblique");
    let under = get(b"style:text-underline-style");
    r.underline = under.is_some_and(|u| u != b"none");
    let strike = get(b"style:text-line-through-style");
    r.strike = strike.is_some_and(|s| s != b"none");
    r.baseline = 0;
    if let Some(pos) = get(b"style:text-position") {
        let v = glib::ascii_strtod(pos).0;
        r.baseline = if pos.starts_with(b"super") {
            1
        } else if pos.starts_with(b"sub") {
            -1
        } else if v > 0.0 {
            1
        } else if v < 0.0 {
            -1
        } else {
            0
        };
    }
    let (color, automatic) = odp_cascade_get_either(c, b"fo:color", b"style:use-window-font-color");
    r.color = if color.is_none() || (automatic && color == Some(b"true")) {
        if is_dark(ctx.background) {
            0xFFFFFF
        } else {
            0x000000
        }
    } else if automatic {
        0x000000
    } else {
        odp_color(color, 0x000000)
    };
}

fn add_text(inl: &mut Inline, c: &OdpCascade, text: &[u8], collapse: bool) {
    let mut s = Vec::with_capacity(text.len());
    for &ch in text {
        let space = matches!(ch, b' ' | b'\t' | b'\n' | b'\r');
        if collapse && space {
            if !inl.last_space {
                s.push(b' ');
            }
            inl.last_space = true;
        } else {
            s.push(ch);
            inl.last_space = false;
        }
    }
    if s.is_empty() {
        return;
    }
    let ctx = inl.ctx;
    let r = inl.para.add_run(&s);
    style_run(ctx, c, r);
    let transform = odp_cascade_get(c, b"fo:text-transform");
    let up = transform == Some(b"uppercase");
    if up || transform == Some(b"lowercase") {
        let text = glib::until_nul(&r.text);
        r.text = if up { glib::utf8_strup(text) } else { glib::utf8_strdown(text) };
    }
}

fn add_inline<'a>(inl: &mut Inline<'_, 'a>, node: &OdpNode, c: &OdpCascade<'a>) {
    for n in &node.children {
        let ctx = inl.ctx;
        if n.name.is_none() {
            add_text(inl, c, n.text.as_deref().unwrap_or_default(), true);
        } else if n.is(b"text:span") {
            let mut span = OdpCascade::new();
            odp_cascade_add(&mut span, ctx.styles, b"text", n.attr(b"text:style-name"));
            odp_cascade_append(&mut span, c);
            add_inline(inl, n, &span);
        } else if n.is(b"text:s") {
            let count = n.attr(b"text:c");
            let k = if count.is_none() { 1 } else { atoi(count) }.clamp(1, 100);
            add_text(inl, c, &vec![b' '; k as usize], false);
        } else if n.is(b"text:tab") {
            add_text(inl, c, b"\t", false);
        } else if n.is(b"text:line-break") {
            add_text(inl, c, b"\n", false);
            inl.last_space = true;
        } else if n.is(b"text:page-number") {
            add_text(inl, c, ctx.page_number.to_string().as_bytes(), false);
        } else if n.is(b"presentation:footer") {
            add_text(inl, c, ctx.footer.unwrap_or_default(), true);
        } else if n.is(b"presentation:date-time") {
            add_text(inl, c, ctx.date_time.unwrap_or_default(), true);
        } else if n.is(b"presentation:header") {
            add_text(inl, c, ctx.header.unwrap_or_default(), true);
        } else if n.is(b"text:note")
            || n.is(b"office:annotation")
            || n.is(b"office:annotation-end")
            || n.is(b"text:bookmark-ref")
        {
            continue;
        } else {
            add_inline(inl, n, c); // text:a, fields, bookmarks...
        }
    }
}

// --- Paragraphs and lists ---

#[derive(Clone, Copy)]
struct ListState<'a> {
    list: Option<&'a OdpList>,
    level: c_int,   // 1-based, 0: not in a list
    labelled: bool, // first paragraph of a list item
    counters: [c_int; LIST_LEVELS],
}

fn parse_align(a: Option<&[u8]>) -> c_int {
    match a {
        Some(b"center") => ALIGN_CENTER,
        Some(b"end") | Some(b"right") => ALIGN_RIGHT,
        Some(b"justify") => ALIGN_JUSTIFY,
        _ => ALIGN_LEFT,
    }
}

fn symbol_font(font: Option<&[u8]>) -> bool {
    font.is_some_and(|f| f.eq_ignore_ascii_case(b"StarSymbol") || f.eq_ignore_ascii_case(b"OpenSymbol"))
}

fn add_paragraph(ctx: &OdpTextContext, node: &OdpNode, ls: &mut ListState, out: &mut Vec<SlideParagraph>) {
    let mut pc = OdpCascade::new();
    odp_cascade_add(&mut pc, ctx.styles, b"paragraph", node.attr(b"text:style-name"));
    if let (Some(prefix), true) = (ctx.outline_prefix, ls.level > 1) {
        let level_style = [glib::until_nul(prefix), ls.level.min(9).to_string().as_bytes()].concat();
        odp_cascade_add(&mut pc, ctx.styles, b"presentation", Some(&level_style));
    }
    odp_cascade_append(&mut pc, &ctx.base);
    let get = |key: &[u8]| odp_cascade_get(&pc, key);

    let mut p = SlideParagraph::new();
    p.size = odp_cascade_font_size(&pc, default_size(ctx));
    p.align = parse_align(get(b"fo:text-align"));
    p.space_before = odp_length(get(b"fo:margin-top"), 0.0);
    p.space_after = odp_length(get(b"fo:margin-bottom"), 0.0);
    let line = odp_percent(get(b"fo:line-height"));
    p.line_spacing = if line > 0.0 { line } else { 0.0 };
    let margin = odp_length(get(b"fo:margin-left"), 0.0);
    p.left = margin;
    p.indent = odp_length(get(b"fo:text-indent"), 0.0);

    if ls.level > 0 && ls.labelled {
        let lv = (ls.level.min(LIST_LEVELS as c_int) - 1) as usize;
        let l: Option<&OdpListLevel> = ls.list.map(|list| &list.levels[lv]).filter(|l| l.set);
        if l.shows_label() {
            match l {
                Some(l) if l.numbered => {
                    ls.counters[lv] = if ls.counters[lv] == 0 {
                        if l.start > 0 {
                            l.start
                        } else {
                            1
                        }
                    } else {
                        ls.counters[lv].wrapping_add(1)
                    };
                    p.bullet = Some(odp_list_label(l, ls.counters[lv]));
                }
                Some(l) => p.bullet = l.bullet.as_deref().map(|b| glib::until_nul(b).to_vec()),
                None => p.bullet = Some("•".as_bytes().to_vec()),
            }
            match l {
                Some(l) if l.label_alignment => {
                    p.left = l.margin_left;
                    p.indent = l.text_indent;
                }
                _ => {
                    let width = l.map_or(DEFAULT_LABEL_WIDTH, |l| l.min_label_width);
                    p.left = margin + l.map_or(0.0, |l| l.space_before) + width;
                    p.indent = -width;
                }
            }
            if let Some(l) = l {
                p.bullet_scale = l.size_percent;
                p.bullet_color = if l.color != 0xFFFF_FFFF { l.color } else { SLIDE_NO_COLOR };
                p.bullet_font = if symbol_font(l.font.as_deref()) { None } else { l.font.clone() };
                // Numbers take the text's size
                if l.numbered {
                    p.bullet_scale = 0.0;
                }
            }
        }
        // Deeper levels restart their numbering
        for c in ls.counters.iter_mut().skip(lv + 1) {
            *c = 0;
        }
    }

    let mut inl = Inline { ctx, para: &mut p, last_space: true };
    add_inline(&mut inl, node, &pc);
    // Trailing space of the paragraph
    if let Some(last) = p.runs.last_mut() {
        let keep = glib::until_nul(&last.text).iter().rposition(|&ch| !glib::is_space(ch)).map_or(0, |i| i + 1);
        last.text.truncate(keep);
    }
    out.push(p);
}

trait Labelled {
    fn shows_label(self) -> bool;
}

impl Labelled for Option<&OdpListLevel> {
    /// No level style, or one with a bullet or numbers
    fn shows_label(self) -> bool {
        self.is_none_or(|l| l.bullet.is_some() || l.numbered)
    }
}

fn add_block<'a>(ctx: &OdpTextContext<'a>, container: &OdpNode, ls: &mut ListState<'a>, out: &mut Vec<SlideParagraph>) {
    let mut first = true;
    for n in &container.children {
        if n.is(b"text:p") || n.is(b"text:h") {
            let mut para = *ls;
            para.labelled = ls.labelled && first;
            add_paragraph(ctx, n, &mut para, out);
            ls.counters = para.counters;
            first = false;
        } else if n.is(b"text:list") {
            let mut inner = *ls;
            if let Some(explicit) = odp_styles_list(ctx.styles, n.attr(b"text:style-name")) {
                inner.list = Some(explicit);
            }
            inner.level = ls.level + 1;
            let lv = (inner.level.min(LIST_LEVELS as c_int) - 1) as usize;
            // A new list numbers from its start unless it continues
            if n.attr(b"text:continue-numbering") != Some(b"true") && n.attr(b"text:continue-list").is_none() {
                for c in inner.counters.iter_mut().skip(lv) {
                    *c = 0;
                }
            }
            for item in &n.children {
                let header = item.is(b"text:list-header");
                if !header && !item.is(b"text:list-item") {
                    continue;
                }
                if let Some(start) = item.attr(b"text:start-value") {
                    inner.counters[lv] = glib::atoi(start).wrapping_sub(1);
                }
                inner.labelled = !header;
                add_block(ctx, item, &mut inner, out);
            }
            ls.counters = inner.counters;
            first = false;
        }
    }
}

/// The paragraphs of a container (a text box, a shape, a cell)
pub fn odp_text_paragraphs(ctx: &OdpTextContext, container: Option<&OdpNode>, out: &mut Vec<SlideParagraph>) {
    let Some(container) = container else { return };
    let mut ls = ListState { list: ctx.list, level: 0, labelled: false, counters: [0; LIST_LEVELS] };
    add_block(ctx, container, &mut ls, out);
}

// --- Tables ---

fn repeat_of(n: &OdpNode, name: &[u8]) -> u32 {
    let v = n.attr(name);
    (if v.is_none() { 1 } else { atoi(v) }).clamp(1, MAX_REPEAT) as u32
}

/// Rows or columns, looking inside their groups
fn collect<'n>(node: &'n OdpNode, name: &[u8], out: &mut Vec<&'n OdpNode>) {
    for n in &node.children {
        if n.is(name) {
            out.push(n);
        } else if n
            .name
            .as_deref()
            .is_some_and(|nm| nm.starts_with(b"table:table-") && (nm.ends_with(b"-rows") || nm.ends_with(b"-columns")))
        {
            collect(n, name, out);
        }
    }
}

/// Colour of a border (width, style, then the colour), SLIDE_NO_COLOR for none
fn border_color(border: Option<&[u8]>) -> u32 {
    let Some(b) = border.filter(|b| !b.windows(4).any(|w| w == b"none")) else { return SLIDE_NO_COLOR };
    let Some(hash) = b.iter().position(|&ch| ch == b'#').map(|i| &b[i..]) else { return 0x000000 };
    if hash.len() < 7 {
        return 0x000000;
    }
    odp_color(Some(&hash[..7]), 0x000000)
}

/// Part of the table template for a cell (as LibreOffice picks it)
fn template_part(table: &OdpNode, r: u32, c: u32, rows: u32, cols: u32) -> &'static [u8] {
    let on = |name: &[u8]| table.attr(name) == Some(b"true");
    let first_row = on(b"table:use-first-row-styles");
    let last_row = on(b"table:use-last-row-styles");
    let first_col = on(b"table:use-first-column-styles");
    let last_col = on(b"table:use-last-column-styles");
    let band_rows = on(b"table:use-banding-rows-styles");
    let band_cols = on(b"table:use-banding-columns-styles");
    if first_row && r == 0 {
        b"first-row"
    } else if last_row && r + 1 == rows {
        b"last-row"
    } else if first_col && c == 0 {
        b"first-column"
    } else if last_col && c + 1 == cols {
        b"last-column"
    } else if band_rows && (r + first_row as u32) & 1 == 1 {
        b"odd-rows"
    } else if band_cols && (c + first_col as u32) & 1 == 1 {
        b"odd-columns"
    } else {
        b"body"
    }
}

fn cell_fill(c: &OdpCascade) -> u32 {
    if let Some(fill) = odp_cascade_get(c, b"draw:fill") {
        return if fill == b"solid" {
            odp_color(odp_cascade_get(c, b"draw:fill-color"), SLIDE_NO_COLOR)
        } else {
            SLIDE_NO_COLOR
        };
    }
    odp_color(odp_cascade_get(c, b"fo:background-color"), SLIDE_NO_COLOR)
}

/// A table:table as a slide table
pub fn odp_text_table(ctx: &OdpTextContext, table: &OdpNode, width: f64, height: f64) -> Option<Box<SlideTable>> {
    let mut column_nodes = Vec::new();
    let mut row_nodes = Vec::new();
    collect(table, b"table:table-column", &mut column_nodes);
    collect(table, b"table:table-row", &mut row_nodes);

    // Columns as listed (repeated ones expanded)
    let mut col_widths: Vec<f64> = Vec::new();
    let mut col_styles: Vec<Option<&[u8]>> = Vec::new();
    for &n in &column_nodes {
        if col_widths.len() as u32 >= MAX_COLUMNS {
            break;
        }
        let mut cc = OdpCascade::new();
        odp_cascade_add(&mut cc, ctx.styles, b"table-column", n.attr(b"table:style-name"));
        let w = odp_length(odp_cascade_get(&cc, b"style:column-width"), 0.0);
        let mut k = repeat_of(n, b"table:number-columns-repeated");
        while k > 0 && (col_widths.len() as u32) < MAX_COLUMNS {
            col_widths.push(w);
            col_styles.push(n.attr(b"table:default-cell-style-name"));
            k -= 1;
        }
    }
    // Rows (repeated ones expanded) and the widest row
    let mut rows: Vec<&OdpNode> = Vec::new();
    let mut cols = col_widths.len() as u32;
    for &n in &row_nodes {
        let mut count: u32 = 0;
        for cell in &n.children {
            if cell.is(b"table:table-cell") || cell.is(b"table:covered-table-cell") {
                count = count.wrapping_add(repeat_of(cell, b"table:number-columns-repeated"));
            }
        }
        cols = cols.max(count.min(MAX_COLUMNS));
        for _ in 0..repeat_of(n, b"table:number-rows-repeated") {
            rows.push(n);
        }
    }
    if cols == 0 || rows.is_empty() {
        return None;
    }
    let nrows = (rows.len() as u32).min(MAX_CELLS / cols);
    let mut table_box = Box::new(SlideTable::new(nrows, cols));
    let t: &mut SlideTable = &mut table_box;
    let mut total = 0.0;
    for c in 0..cols as usize {
        let w = col_widths.get(c).copied().unwrap_or(0.0);
        t.col_widths[c] = w;
        total += w;
    }
    if total <= 0.0 {
        for c in 0..cols as usize {
            t.col_widths[c] = width / cols as f64;
        }
    }
    let template_name = table.attr(b"table:template-name");
    t.border = SLIDE_NO_COLOR;
    let mut border_seen = false;
    for r in 0..nrows {
        let row = rows[r as usize];
        let mut rc = OdpCascade::new();
        odp_cascade_add(&mut rc, ctx.styles, b"table-row", row.attr(b"table:style-name"));
        let mut h = odp_length(odp_cascade_get(&rc, b"style:row-height"), 0.0);
        if h <= 0.0 {
            h = odp_length(odp_cascade_get(&rc, b"style:min-row-height"), 0.0);
        }
        t.row_heights[r as usize] = if h > 0.0 { h } else { height / nrows as f64 };
        let row_default = row.attr(b"table:default-cell-style-name");
        let mut c: u32 = 0;
        for node in &row.children {
            if c >= cols {
                break;
            }
            let covered = node.is(b"table:covered-table-cell");
            if !covered && !node.is(b"table:table-cell") {
                continue;
            }
            let mut rep = repeat_of(node, b"table:number-columns-repeated");
            while rep > 0 && c < cols {
                let cell = &mut t.cells[(r * cols + c) as usize];
                if covered {
                    cell.merged = true;
                    rep -= 1;
                    c += 1;
                    continue;
                }
                let spans = node.attr(b"table:number-columns-spanned");
                let rspans = node.attr(b"table:number-rows-spanned");
                cell.col_span = (if spans.is_none() { 1 } else { atoi(spans) }).clamp(1, cols as c_int) as c_uint;
                cell.row_span = (if rspans.is_none() { 1 } else { atoi(rspans) }).clamp(1, nrows as c_int) as c_uint;

                let mut style = node.attr(b"table:style-name");
                if style.is_none() {
                    style = row_default;
                }
                if style.is_none() && (c as usize) < col_styles.len() {
                    style = col_styles[c as usize];
                }
                let mut cc = OdpCascade::new();
                odp_cascade_add(&mut cc, ctx.styles, b"table-cell", style);
                let mut part =
                    odp_styles_template_part(ctx.styles, template_name, template_part(table, r, c, nrows, cols));
                if part.is_none() {
                    part = odp_styles_template_part(ctx.styles, template_name, b"body");
                }
                odp_cascade_add(&mut cc, ctx.styles, b"table-cell", part);
                cell.fill = cell_fill(&cc);
                let mut valign = odp_cascade_get(&cc, b"draw:textarea-vertical-align");
                if valign.is_none() {
                    valign = odp_cascade_get(&cc, b"style:vertical-align");
                }
                cell.anchor = if valign == Some(b"middle") {
                    ANCHOR_MIDDLE
                } else if valign == Some(b"bottom") {
                    ANCHOR_BOTTOM
                } else {
                    ANCHOR_TOP
                };
                if !border_seen {
                    let mut border = odp_cascade_get(&cc, b"fo:border");
                    if border.is_none() {
                        border = odp_cascade_get(&cc, b"fo:border-bottom");
                    }
                    if border.is_some() {
                        t.border = border_color(border);
                        border_seen = true;
                    }
                }
                let mut sub = *ctx;
                sub.base.n = 0;
                odp_cascade_append(&mut sub.base, &cc);
                odp_cascade_append(&mut sub.base, &ctx.base);
                sub.list = None;
                sub.outline_prefix = None;
                if cell.fill != SLIDE_NO_COLOR {
                    sub.background = cell.fill;
                }
                let cell = &mut t.cells[(r * cols + c) as usize];
                odp_text_paragraphs(&sub, Some(node), &mut cell.paragraphs);
                rep -= 1;
                c += 1;
            }
        }
    }
    // Cells covered by a span
    for r in 0..nrows {
        for c in 0..cols {
            let Some(cell) = t.cell_at(r, c).filter(|cell| !cell.merged) else {
                continue;
            };
            let (row_span, col_span) = (cell.row_span, cell.col_span);
            for dr in 0..row_span {
                for dc in 0..col_span {
                    if let Some(o) = t.cell(r + dr, c + dc).filter(|_| dr > 0 || dc > 0) {
                        o.merged = true;
                    }
                }
            }
        }
    }
    Some(table_box)
}
