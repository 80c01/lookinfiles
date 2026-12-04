//! OpenDocument text drawn page by page (src/office/odt_reader.h): the
//! element tree and the styles of odp_styles.c (still C) written with
//! doc_writer.

use crate::capi::preview_doc::PreviewDoc;
use crate::formats::zip_reader::{zip_reader_free, zip_reader_get_size, zip_reader_has, zip_reader_open, zip_reader_read, ZipReader};
use crate::formats::zip_xml::zip_xml_resolve;
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, GHashTable, GPtrArray, Gboolean};
use crate::office::doc_writer::{
    doc_model_free, doc_page_setup_init, doc_para_init, doc_run_init, doc_writer_cell_end, doc_writer_cell_start, doc_writer_end_paragraph, doc_writer_finish_model, doc_writer_image, doc_writer_length, doc_writer_new, doc_writer_page_break, doc_writer_row_end, doc_writer_row_start, doc_writer_table_end, doc_writer_table_start, doc_writer_text, DocModel, DocPageSetup, DocPara, DocRun, DocWriter,
};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

const MAX_PART: usize = 64 * 1024 * 1024;
const MAX_IMAGE: usize = 16 * 1024 * 1024; // one picture
const MAX_IMAGES_TOTAL: usize = 48 * 1024 * 1024; // all the pictures
const MAX_STORY_TEXT: usize = 4096; // header, footer
const MAX_REPEAT: c_int = 64; // repeated cells
const DEFAULT_SIZE: f64 = 12.0;
const DEFAULT_LABEL_WIDTH: f64 = 18.0; // list labels without a width
const LINE_BREAK: &[u8] = "\u{2028}".as_bytes();
pub(crate) const LIST_LEVELS: usize = 10; // ODP_LIST_LEVELS
pub(crate) const CASCADE_MAX: usize = 48; // ODP_CASCADE_MAX
const COLOR_NONE: u32 = 0xFFFF_FFFF;
const IO_ERROR_INVALID_DATA: c_int = 35;
// PreviewAlign
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;

/// OdpNode (odp_styles.h): an element, or a run of text (name NULL)
#[repr(C)]
pub(crate) struct OdpNode {
    pub(crate) name: *mut c_char,
    pub(crate) attr_names: *mut *mut c_char,
    pub(crate) attr_values: *mut *mut c_char,
    pub(crate) text: *mut c_char,
    pub(crate) children: *mut GPtrArray,
}

/// OdpListLevel (odp_styles.h)
#[repr(C)]
pub(crate) struct OdpListLevel {
    pub(crate) set: Gboolean,
    pub(crate) numbered: Gboolean,
    pub(crate) bullet: *mut c_char,
    pub(crate) num_format: *mut c_char,
    pub(crate) num_prefix: *mut c_char,
    pub(crate) num_suffix: *mut c_char,
    pub(crate) start: c_int,
    pub(crate) space_before: f64,
    pub(crate) min_label_width: f64,
    pub(crate) label_alignment: Gboolean,
    pub(crate) margin_left: f64,
    pub(crate) text_indent: f64,
    pub(crate) font: *mut c_char,
    pub(crate) size_percent: f64,
    pub(crate) color: u32,
}

/// OdpList
#[repr(C)]
pub(crate) struct OdpList {
    pub(crate) levels: [OdpListLevel; LIST_LEVELS],
}

/// The first fields of OdpStyles (odp_styles.h)
#[repr(C)]
pub(crate) struct OdpStyles {
    pub(crate) styles: *mut GHashTable,
    pub(crate) defaults: *mut GHashTable,
    pub(crate) lists: *mut GHashTable,
    pub(crate) fonts: *mut GHashTable,
    pub(crate) gradients: *mut GHashTable,
    pub(crate) images: *mut GHashTable,
    pub(crate) layouts: *mut GHashTable,
    pub(crate) masters: *mut GHashTable,
    pub(crate) templates: *mut GHashTable,
    pub(crate) first_master: *mut c_char,
}

