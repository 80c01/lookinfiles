//! Text and tables of OpenDocument drawings (src/office/odp_text.h): text:p
//! and text:h with their spans, lists with bullets and numbers, fields;
//! table:table with columns, rows, spans, cell styles and templates; as
//! slide_render paragraphs and tables. odp_styles stays in C.

use crate::glib::{self, cstr, GPtrArray, Gboolean};
use crate::office::odt_reader::{OdpCascade, OdpList, OdpListLevel, OdpNode, OdpStyles, LIST_LEVELS};
use crate::office::pptx_build::{SlideCell, SlideParagraph, SlideRun, SlideTable};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const DEFAULT_SIZE: f64 = 18.0;
const DEFAULT_LABEL_WIDTH: f64 = 17.0; // 0.6 cm
const MAX_CELLS: u32 = 4096;
const MAX_COLUMNS: u32 = 64;
const MAX_REPEAT: c_int = 256;
const SLIDE_NO_COLOR: u32 = 0xFFFF_FFFF;

// SlideAlign, SlideAnchor
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;
const ANCHOR_TOP: c_int = 0;
const ANCHOR_MIDDLE: c_int = 1;
const ANCHOR_BOTTOM: c_int = 2;

/// OdpTextContext (odp_text.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct OdpTextContext {
    pub(crate) styles: *const OdpStyles,
    pub(crate) base: OdpCascade, // the shape's styles, most specific first
    pub(crate) outline_prefix: *const c_char,
    pub(crate) list: *const OdpList,
    pub(crate) page_number: c_uint,
    pub(crate) footer: *const c_char,
    pub(crate) date_time: *const c_char,
    pub(crate) header: *const c_char,
    pub(crate) background: u32,
    pub(crate) default_size: f64,
}

extern "C" {
    // As odt_reader.rs and odp_reader.rs declare them
    fn odp_node_attr(node: *const OdpNode, name: *const c_char) -> *const c_char;
    fn odp_node_is(node: *const OdpNode, name: *const c_char) -> Gboolean;
    fn odp_length(value: *const c_char, fallback: f64) -> f64;
    fn odp_color(value: *const c_char, fallback: u32) -> u32;
    fn odp_percent(value: *const c_char) -> f64;
    fn odp_first_family(families: *const c_char) -> *mut c_char;
    fn odp_styles_font(styles: *const OdpStyles, face: *const c_char) -> *const c_char;
    fn odp_styles_list(styles: *const OdpStyles, name: *const c_char) -> *const OdpList;
    fn odp_styles_template_part(styles: *const OdpStyles, name: *const c_char, part: *const c_char) -> *const c_char;
    fn odp_list_label(level: *const OdpListLevel, n: c_int) -> *mut c_char;
    fn odp_cascade_add(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char, name: *const c_char);
    fn odp_cascade_append(c: *mut OdpCascade, other: *const OdpCascade);
    fn odp_cascade_get(c: *const OdpCascade, key: *const c_char) -> *const c_char;
    fn odp_cascade_get_either(c: *const OdpCascade, key: *const c_char, other: *const c_char, second: *mut Gboolean) -> *const c_char;
    fn odp_cascade_font_size(c: *const OdpCascade, fallback: f64) -> f64;
    fn slide_paragraph_new() -> *mut SlideParagraph;
    fn slide_paragraph_add_run(para: *mut SlideParagraph, text: *const c_char, len: isize) -> *mut SlideRun;
    fn slide_table_new(rows: c_uint, cols: c_uint) -> *mut SlideTable;
    fn slide_table_cell(table: *mut SlideTable, row: c_uint, col: c_uint) -> *mut SlideCell;
    fn g_utf8_strup(s: *const c_char, len: isize) -> *mut c_char;
    fn g_utf8_strdown(s: *const c_char, len: isize) -> *mut c_char;
}

/// The children of a node
unsafe fn children<'a>(n: *const OdpNode) -> &'a [*mut OdpNode] {
    let a = (*n).children;
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata.cast::<*mut OdpNode>(), (*a).len as usize)
    }
}

unsafe fn is(n: *const OdpNode, name: &CStr) -> bool {
    odp_node_is(n, name.as_ptr()) != 0
}