/// OdpCascade
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct OdpCascade {
    pub(crate) chain: [*const c_void; CASCADE_MAX],
    pub(crate) n: c_uint,
}

impl OdpCascade {
    pub(crate) fn new() -> OdpCascade {
        OdpCascade { chain: [null(); CASCADE_MAX], n: 0 }
    }
}

extern "C" {
    fn odp_node_parse(zip: *mut c_void, part: *const c_char, max_size: usize, optional: Gboolean, error: *mut *mut c_void) -> *mut OdpNode;
    fn odp_node_free(node: *mut OdpNode);
    fn odp_node_attr(node: *const OdpNode, name: *const c_char) -> *const c_char;
    fn odp_node_child(node: *const OdpNode, name: *const c_char) -> *mut OdpNode;
    fn odp_node_find(node: *const OdpNode, name: *const c_char) -> *mut OdpNode;
    fn odp_node_is(node: *const OdpNode, name: *const c_char) -> Gboolean;
    fn odp_node_text(node: *const OdpNode) -> *mut c_char;
    fn odp_length(value: *const c_char, fallback: f64) -> f64;
    fn odp_color(value: *const c_char, fallback: u32) -> u32;
    fn odp_first_family(families: *const c_char) -> *mut c_char;
    fn odp_styles_new() -> *mut OdpStyles;
    fn odp_styles_free(styles: *mut OdpStyles);
    fn odp_styles_add(styles: *mut OdpStyles, root: *const OdpNode);
    fn odp_styles_font(styles: *const OdpStyles, face: *const c_char) -> *const c_char;
    fn odp_styles_list(styles: *const OdpStyles, name: *const c_char) -> *const OdpList;
    fn odp_styles_page_size(styles: *const OdpStyles, master: *const c_char, width: *mut f64, height: *mut f64) -> Gboolean;
    fn odp_styles_page_margins(styles: *const OdpStyles, master: *const c_char, margins: *mut f64) -> Gboolean;
    fn odp_list_label(level: *const OdpListLevel, n: c_int) -> *mut c_char;
    fn odp_cascade_add(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char, name: *const c_char);
    fn odp_cascade_add_default(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char);
    fn odp_cascade_append(c: *mut OdpCascade, other: *const OdpCascade);
    fn odp_cascade_get(c: *const OdpCascade, key: *const c_char) -> *const c_char;
    fn odp_cascade_get_either(c: *const OdpCascade, key: *const c_char, other: *const c_char, second: *mut Gboolean) -> *const c_char;
    fn odp_cascade_get_explicit(c: *const OdpCascade, key: *const c_char) -> *const c_char;
    fn odp_cascade_font_size(c: *const OdpCascade, fallback: f64) -> f64;
    fn doc_pages_preview(title: *const c_char, subtitle: *const c_char, setup: *const DocPageSetup, header: *const DocModel, body: *const DocModel, footer: *const DocModel, note: *const c_char, zoom: f64) -> *mut PreviewDoc;
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

/// OdtDocument (odt_reader.h): a text document read
#[repr(C)]
pub struct OdtDocument {
    body: *mut DocModel,
    header: *mut DocModel, // of the master page, NULL: none
    footer: *mut DocModel,
    page: DocPageSetup,
    title: *mut c_char, // meta.xml, NULL: none
    author: *mut c_char,
    truncated: Gboolean, // stopped after max_text characters
}

#[derive(Clone, Copy)]
struct Ctx {
    zip: *mut ZipReader,
    styles: *const OdpStyles,
    w: *mut DocWriter,
    max_text: usize,
    truncated: bool,
    image_bytes: *mut usize,
    default_size: f64,
    last_space: bool, // collapse white space: a space written last
}

#[derive(Clone, Copy)]
struct ListState {
    list: *const OdpList,
    level: c_int,   // 1-based, 0: not in a list
    labelled: bool, // first paragraph of a list item
    counters: [c_int; LIST_LEVELS],
}

const NO_LIST: ListState = ListState { list: null(), level: 0, labelled: false, counters: [0; LIST_LEVELS] };

unsafe fn is(n: *const OdpNode, name: &CStr) -> bool {
    odp_node_is(n, name.as_ptr()) != 0
}

unsafe fn node_attr<'a>(n: *const OdpNode, name: &CStr) -> Option<&'a [u8]> {
    cstr(odp_node_attr(n, name.as_ptr()))
}

unsafe fn children<'a>(n: *const OdpNode) -> &'a [*mut OdpNode] {
    glib::ptr_array_items::<OdpNode>((*n).children)
}

unsafe fn get<'a>(c: &OdpCascade, key: &CStr) -> Option<&'a [u8]> {
    cstr(odp_cascade_get(c, key.as_ptr()))
}

// ---- Runs ----

/// Run properties from a cascade; the family to free with it
unsafe fn style_run(ctx: &Ctx, c: &OdpCascade, link: bool, r: &mut DocRun) -> *mut c_char {
    doc_run_init(r);
    let mut is_family: Gboolean = 0;
    let font = odp_cascade_get_either(c, c"style:font-name".as_ptr(), c"fo:font-family".as_ptr(), &mut is_family);
    let font_out = if is_family != 0 { odp_first_family(font) } else { glib::g_strdup(odp_styles_font(ctx.styles, font)) };
    r.font = font_out;
    r.size = odp_cascade_font_size(c, ctx.default_size);
    r.bold = get(c, c"fo:font-weight").is_some_and(|w| w == b"bold" || glib::atoi(w) >= 600) as Gboolean;
    r.italic = get(c, c"fo:font-style").is_some_and(|s| s == b"italic" || s == b"oblique") as Gboolean;
    r.underline = get(c, c"style:text-underline-style").is_some_and(|u| u != b"none") as Gboolean;
    r.strike = get(c, c"style:text-line-through-style").is_some_and(|s| s != b"none") as Gboolean;
    r.caps = (get(c, c"fo:text-transform") == Some(b"uppercase") || get(c, c"fo:font-variant") == Some(b"small-caps")) as Gboolean;
    if let Some(pos) = get(c, c"style:text-position") {
        let v = glib::ascii_strtod(pos).0;
        if pos.starts_with(b"super") || v > 0.0 {
            r.vert = 1;
        } else if pos.starts_with(b"sub") || v < 0.0 {
            r.vert = -1;
        }
    }
    let mut automatic: Gboolean = 0;
    let color = odp_cascade_get_either(c, c"fo:color".as_ptr(), c"style:use-window-font-color".as_ptr(), &mut automatic);
    if !color.is_null() && automatic == 0 {
        r.color = odp_color(color, COLOR_NONE);
    }
    let bg = odp_cascade_get(c, c"fo:background-color".as_ptr());
    if cstr(bg).is_some_and(|b| b != b"transparent") {
        r.highlight = odp_color(bg, COLOR_NONE);
    }
    r.link = link as Gboolean;
    font_out
}

unsafe fn write_text(ctx: &mut Ctx, c: &OdpCascade, text: &[u8], collapse: bool, link: bool) {
    if ctx.truncated {
        return;
    }
    let mut s = Vec::with_capacity(text.len());
    for &b in text {
        let space = b == b' ' || b == b'\t' || b == b'\n' || b == b'\r';
        if collapse && space {
            if !ctx.last_space {
                s.push(b' ');
            }
            ctx.last_space = true;
        } else {
            s.push(b);
            ctx.last_space = false;
        }
    }
    if !s.is_empty() {
        let mut run: DocRun = std::mem::zeroed();
        let font = style_run(ctx, c, link, &mut run);
        doc_writer_text(ctx.w, s.as_ptr().cast(), s.len() as isize, &run);
        glib::g_free(font.cast());
        if doc_writer_length(ctx.w) >= ctx.max_text {
            ctx.truncated = true;
        }
    }
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

unsafe fn write_picture(ctx: &mut Ctx, frame: *const OdpNode) {
    let image = odp_node_child(frame, c"draw:image".as_ptr());
    let Some(href) = node_attr(image, c"xlink:href") else {
        return;
    };
    let width = odp_length(odp_node_attr(frame, c"svg:width".as_ptr()), 0.0);
    let mut bytes = null_mut();
    if find(href, b"://").is_none() {
        let h = cstring(href);
        let part = zip_xml_resolve(c"".as_ptr(), h.as_ptr());
        let size = zip_reader_get_size(ctx.zip, part);
        if size > 0 && *ctx.image_bytes + size as usize <= MAX_IMAGES_TOTAL {
            bytes = zip_reader_read(ctx.zip, part, MAX_IMAGE, null_mut());
            *ctx.image_bytes += if bytes.is_null() { 0 } else { g_bytes_get_size(bytes) };
        }
        glib::g_free(part.cast());
    }
    let name = cstring(&href[href.iter().rposition(|&c| c == b'/').map_or(0, |s| s + 1)..]);
    doc_writer_image(ctx.w, bytes, width, name.as_ptr());
    if !bytes.is_null() {
        g_bytes_unref(bytes);
    }
    ctx.last_space = false;
}

/// A cascade of a style (and its parents) followed by c
unsafe fn cascade_over(ctx: &Ctx, family: &CStr, name: *const c_char, c: &OdpCascade) -> OdpCascade {
    let mut inner = OdpCascade::new();
    odp_cascade_add(&mut inner, ctx.styles, family.as_ptr(), name);
    odp_cascade_append(&mut inner, c);
    inner
}

unsafe fn write_inline(ctx: &mut Ctx, node: *const OdpNode, c: &OdpCascade, link: bool) {
    for &n in children(node) {
        if ctx.truncated {
            break;
        }
        if (*n).name.is_null() {
            write_text(ctx, c, cstr((*n).text).unwrap_or_default(), true, link);
        } else if is(n, c"text:span") {
            let span = cascade_over(ctx, c"text", odp_node_attr(n, c"text:style-name".as_ptr()), c);
            write_inline(ctx, n, &span, link);
        } else if is(n, c"text:a") {
            write_inline(ctx, n, c, true);
        } else if is(n, c"text:s") {
            let k = node_attr(n, c"text:c").map_or(1, glib::atoi).clamp(1, 100);
            write_text(ctx, c, &vec![b' '; k as usize], false, link);
        } else if is(n, c"text:tab") {
            write_text(ctx, c, b"\t", false, link);
        } else if is(n, c"text:line-break") {
            write_text(ctx, c, LINE_BREAK, false, link);
            ctx.last_space = true;
        } else if is(n, c"draw:frame") {
            if !odp_node_child(n, c"draw:image".as_ptr()).is_null() {
                write_picture(ctx, n);
            } else {
                write_inline(ctx, n, c, link); // text boxes: their text in the line
            }
        } else if is(n, c"text:p") || is(n, c"text:h") {
            // A paragraph of a text box
            if !ctx.last_space {
                write_text(ctx, c, b" ", false, link);
                ctx.last_space = true;
            }
            let inner = cascade_over(ctx, c"paragraph", odp_node_attr(n, c"text:style-name".as_ptr()), c);
            write_inline(ctx, n, &inner, link);
        } else if is(n, c"text:note")
            || is(n, c"office:annotation")
            || is(n, c"office:annotation-end")
            || is(n, c"text:soft-page-break")
            || is(n, c"draw:custom-shape")
            || is(n, c"text:tracked-changes")
        {
            continue;
        } else {
            write_inline(ctx, n, c, link); // fields, bookmarks, text:sequence...
        }
    }
}

// ---- Paragraphs and lists ----

fn parse_align(a: Option<&[u8]>) -> c_int {
    match a {
        Some(b"center") => ALIGN_CENTER,
        Some(b"end" | b"right") => ALIGN_RIGHT,
        Some(b"justify") => ALIGN_JUSTIFY,
        _ => ALIGN_LEFT,
    }
}

fn symbol_font(font: Option<&[u8]>) -> bool {
    font.is_some_and(|f| f.eq_ignore_ascii_case(b"StarSymbol") || f.eq_ignore_ascii_case(b"OpenSymbol"))
}

/// Label of the list item the paragraph starts (None: none), its indents
/// set on para; and the label's font
unsafe fn list_label(ls: &mut ListState, para: &mut DocPara, margin: f64) -> (Option<Vec<u8>>, Option<CString>) {
    if ls.level == 0 || !ls.labelled {
        return (None, None);
    }
    let lv = (ls.level.min(LIST_LEVELS as c_int) - 1) as usize;
    let l = if !ls.list.is_null() && (*ls.list).levels[lv].set != 0 { Some(&(*ls.list).levels[lv]) } else { None };
    let mut label = None;
    let mut label_font = None;
    match l {
        Some(l) if l.numbered != 0 => {
            ls.counters[lv] = if ls.counters[lv] == 0 { if l.start > 0 { l.start } else { 1 } } else { ls.counters[lv].wrapping_add(1) };
            label = glib::take(odp_list_label(l, ls.counters[lv]));
        }
        None => label = Some("\u{2022}".as_bytes().to_vec()),
        Some(l) if !l.bullet.is_null() => {
            label = cstr(l.bullet).map(|b| b.to_vec());
            if !symbol_font(cstr(l.font)) {
                label_font = cstr(l.font).map(cstring);
            }
        }
        _ => {}
    }
    match l {
        Some(l) if l.label_alignment != 0 => {
            para.left = l.margin_left;
            para.first = l.text_indent;
        }
        _ => {
            let width = match l {
                Some(l) if l.min_label_width > 0.0 => l.min_label_width,
                _ => DEFAULT_LABEL_WIDTH,
            };
            para.left = margin + l.map_or(0.0, |l| l.space_before) + width;
            para.first = -width;
        }
    }
    // Deeper levels restart their numbering
    for k in lv + 1..LIST_LEVELS {
        ls.counters[k] = 0;
    }
    (label, label_font)
}

unsafe fn length(c: &OdpCascade, key: &CStr) -> f64 {
    odp_length(odp_cascade_get(c, key.as_ptr()), 0.0)
}

unsafe fn write_paragraph(ctx: &mut Ctx, node: *const OdpNode, ls: &mut ListState, body: bool) {
    let mut pc = OdpCascade::new();
    odp_cascade_add(&mut pc, ctx.styles, c"paragraph".as_ptr(), odp_node_attr(node, c"text:style-name".as_ptr()));
    odp_cascade_add_default(&mut pc, ctx.styles, c"paragraph".as_ptr());
    let explicit = |key: &CStr| cstr(odp_cascade_get_explicit(&pc, key.as_ptr()));
    if body && explicit(c"fo:break-before") == Some(b"page") {
        doc_writer_page_break(ctx.w);
    }
    let mut para: DocPara = std::mem::zeroed();
    doc_para_init(&mut para);
    para.align = parse_align(get(&pc, c"fo:text-align"));
    let margin = length(&pc, c"fo:margin-left");
    para.left = margin;
    para.right = length(&pc, c"fo:margin-right");
    para.first = length(&pc, c"fo:text-indent");
    para.before = length(&pc, c"fo:margin-top");
    para.after = length(&pc, c"fo:margin-bottom");
    if is(node, c"text:h") {
        para.outline = node_attr(node, c"text:outline-level").map_or(1, glib::atoi).clamp(1, 9);
    }
    let (label, label_font) = list_label(ls, &mut para, margin);
    ctx.last_space = true;
    write_inline(ctx, node, &pc, false);
    let mut label_run: DocRun = std::mem::zeroed();
    let font = style_run(ctx, &pc, false, &mut label_run);
    if let Some(f) = &label_font {
        label_run.font = f.as_ptr();
    }
    let label = label.map(|l| cstring(&l));
    doc_writer_end_paragraph(ctx.w, &para, label.as_ref().map_or(null(), |l| l.as_ptr()), &label_run);
    glib::g_free(font.cast());
    if body && explicit(c"fo:break-after") == Some(b"page") {
        doc_writer_page_break(ctx.w);
    }
}

unsafe fn write_list(ctx: &mut Ctx, n: *const OdpNode, ls: &mut ListState, body: bool) {
    let mut inner = *ls;
    let explicit = odp_styles_list(ctx.styles, odp_node_attr(n, c"text:style-name".as_ptr()));
    if !explicit.is_null() {
        inner.list = explicit;
    }
    inner.level = ls.level + 1;
    let top = (inner.level.min(LIST_LEVELS as c_int) - 1) as usize;
    // A new list numbers from its start unless it continues
    if node_attr(n, c"text:continue-numbering") != Some(b"true") && node_attr(n, c"text:continue-list").is_none() {
        for k in top..LIST_LEVELS {
            inner.counters[k] = 0;
        }
    }
    for &item in children(n) {
        if ctx.truncated {
            break;
        }
        let header = is(item, c"text:list-header");
        if !header && !is(item, c"text:list-item") {
            continue;
        }
        if let Some(start) = node_attr(item, c"text:start-value") {
            inner.counters[top] = glib::atoi(start).wrapping_sub(1);
        }
        inner.labelled = !header;
        write_blocks(ctx, item, &mut inner, body);
    }
    ls.counters = inner.counters;
}

unsafe fn attr_count(n: *const OdpNode, attr: &CStr) -> c_uint {
    node_attr(n, attr).map_or(1, |v| glib::atoi(v).clamp(1, MAX_REPEAT) as c_uint)
}

unsafe fn write_rows(ctx: &mut Ctx, group: *const OdpNode, header: bool) {
    for &row in children(group) {
        if ctx.truncated {
            break;
        }
        if is(row, c"table:table-header-rows") {
            write_rows(ctx, row, true);
            continue;
        }
        if is(row, c"table:table-rows") || is(row, c"table:table-row-group") {
            write_rows(ctx, row, header);
            continue;
        }
        if !is(row, c"table:table-row") {
            continue;
        }
        doc_writer_row_start(ctx.w, header as Gboolean);
        for &cell in children(row) {
            if !is(cell, c"table:table-cell") {
                continue; // table:covered-table-cell: part of a spanned cell
            }
            for _ in 0..attr_count(cell, c"table:number-columns-repeated") {
                doc_writer_cell_start(ctx.w, attr_count(cell, c"table:number-columns-spanned"));
                let mut none = NO_LIST;
                write_blocks(ctx, cell, &mut none, false);
                doc_writer_cell_end(ctx.w);
            }
        }
        doc_writer_row_end(ctx.w);
    }
}

unsafe fn write_blocks(ctx: &mut Ctx, container: *const OdpNode, ls: &mut ListState, body: bool) {
    if container.is_null() {
        return;
    }
    let mut first = true;
    for &n in children(container) {
        if ctx.truncated {
            break;
        }
        if (*n).name.is_null() {
            continue;
        }
        if is(n, c"text:p") || is(n, c"text:h") {
            let mut para = *ls;
            para.labelled = ls.labelled && first;
            write_paragraph(ctx, n, &mut para, body);
            ls.counters = para.counters;
            first = false;
        } else if is(n, c"text:list") {
            write_list(ctx, n, ls, body);
            first = false;
        } else if is(n, c"table:table") {
            doc_writer_table_start(ctx.w);
            write_rows(ctx, n, false);
            doc_writer_table_end(ctx.w);
            first = false;
        } else if [
            c"text:section",
            c"text:index-body",
            c"text:table-of-content",
            c"text:alphabetical-index",
            c"text:illustration-index",
            c"text:table-index",
            c"text:user-index",
            c"text:bibliography",
            c"text:object-index",
        ]
        .iter()
        .any(|name| is(n, name))
        {
            write_blocks(ctx, n, ls, body);
        }
        // Index sources, sequence declarations, forms: nothing shown
    }
}

// ---- Document ----

unsafe fn meta_text(meta: *const OdpNode, name: &CStr) -> *mut c_char {
    let n = if meta.is_null() { null_mut() } else { odp_node_find(meta, name.as_ptr()) };
    let text = if n.is_null() { None } else { glib::take(odp_node_text(n)) };
    match text.as_deref().map(glib::strip) {
        Some(t) if !t.is_empty() => glib::strdup(t),
        _ => null_mut(),
    }
}

/// The master page of the text: "Standard", else the first one
unsafe fn master_name(styles: *const OdpStyles) -> *const c_char {
    if g_hash_table_contains((*styles).masters, c"Standard".as_ptr().cast()) != 0 {
        return c"Standard".as_ptr();
    }
    (*styles).first_master
}

/// Header or footer of the master page
unsafe fn read_story(base: &Ctx, master: *const OdpNode, element: &CStr, font: *const c_char) -> *mut DocModel {
    let story = if master.is_null() { null_mut() } else { odp_node_child(master, element.as_ptr()) };
    if story.is_null() || node_attr(story, c"style:display") == Some(b"false") {
        return null_mut();
    }
    let mut ctx = *base;
    ctx.w = doc_writer_new(font, base.default_size);
    ctx.max_text = MAX_STORY_TEXT;
    ctx.truncated = false;
    let mut none = NO_LIST;
    write_blocks(&mut ctx, story, &mut none, false);
    doc_writer_finish_model(ctx.w)
}

/// # Safety
/// `doc` is NULL or from odt_reader_read().
#[no_mangle]
pub unsafe extern "C" fn odt_document_free(doc: *mut OdtDocument) {
    if doc.is_null() {
        return;
    }
    let d = &*doc;
    doc_model_free(d.body);
    doc_model_free(d.header);
    doc_model_free(d.footer);
    glib::g_free(d.title.cast());
    glib::g_free(d.author.cast());
    glib::g_free(doc.cast());
}

/// # Safety
/// `zip` is a ZipReader, `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn odt_reader_read(zip: *mut ZipReader, max_text: usize, error: *mut *mut c_void) -> *mut OdtDocument {
    if zip_reader_has(zip, c"content.xml".as_ptr()) == 0 {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not an OpenDocument file (no content.xml)").as_ptr());
        return null_mut();
    }
    let content = odp_node_parse(zip.cast(), c"content.xml".as_ptr(), MAX_PART, 0, error);
    if content.is_null() {
        return null_mut();
    }
    let styles_root = odp_node_parse(zip.cast(), c"styles.xml".as_ptr(), MAX_PART, 1, null_mut());
    let meta = odp_node_parse(zip.cast(), c"meta.xml".as_ptr(), 1024 * 1024, 1, null_mut());
    let styles = odp_styles_new();
    if !styles_root.is_null() {
        odp_styles_add(styles, styles_root);
    }
    odp_styles_add(styles, content);

    // Normal text: the default paragraph style
    let mut normal = OdpCascade::new();
    odp_cascade_add(&mut normal, styles, c"paragraph".as_ptr(), c"Standard".as_ptr());
    odp_cascade_add_default(&mut normal, styles, c"paragraph".as_ptr());
    let mut is_family: Gboolean = 0;
    let face = odp_cascade_get_either(&normal, c"style:font-name".as_ptr(), c"fo:font-family".as_ptr(), &mut is_family);
    let font = if is_family != 0 { odp_first_family(face) } else { glib::g_strdup(odp_styles_font(styles, face)) };
    let mut image_bytes: usize = 0;
    let mut ctx = Ctx { zip, styles, w: null_mut(), max_text: max_text.max(1), truncated: false, image_bytes: &mut image_bytes, default_size: odp_cascade_font_size(&normal, DEFAULT_SIZE), last_space: true };

    let doc = glib::g_malloc0(std::mem::size_of::<OdtDocument>()).cast::<OdtDocument>();
    let d = &mut *doc;
    let master = master_name(styles);
    doc_page_setup_init(&mut d.page);
    let mut margins = [0.0f64; 4];
    odp_styles_page_size(styles, master, &mut d.page.width, &mut d.page.height);
    if odp_styles_page_margins(styles, master, margins.as_mut_ptr()) != 0 {
        // The header and footer are inside the margins
        d.page.top = margins[0];
        d.page.header = margins[0];
        d.page.bottom = margins[1];
        d.page.footer = margins[1];
        d.page.left = margins[2];
        d.page.right = margins[3];
    }
    let master_node = if master.is_null() { null() } else { glib::g_hash_table_lookup((*styles).masters, master.cast()) as *const OdpNode };
    d.header = read_story(&ctx, master_node, c"style:header", font);
    d.footer = read_story(&ctx, master_node, c"style:footer", font);

    ctx.w = doc_writer_new(font, ctx.default_size);
    let mut none = NO_LIST;
    write_blocks(&mut ctx, odp_node_find(content, c"office:text".as_ptr()), &mut none, true);
    d.body = doc_writer_finish_model(ctx.w);
    d.truncated = ctx.truncated as Gboolean;
    d.title = meta_text(meta, c"dc:title");
    d.author = meta_text(meta, c"dc:creator");
    if d.author.is_null() {
        d.author = meta_text(meta, c"meta:initial-creator");
    }
    glib::g_free(font.cast());
    odp_styles_free(styles);
    odp_node_free(meta);
    odp_node_free(styles_root);
    odp_node_free(content);
    doc
}

/// # Safety
/// `zip` is a ZipReader; `name` and `size_text` NULL or C strings; `error`
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn odt_reader_pages(zip: *mut ZipReader, name: *const c_char, size_text: *const c_char, max_text: usize, zoom: f64, error: *mut *mut c_void) -> *mut PreviewDoc {
    let odt = odt_reader_read(zip, max_text, error);
    if odt.is_null() {
        return null_mut();
    }
    let o = &*odt;
    let mut subtitle = tr("OpenDocument text").into_bytes();
    if let Some(a) = cstr(o.author) {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(a);
    }
    if let Some(s) = cstr(size_text) {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    let subtitle = cstring(&subtitle);
    let title = if !o.title.is_null() {
        o.title as *const c_char
    } else if !name.is_null() {
        name
    } else {
        c"".as_ptr()
    };
    let note = (o.truncated != 0).then(|| tr("Document truncated: only the beginning is shown."));
    let doc = doc_pages_preview(title, subtitle.as_ptr(), &o.page, o.header, o.body, o.footer, note.as_ref().map_or(null(), |n| n.as_ptr()), zoom);
    odt_document_free(odt);
    doc
}

/// # Safety
/// `path` is a C string; the rest as odt_reader_pages().
#[no_mangle]
pub unsafe extern "C" fn odt_file_pages(path: *const c_char, name: *const c_char, size_text: *const c_char, max_text: usize, zoom: f64, error: *mut *mut c_void) -> *mut PreviewDoc {
    let zip = zip_reader_open(path, error.cast());
    if zip.is_null() {
        return null_mut();
    }
    let doc = odt_reader_pages(zip, name, size_text, max_text, zoom, error);
    zip_reader_free(zip);
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns() {
        assert_eq!(parse_align(Some(b"end")), ALIGN_RIGHT);
        assert_eq!(parse_align(Some(b"start")), ALIGN_LEFT);
        assert_eq!(parse_align(None), ALIGN_LEFT);
        assert!(symbol_font(Some(b"opensymbol")));
        assert!(!symbol_font(None));
    }
}