unsafe fn attr(n: *const OdpNode, name: &CStr) -> *const c_char {
    odp_node_attr(n, name.as_ptr())
}

unsafe fn get(c: &OdpCascade, key: &CStr) -> *const c_char {
    odp_cascade_get(c, key.as_ptr())
}

fn eq(p: *const c_char, s: &[u8]) -> bool {
    // SAFETY: p is NULL or a C string
    let v = unsafe { cstr(p) };
    v == Some(s)
}

/// atoi() of a C string (0 for NULL)
unsafe fn atoi(p: *const c_char) -> c_int {
    glib::atoi(cstr(p).unwrap_or_default())
}

fn default_size(ctx: &OdpTextContext) -> f64 {
    if ctx.default_size > 0.0 {
        ctx.default_size
    } else {
        DEFAULT_SIZE
    }
}

// --- Runs ---

struct Inline<'a> {
    ctx: &'a OdpTextContext,
    para: *mut SlideParagraph,
    last_space: bool, // collapse spaces, none at the start
}

fn is_dark(rgb: u32) -> bool {
    let lum = 0.299 * ((rgb >> 16) & 0xFF) as f64 + 0.587 * ((rgb >> 8) & 0xFF) as f64 + 0.114 * (rgb & 0xFF) as f64;
    lum < 128.0
}

/// Run properties from a cascade
unsafe fn style_run(ctx: &OdpTextContext, c: &OdpCascade, r: &mut SlideRun) {
    let mut is_family = 0;
    let font = odp_cascade_get_either(c, c"style:font-name".as_ptr(), c"fo:font-family".as_ptr(), &mut is_family);
    glib::g_free(r.font.cast());
    r.font = if is_family != 0 { odp_first_family(font) } else { glib::g_strdup(odp_styles_font(ctx.styles, font)) };
    r.size = odp_cascade_font_size(c, default_size(ctx));
    let weight = get(c, c"fo:font-weight");
    r.bold = (!weight.is_null() && (eq(weight, b"bold") || atoi(weight) >= 600)) as Gboolean;
    let style = get(c, c"fo:font-style");
    r.italic = (eq(style, b"italic") || eq(style, b"oblique")) as Gboolean;
    let under = get(c, c"style:text-underline-style");
    r.underline = (!under.is_null() && !eq(under, b"none")) as Gboolean;
    let strike = get(c, c"style:text-line-through-style");
    r.strike = (!strike.is_null() && !eq(strike, b"none")) as Gboolean;
    r.baseline = 0;
    if let Some(pos) = cstr(get(c, c"style:text-position")) {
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
    let mut automatic = 0;
    let color = odp_cascade_get_either(c, c"fo:color".as_ptr(), c"style:use-window-font-color".as_ptr(), &mut automatic);
    r.color = if color.is_null() || (automatic != 0 && eq(color, b"true")) {
        if is_dark(ctx.background) {
            0xFFFFFF
        } else {
            0x000000
        }
    } else if automatic != 0 {
        0x000000
    } else {
        odp_color(color, 0x000000)
    };
}

unsafe fn add_text(inl: &mut Inline, c: &OdpCascade, text: &[u8], collapse: bool) {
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
    let r = &mut *slide_paragraph_add_run(inl.para, s.as_ptr().cast(), s.len() as isize);
    style_run(inl.ctx, c, r);
    let transform = get(c, c"fo:text-transform");
    let up = eq(transform, b"uppercase");
    if up || eq(transform, b"lowercase") {
        let t = if up { g_utf8_strup(r.text, -1) } else { g_utf8_strdown(r.text, -1) };
        glib::g_free(r.text.cast());
        r.text = t;
    }
}

unsafe fn add_inline(inl: &mut Inline, node: *const OdpNode, c: &OdpCascade) {
    for &n in children(node) {
        let ctx = inl.ctx;
        if (*n).name.is_null() {
            add_text(inl, c, cstr((*n).text).unwrap_or_default(), true);
        } else if is(n, c"text:span") {
            let mut span = OdpCascade::new();
            odp_cascade_add(&mut span, ctx.styles, c"text".as_ptr(), attr(n, c"text:style-name"));
            odp_cascade_append(&mut span, c);
            add_inline(inl, n, &span);
        } else if is(n, c"text:s") {
            let count = attr(n, c"text:c");
            let k = if count.is_null() { 1 } else { atoi(count) }.clamp(1, 100);
            add_text(inl, c, &vec![b' '; k as usize], false);
        } else if is(n, c"text:tab") {
            add_text(inl, c, b"\t", false);
        } else if is(n, c"text:line-break") {
            add_text(inl, c, b"\n", false);
            inl.last_space = true;
        } else if is(n, c"text:page-number") {
            add_text(inl, c, ctx.page_number.to_string().as_bytes(), false);
        } else if is(n, c"presentation:footer") {
            add_text(inl, c, cstr(ctx.footer).unwrap_or_default(), true);
        } else if is(n, c"presentation:date-time") {
            add_text(inl, c, cstr(ctx.date_time).unwrap_or_default(), true);
        } else if is(n, c"presentation:header") {
            add_text(inl, c, cstr(ctx.header).unwrap_or_default(), true);
        } else if is(n, c"text:note") || is(n, c"office:annotation") || is(n, c"office:annotation-end") || is(n, c"text:bookmark-ref") {
            continue;
        } else {
            add_inline(inl, n, c); // text:a, fields, bookmarks...
        }
    }
}

// --- Paragraphs and lists ---

#[derive(Clone, Copy)]
struct ListState {
    list: *const OdpList,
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

unsafe fn add_paragraph(ctx: &OdpTextContext, node: *const OdpNode, ls: &mut ListState, out: *mut GPtrArray) {
    let mut pc = OdpCascade::new();
    odp_cascade_add(&mut pc, ctx.styles, c"paragraph".as_ptr(), attr(node, c"text:style-name"));
    if let (Some(prefix), true) = (cstr(ctx.outline_prefix), ls.level > 1) {
        let level_style = glib::cstring(&[prefix, ls.level.min(9).to_string().as_bytes()].concat());
        odp_cascade_add(&mut pc, ctx.styles, c"presentation".as_ptr(), level_style.as_ptr());
    }
    odp_cascade_append(&mut pc, &ctx.base);

    let p = &mut *slide_paragraph_new();
    p.size = odp_cascade_font_size(&pc, default_size(ctx));
    p.align = parse_align(cstr(get(&pc, c"fo:text-align")));
    p.space_before = odp_length(get(&pc, c"fo:margin-top"), 0.0);
    p.space_after = odp_length(get(&pc, c"fo:margin-bottom"), 0.0);
    let line = odp_percent(get(&pc, c"fo:line-height"));
    p.line_spacing = if line > 0.0 { line } else { 0.0 };
    let margin = odp_length(get(&pc, c"fo:margin-left"), 0.0);
    p.left = margin;
    p.indent = odp_length(get(&pc, c"fo:text-indent"), 0.0);

    if ls.level > 0 && ls.labelled {
        let lv = (ls.level.min(LIST_LEVELS as c_int) - 1) as usize;
        let l: Option<&OdpListLevel> = ls.list.as_ref().map(|list| &list.levels[lv]).filter(|l| l.set != 0);
        if l.is_none_or_labelled() {
            match l {
                Some(l) if l.numbered != 0 => {
                    ls.counters[lv] = if ls.counters[lv] == 0 {
                        if l.start > 0 {
                            l.start
                        } else {
                            1
                        }
                    } else {
                        ls.counters[lv].wrapping_add(1)
                    };
                    p.bullet = odp_list_label(l, ls.counters[lv]);
                }
                Some(l) => p.bullet = glib::g_strdup(l.bullet),
                None => p.bullet = glib::strdup("•".as_bytes()),
            }
            match l {
                Some(l) if l.label_alignment != 0 => {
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
                p.bullet_font = if symbol_font(cstr(l.font)) { null_mut() } else { glib::g_strdup(l.font) };
                // Numbers take the text's size
                if l.numbered != 0 {
                    p.bullet_scale = 0.0;
                }
            }
        }
        // Deeper levels restart their numbering
        for c in ls.counters.iter_mut().skip(lv + 1) {
            *c = 0;
        }
    }

    let mut inl = Inline { ctx, para: p, last_space: true };
    add_inline(&mut inl, node, &pc);
    // Trailing space of the paragraph
    let runs = p.runs;
    if !runs.is_null() && (*runs).len > 0 {
        let last = &mut *(*(*runs).pdata.add((*runs).len as usize - 1)).cast::<SlideRun>();
        if let Some(t) = cstr(last.text) {
            let keep = t.iter().rposition(|&ch| !glib::is_space(ch)).map_or(0, |i| i + 1);
            *last.text.add(keep) = 0;
        }
    }
    glib::g_ptr_array_add(out, (p as *mut SlideParagraph).cast());
}

trait Labelled {
    fn is_none_or_labelled(self) -> bool;
}

impl Labelled for Option<&OdpListLevel> {
    /// No level style, or one with a bullet or numbers
    fn is_none_or_labelled(self) -> bool {
        self.map_or(true, |l| !l.bullet.is_null() || l.numbered != 0)
    }
}

unsafe fn add_block(ctx: &OdpTextContext, container: *const OdpNode, ls: &mut ListState, out: *mut GPtrArray) {
    let mut first = true;
    for &n in children(container) {
        if is(n, c"text:p") || is(n, c"text:h") {
            let mut para = *ls;
            para.labelled = ls.labelled && first;
            add_paragraph(ctx, n, &mut para, out);
            ls.counters = para.counters;
            first = false;
        } else if is(n, c"text:list") {
            let mut inner = *ls;
            let explicit = odp_styles_list(ctx.styles, attr(n, c"text:style-name"));
            if !explicit.is_null() {
                inner.list = explicit;
            }
            inner.level = ls.level + 1;
            let lv = (inner.level.min(LIST_LEVELS as c_int) - 1) as usize;
            // A new list numbers from its start unless it continues
            if !eq(attr(n, c"text:continue-numbering"), b"true") && attr(n, c"text:continue-list").is_null() {
                for c in inner.counters.iter_mut().skip(lv) {
                    *c = 0;
                }
            }
            for &item in children(n) {
                let header = is(item, c"text:list-header");
                if !header && !is(item, c"text:list-item") {
                    continue;
                }
                let start = attr(item, c"text:start-value");
                if !start.is_null() {
                    inner.counters[lv] = atoi(start).wrapping_sub(1);
                }
                inner.labelled = !header;
                add_block(ctx, item, &mut inner, out);
            }
            ls.counters = inner.counters;
            first = false;
        }
    }
}

/// # Safety
/// `ctx` is an OdpTextContext; `container` NULL or an OdpNode; `out` an array
/// (opaque pointers: the Odp types are crate-private)
#[no_mangle]
pub unsafe extern "C" fn odp_text_paragraphs(ctx: *const c_void, container: *const c_void, out: *mut GPtrArray) {
    if container.is_null() {
        return;
    }
    let (ctx, container) = (&*ctx.cast::<OdpTextContext>(), container.cast::<OdpNode>());
    let mut ls = ListState { list: ctx.list, level: 0, labelled: false, counters: [0; LIST_LEVELS] };
    add_block(ctx, container, &mut ls, out);
}

// --- Tables ---

unsafe fn repeat_of(n: *const OdpNode, name: &CStr) -> u32 {
    let v = attr(n, name);
    (if v.is_null() { 1 } else { atoi(v) }).clamp(1, MAX_REPEAT) as u32
}

/// Rows or columns, looking inside their groups
unsafe fn collect(node: *const OdpNode, name: &CStr, out: &mut Vec<*const OdpNode>) {
    for &n in children(node) {
        if is(n, name) {
            out.push(n);
        } else if cstr((*n).name).is_some_and(|nm| nm.starts_with(b"table:table-") && (nm.ends_with(b"-rows") || nm.ends_with(b"-columns"))) {
            collect(n, name, out);
        }
    }
}

/// Colour of a border (width, style, then the colour), SLIDE_NO_COLOR for none
unsafe fn border_color(border: Option<&[u8]>) -> u32 {
    let Some(b) = border.filter(|b| !b.windows(4).any(|w| w == b"none")) else { return SLIDE_NO_COLOR };
    let Some(hash) = b.iter().position(|&ch| ch == b'#').map(|i| &b[i..]) else { return 0x000000 };
    if hash.len() < 7 {
        return 0x000000;
    }
    let c = glib::cstring(&hash[..7]);
    odp_color(c.as_ptr(), 0x000000)
}

/// Part of the table template for a cell (as LibreOffice picks it)
unsafe fn template_part(table: *const OdpNode, r: u32, c: u32, rows: u32, cols: u32) -> &'static CStr {
    let on = |name: &CStr| eq(attr(table, name), b"true");
    let first_row = on(c"table:use-first-row-styles");
    let last_row = on(c"table:use-last-row-styles");
    let first_col = on(c"table:use-first-column-styles");
    let last_col = on(c"table:use-last-column-styles");
    let band_rows = on(c"table:use-banding-rows-styles");
    let band_cols = on(c"table:use-banding-columns-styles");
    if first_row && r == 0 {
        c"first-row"
    } else if last_row && r + 1 == rows {
        c"last-row"
    } else if first_col && c == 0 {
        c"first-column"
    } else if last_col && c + 1 == cols {
        c"last-column"
    } else if band_rows && (r + first_row as u32) & 1 == 1 {
        c"odd-rows"
    } else if band_cols && (c + first_col as u32) & 1 == 1 {
        c"odd-columns"
    } else {
        c"body"
    }
}

unsafe fn cell_fill(c: &OdpCascade) -> u32 {
    let fill = get(c, c"draw:fill");
    if !fill.is_null() {
        return if eq(fill, b"solid") { odp_color(get(c, c"draw:fill-color"), SLIDE_NO_COLOR) } else { SLIDE_NO_COLOR };
    }
    odp_color(get(c, c"fo:background-color"), SLIDE_NO_COLOR)
}

/// # Safety
/// `ctx` is an OdpTextContext; `table` an OdpNode
#[no_mangle]
pub unsafe extern "C" fn odp_text_table(ctx: *const c_void, table: *const c_void, width: f64, height: f64) -> *mut c_void {
    let (ctx, table) = (&*ctx.cast::<OdpTextContext>(), table.cast::<OdpNode>());
    let mut column_nodes = Vec::new();
    let mut row_nodes = Vec::new();
    collect(table, c"table:table-column", &mut column_nodes);
    collect(table, c"table:table-row", &mut row_nodes);

    // Columns as listed (repeated ones expanded)
    let mut col_widths: Vec<f64> = Vec::new();
    let mut col_styles: Vec<*const c_char> = Vec::new();
    for &n in &column_nodes {
        if col_widths.len() as u32 >= MAX_COLUMNS {
            break;
        }
        let mut cc = OdpCascade::new();
        odp_cascade_add(&mut cc, ctx.styles, c"table-column".as_ptr(), attr(n, c"table:style-name"));
        let w = odp_length(get(&cc, c"style:column-width"), 0.0);
        let mut k = repeat_of(n, c"table:number-columns-repeated");
        while k > 0 && (col_widths.len() as u32) < MAX_COLUMNS {
            col_widths.push(w);
            col_styles.push(attr(n, c"table:default-cell-style-name"));
            k -= 1;
        }
    }
    // Rows (repeated ones expanded) and the widest row
    let mut rows: Vec<*const OdpNode> = Vec::new();
    let mut cols = col_widths.len() as u32;
    for &n in &row_nodes {
        let mut count: u32 = 0;
        for &cell in children(n) {
            if is(cell, c"table:table-cell") || is(cell, c"table:covered-table-cell") {
                count = count.wrapping_add(repeat_of(cell, c"table:number-columns-repeated"));
            }
        }
        cols = cols.max(count.min(MAX_COLUMNS));
        for _ in 0..repeat_of(n, c"table:number-rows-repeated") {
            rows.push(n);
        }
    }
    if cols == 0 || rows.is_empty() {
        return null_mut();
    }
    let nrows = (rows.len() as u32).min(MAX_CELLS / cols);
    let t = &mut *slide_table_new(nrows, cols);
    let mut total = 0.0;
    for c in 0..cols as usize {
        let w = col_widths.get(c).copied().unwrap_or(0.0);
        *t.col_widths.add(c) = w;
        total += w;
    }
    if total <= 0.0 {
        for c in 0..cols as usize {
            *t.col_widths.add(c) = width / cols as f64;
        }
    }
    let template_name = attr(table, c"table:template-name");
    t.border = SLIDE_NO_COLOR;
    let mut border_seen = false;
    for r in 0..nrows {
        let row = rows[r as usize];
        let mut rc = OdpCascade::new();
        odp_cascade_add(&mut rc, ctx.styles, c"table-row".as_ptr(), attr(row, c"table:style-name"));
        let mut h = odp_length(get(&rc, c"style:row-height"), 0.0);
        if h <= 0.0 {
            h = odp_length(get(&rc, c"style:min-row-height"), 0.0);
        }
        *t.row_heights.add(r as usize) = if h > 0.0 { h } else { height / nrows as f64 };
        let row_default = attr(row, c"table:default-cell-style-name");
        let mut c: u32 = 0;
        for &node in children(row) {
            if c >= cols {
                break;
            }
            let covered = is(node, c"table:covered-table-cell");
            if !covered && !is(node, c"table:table-cell") {
                continue;
            }
            let mut rep = repeat_of(node, c"table:number-columns-repeated");
            while rep > 0 && c < cols {
                let cell = &mut *slide_table_cell(t, r, c);
                if covered {
                    cell.merged = 1;
                    rep -= 1;
                    c += 1;
                    continue;
                }
                let spans = attr(node, c"table:number-columns-spanned");
                let rspans = attr(node, c"table:number-rows-spanned");
                cell.col_span = (if spans.is_null() { 1 } else { atoi(spans) }).clamp(1, cols as c_int) as c_uint;
                cell.row_span = (if rspans.is_null() { 1 } else { atoi(rspans) }).clamp(1, nrows as c_int) as c_uint;

                let mut style = attr(node, c"table:style-name");
                if style.is_null() {
                    style = row_default;
                }
                if style.is_null() && (c as usize) < col_styles.len() {
                    style = col_styles[c as usize];
                }
                let mut cc = OdpCascade::new();
                odp_cascade_add(&mut cc, ctx.styles, c"table-cell".as_ptr(), style);
                let mut part = odp_styles_template_part(ctx.styles, template_name, template_part(table, r, c, nrows, cols).as_ptr());
                if part.is_null() {
                    part = odp_styles_template_part(ctx.styles, template_name, c"body".as_ptr());
                }
                odp_cascade_add(&mut cc, ctx.styles, c"table-cell".as_ptr(), part);
                cell.fill = cell_fill(&cc);
                let mut valign = get(&cc, c"draw:textarea-vertical-align");
                if valign.is_null() {
                    valign = get(&cc, c"style:vertical-align");
                }
                cell.anchor = if eq(valign, b"middle") {
                    ANCHOR_MIDDLE
                } else if eq(valign, b"bottom") {
                    ANCHOR_BOTTOM
                } else {
                    ANCHOR_TOP
                };
                if !border_seen {
                    let mut border = get(&cc, c"fo:border");
                    if border.is_null() {
                        border = get(&cc, c"fo:border-bottom");
                    }
                    if !border.is_null() {
                        t.border = border_color(cstr(border));
                        border_seen = true;
                    }
                }
                let mut sub = *ctx;
                sub.base.n = 0;
                odp_cascade_append(&mut sub.base, &cc);
                odp_cascade_append(&mut sub.base, &ctx.base);
                sub.list = null();
                sub.outline_prefix = null();
                if cell.fill != SLIDE_NO_COLOR {
                    sub.background = cell.fill;
                }
                odp_text_paragraphs((&sub as *const OdpTextContext).cast(), node.cast(), cell.paragraphs);
                rep -= 1;
                c += 1;
            }
        }
    }
    // Cells covered by a span
    for r in 0..nrows {
        for c in 0..cols {
            let cell = &*slide_table_cell(t, r, c);
            if cell.merged != 0 {
                continue;
            }
            let (row_span, col_span) = (cell.row_span, cell.col_span);
            for dr in 0..row_span {
                for dc in 0..col_span {
                    let o = slide_table_cell(t, r + dr, c + dc);
                    if !o.is_null() && (dr > 0 || dc > 0) {
                        (*o).merged = 1;
                    }
                }
            }
        }
    }
    (t as *mut SlideTable).cast()
}
