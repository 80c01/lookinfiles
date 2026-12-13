//! Word processing documents written as preview documents
//! (src/office/doc_writer.h). The model (DocModel and what it holds) keeps
//! the C layout and GLib allocations: doc_pages and the readers read it.

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::glib::{self, cstr, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

const PX_PER_PT: f64 = 4.0 / 3.0; // 96 dpi
const MAX_INDENT_PX: c_int = 400;
const MAX_SPACE_PX: c_int = 48;
const MAX_IMAGE_PX: f64 = 1600.0;
const MAX_CELL_WIDTH: c_int = 40; // characters of a column before its text wraps
const MAX_TABLE_WIDTH: c_int = 110; // characters of a whole table line
const MIN_SHRUNK_WIDTH: c_int = 8;
const MAX_COLUMNS: c_uint = 32;
const MAX_TABLE_ROWS: u32 = 500;
const LABEL_GAP: &[u8] = "\u{2002}".as_bytes(); // en space after a list label
const COLOR_NONE: u32 = 0xFFFF_FFFF;

// PreviewStyle
const STYLE_DIM: c_int = 2;
const STYLE_BOLD: c_int = 4;
const STYLE_ITALIC: c_int = 5;
const STYLE_UNDERLINE: c_int = 6;
const STYLE_STRIKE: c_int = 7;
const STYLE_GRID: c_int = 10;
const STYLE_LINK: c_int = 24;
const STYLE_SUPERSCRIPT: c_int = 34;
const STYLE_SUBSCRIPT: c_int = 35;
const STYLE_TABLE: c_int = 36;
const STYLE_FAMILY: c_int = 37;
const STYLE_SCALE: c_int = 38;
const STYLE_COLOR: c_int = 39;
const STYLE_HIGHLIGHT: c_int = 40;
const STYLE_OUTLINE1: c_int = 42;
// PreviewAlign
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
// DocBlockKind
const BLOCK_PARAGRAPH: c_int = 0;
const BLOCK_TABLE: c_int = 1;
const BLOCK_PAGE_BREAK: c_int = 2;

extern "C" {
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut c_void);
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut c_void;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_utf8_strup(s: *const c_char, len: isize) -> *mut c_char;
    fn g_unichar_iswide(c: u32) -> Gboolean;
    fn g_unichar_iszerowidth(c: u32) -> Gboolean;
    fn preview_doc_add_arg_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int, arg: *const c_char);
    fn preview_doc_add_paragraph_span(doc: *mut PreviewDoc, start: c_int, end: c_int, para: *const PreviewParagraph);
    fn preview_doc_add_image(doc: *mut PreviewDoc, data: *mut c_void, max_width: c_int);
    fn preview_doc_append_doc(doc: *mut PreviewDoc, other: *const PreviewDoc);
    fn preview_color_format(rgb: u32) -> *mut c_char;
}

/// PreviewParagraph (preview_doc.h)
#[repr(C)]
struct PreviewParagraph {
    align: c_int,
    left: c_int,
    right: c_int,
    indent: c_int,
    above: c_int,
    below: c_int,
}

/// DocRun (doc_writer.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DocRun {
    pub(crate) font: *const c_char,
    pub(crate) size: f64,
    pub(crate) bold: Gboolean,
    pub(crate) italic: Gboolean,
    pub(crate) underline: Gboolean,
    pub(crate) strike: Gboolean,
    pub(crate) caps: Gboolean,
    pub(crate) link: Gboolean,
    pub(crate) vert: c_int,
    pub(crate) color: u32,
    pub(crate) highlight: u32,
}

impl DocRun {
    pub(crate) fn plain() -> DocRun {
        DocRun { font: std::ptr::null(), size: 0.0, bold: 0, italic: 0, underline: 0, strike: 0, caps: 0, link: 0, vert: 0, color: COLOR_NONE, highlight: COLOR_NONE }
    }
}

/// DocPara (doc_writer.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DocPara {
    pub(crate) align: c_int,
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) first: f64,
    pub(crate) before: f64,
    pub(crate) after: f64,
    pub(crate) outline: c_int,
}

impl DocPara {
    pub(crate) fn plain() -> DocPara {
        DocPara { align: ALIGN_LEFT, left: 0.0, right: 0.0, first: 0.0, before: 0.0, after: 0.0, outline: 0 }
    }
}

/// DocSeg: text (NULL for a picture) in a run
#[repr(C)]
pub struct DocSeg {
    pub(crate) text: *mut c_char,
    pub(crate) run: DocRun, // run.font is owned
    pub(crate) image: *mut c_void,
    pub(crate) image_width: f64,
    pub(crate) image_name: *mut c_char,
}

/// DocParagraph
#[repr(C)]
pub struct DocParagraph {
    pub(crate) segs: *mut GPtrArray, // DocSeg*
    pub(crate) layout: DocPara,
}

/// DocCell
#[repr(C)]
pub struct DocCell {
    pub(crate) paras: *mut GPtrArray, // DocParagraph*
    pub(crate) span: c_uint,
}

/// DocRow
#[repr(C)]
pub struct DocRow {
    pub(crate) cells: *mut GPtrArray, // DocCell*
    pub(crate) header: Gboolean,
}

/// DocTable
#[repr(C)]
pub struct DocTable {
    pub(crate) rows: *mut GPtrArray, // DocRow*
}

/// DocBlock
#[repr(C)]
pub struct DocBlock {
    pub(crate) kind: c_int,
    pub(crate) para: *mut DocParagraph,
    pub(crate) table: *mut DocTable,
}

/// DocModel
#[repr(C)]
pub struct DocModel {
    pub(crate) blocks: *mut GPtrArray, // DocBlock*
    pub(crate) default_font: *mut c_char,
    pub(crate) default_size: f64,
}

/// DocPageSetup, in points
#[repr(C)]
pub struct DocPageSetup {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) top: f64,
    pub(crate) bottom: f64,
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) header: f64,
    pub(crate) footer: f64,
}

/// # Safety
/// `run` is writable.
#[no_mangle]
pub unsafe extern "C" fn doc_run_init(run: *mut DocRun) {
    std::ptr::write_bytes(run, 0, 1); // padding too, as memset()
    *run = DocRun::plain();
}

/// # Safety
/// `para` is writable.
#[no_mangle]
pub unsafe extern "C" fn doc_para_init(para: *mut DocPara) {
    std::ptr::write_bytes(para, 0, 1);
    *para = DocPara::plain();
}

// ---- Model ----

unsafe fn new0<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()).cast()
}

unsafe fn items<'a, T>(a: *mut GPtrArray) -> &'a [*mut T] {
    glib::ptr_array_items::<T>(a)
}

unsafe extern "C" fn seg_free(data: *mut c_void) {
    let s = data.cast::<DocSeg>();
    glib::g_free((*s).text.cast());
    glib::g_free((*s).run.font as *mut c_void);
    if !(*s).image.is_null() {
        g_bytes_unref((*s).image);
    }
    glib::g_free((*s).image_name.cast());
    glib::g_free(s.cast());
}

unsafe fn para_new() -> *mut DocParagraph {
    let p = new0::<DocParagraph>();
    (*p).segs = glib::g_ptr_array_new_with_free_func(Some(seg_free));
    (*p).layout = DocPara::plain();
    p
}

unsafe extern "C" fn para_free(data: *mut c_void) {
    let p = data.cast::<DocParagraph>();
    if !p.is_null() {
        g_ptr_array_free((*p).segs, 1);
        glib::g_free(p.cast());
    }
}

unsafe fn run_equal(a: &DocRun, b: &DocRun) -> bool {
    cstr(a.font) == cstr(b.font)
        && a.size == b.size
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strike == b.strike
        && a.caps == b.caps
        && a.link == b.link
        && a.vert == b.vert
        && a.color == b.color
        && a.highlight == b.highlight
}

/// A segment of text in run (its font copied)
unsafe fn seg_new(text: &[u8], run: &DocRun) -> *mut DocSeg {
    let s = new0::<DocSeg>();
    (*s).text = glib::strdup(text);
    (*s).run = *run;
    (*s).run.font = cstr(run.font).map_or(null_mut(), |f| glib::strdup(f));
    s
}

unsafe fn para_add_text(p: *mut DocParagraph, text: &[u8], run: &DocRun) {
    if let Some(&last) = items::<DocSeg>((*p).segs).last() {
        if !(*last).text.is_null() && run_equal(&(*last).run, run) {
            let joined = [cstr((*last).text).unwrap_or_default(), text].concat();
            glib::g_free((*last).text.cast());
            (*last).text = glib::strdup(&joined);
            return;
        }
    }
    glib::g_ptr_array_add((*p).segs, seg_new(text, run).cast());
}

unsafe fn para_is_empty(p: *mut DocParagraph) -> bool {
    p.is_null() || (*(*p).segs).len == 0
}

unsafe extern "C" fn cell_free(data: *mut c_void) {
    let c = data.cast::<DocCell>();
    g_ptr_array_free((*c).paras, 1);
    glib::g_free(c.cast());
}

unsafe extern "C" fn row_free(data: *mut c_void) {
    let r = data.cast::<DocRow>();
    g_ptr_array_free((*r).cells, 1);
    glib::g_free(r.cast());
}

unsafe fn table_free(t: *mut DocTable) {
    if !t.is_null() {
        g_ptr_array_free((*t).rows, 1);
        glib::g_free(t.cast());
    }
}

unsafe extern "C" fn block_free(data: *mut c_void) {
    let b = data.cast::<DocBlock>();
    para_free((*b).para.cast());
    table_free((*b).table);
    glib::g_free(b.cast());
}

/// # Safety
/// `model` is NULL or a model of doc_writer_finish_model().
#[no_mangle]
pub unsafe extern "C" fn doc_model_free(model: *mut DocModel) {
    if model.is_null() {
        return;
    }
    g_ptr_array_free((*model).blocks, 1);
    glib::g_free((*model).default_font.cast());
    glib::g_free(model.cast());
}

unsafe fn para_has_content(p: *mut DocParagraph) -> bool {
    items::<DocSeg>((*p).segs).iter().any(|&s| match cstr((*s).text) {
        None => true,
        Some(t) => t.iter().any(|&c| !glib::is_space(c)),
    })
}

unsafe fn table_has_content(t: *mut DocTable) -> bool {
    items::<DocRow>((*t).rows)
        .iter()
        .any(|&row| items::<DocCell>((*row).cells).iter().any(|&cell| items::<DocParagraph>((*cell).paras).iter().any(|&p| para_has_content(p))))
}

/// # Safety
/// `model` is NULL or a model.
#[no_mangle]
pub unsafe extern "C" fn doc_model_has_content(model: *const DocModel) -> Gboolean {
    if model.is_null() {
        return 0;
    }
    items::<DocBlock>((*model).blocks)
        .iter()
        .any(|&b| (!(*b).para.is_null() && para_has_content((*b).para)) || (!(*b).table.is_null() && table_has_content((*b).table))) as Gboolean
}

/// # Safety
/// `setup` is writable.
#[no_mangle]
pub unsafe extern "C" fn doc_page_setup_init(setup: *mut DocPageSetup) {
    *setup = DocPageSetup { width: 595.3, height: 841.9, top: 70.9, bottom: 70.9, left: 70.9, right: 70.9, header: 35.4, footer: 35.4 };
}

/// MIN() of two doubles (b when they do not compare)
fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// # Safety
/// `setup` is a page setup.
#[no_mangle]
pub unsafe extern "C" fn doc_page_setup_fix(setup: *mut DocPageSetup) {
    let s = &mut *setup;
    if !(s.width >= 72.0 && s.width <= 4000.0) || !(s.height >= 72.0 && s.height <= 4000.0) {
        s.width = 595.3;
        s.height = 841.9;
    }
    for (i, m) in [&mut s.top, &mut s.bottom, &mut s.left, &mut s.right, &mut s.header, &mut s.footer].into_iter().enumerate() {
        if !(*m >= 0.0 && *m <= 1000.0) {
            *m = if i < 4 { 72.0 } else { 36.0 };
        }
    }
    if s.left + s.right > s.width - 72.0 {
        let m = min(72.0, s.width / 8.0);
        s.left = m;
        s.right = m;
    }
    if s.top + s.bottom > s.height - 72.0 {
        let m = min(72.0, s.height / 8.0);
        s.top = m;
        s.bottom = m;
    }
    s.header = min(s.header, s.top);
    s.footer = min(s.footer, s.bottom);
}

// ---- Writer ----

/// DocWriter (opaque in C)
pub struct DocWriter {
    model: *mut DocModel,
    cur: *mut DocParagraph, // paragraph being written
    length: usize,          // characters written
    table_depth: c_int,
    table: *mut DocTable, // outermost table
    row: *mut DocRow,
    cell: *mut DocCell,
}

/// # Safety
/// `default_font` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_new(default_font: *const c_char, default_size: f64) -> *mut DocWriter {
    let model = new0::<DocModel>();
    (*model).blocks = glib::g_ptr_array_new_with_free_func(Some(block_free));
    (*model).default_font = cstr(default_font).map_or(null_mut(), |f| glib::strdup(f));
    (*model).default_size = if default_size > 0.0 { default_size } else { 11.0 };
    Box::into_raw(Box::new(DocWriter { model, cur: para_new(), length: 0, table_depth: 0, table: null_mut(), row: null_mut(), cell: null_mut() }))
}

/// # Safety
/// `w` is NULL or a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_free(w: *mut DocWriter) {
    if w.is_null() {
        return;
    }
    let w = Box::from_raw(w);
    doc_model_free(w.model);
    para_free(w.cur.cast());
    if !w.cell.is_null() {
        cell_free(w.cell.cast());
    }
    if !w.row.is_null() {
        row_free(w.row.cast());
    }
    table_free(w.table);
}

unsafe fn add_block(w: &mut DocWriter, kind: c_int, para: *mut DocParagraph, table: *mut DocTable) {
    let b = new0::<DocBlock>();
    *b = DocBlock { kind, para, table };
    glib::g_ptr_array_add((*w.model).blocks, b.cast());
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_length(w: *const DocWriter) -> usize {
    (*w).length
}

/// # Safety
/// `w` is a writer, `text` NULL or len bytes (NUL-terminated if len < 0),
/// `run` a run.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_text(w: *mut DocWriter, text: *const c_char, len: isize, run: *const DocRun) {
    if text.is_null() {
        return;
    }
    let bytes = if len < 0 { cstr(text).unwrap_or_default() } else { std::slice::from_raw_parts(text.cast::<u8>(), len as usize) };
    let valid = glib::make_valid(bytes);
    let valid = String::from_utf8_lossy(&valid);
    let mut clean: String = valid.chars().filter(|&c| c == '\t' || c as u32 >= 0x20).collect();
    if clean.is_empty() {
        return;
    }
    let r = *run;
    if r.caps != 0 {
        clean = String::from_utf8_lossy(&glib::take(g_utf8_strup(clean.as_ptr().cast(), clean.len() as isize)).unwrap_or_default()).into_owned();
    }
    let w = &mut *w;
    para_add_text(w.cur, clean.as_bytes(), &r);
    w.length += clean.chars().count();
}

/// # Safety
/// `w` is a writer, `data` NULL or a GBytes, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_image(w: *mut DocWriter, data: *mut c_void, width_pt: f64, name: *const c_char) {
    let w = &mut *w;
    let s = new0::<DocSeg>();
    (*s).run = DocRun::plain();
    (*s).image = if data.is_null() { null_mut() } else { g_bytes_ref(data) };
    (*s).image_width = if width_pt > 0.0 { width_pt } else { 0.0 };
    (*s).image_name = glib::strdup(cstr(name).unwrap_or(b"picture"));
    glib::g_ptr_array_add((*w.cur).segs, s.cast());
    w.length += 1;
}

/// The paragraph with its label first
unsafe fn prepend_label(p: *mut DocParagraph, label: *const c_char, label_run: *const DocRun) {
    let Some(label) = cstr(label).filter(|l| !l.is_empty()) else {
        return;
    };
    let plain = DocRun::plain();
    let r = if label_run.is_null() { &plain } else { &*label_run };
    let s = seg_new(&[label, LABEL_GAP].concat(), r);
    (*s).run.link = 0;
    g_ptr_array_insert((*p).segs, 0, s.cast());
}

/// # Safety
/// `w` is a writer, `para` and `label_run` NULL or valid, `label` NULL or a
/// C string.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_end_paragraph(w: *mut DocWriter, para: *const DocPara, label: *const c_char, label_run: *const DocRun) {
    let w = &mut *w;
    let p = w.cur;
    w.cur = para_new();
    prepend_label(p, label, label_run);
    if !para.is_null() {
        (*p).layout = *para;
    }
    if w.table_depth > 0 {
        if !w.cell.is_null() && !para_is_empty(p) {
            glib::g_ptr_array_add((*w.cell).paras, p.cast());
        } else {
            para_free(p.cast());
        }
        return;
    }
    add_block(w, BLOCK_PARAGRAPH, p, null_mut());
}

unsafe fn end_plain_paragraph(w: *mut DocWriter) {
    if !para_is_empty((*w).cur) {
        doc_writer_end_paragraph(w, std::ptr::null(), std::ptr::null(), std::ptr::null());
    }
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_page_break(w: *mut DocWriter) {
    if (*w).table_depth > 0 {
        return;
    }
    end_plain_paragraph(w);
    add_block(&mut *w, BLOCK_PAGE_BREAK, null_mut(), null_mut());
}

// ---- Text view ----

/// What the text view is written with
struct Emit {
    doc: *mut PreviewDoc,
    default_font: *const c_char,
    default_size: f64,
}

/// CLAMP() of a double, as the C macro compares
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// (gint) of a double as x86 converts it (out of range and NaN: INT_MIN)
fn to_int(x: f64) -> c_int {
    if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 {
        c_int::MIN
    } else {
        x as c_int
    }
}

unsafe fn arg_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int, arg: &[u8]) {
    let a = glib::cstring(arg);
    preview_doc_add_arg_span(doc, start, end, style, a.as_ptr());
}

unsafe fn color_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int, rgb: u32) {
    let c = preview_color_format(rgb);
    preview_doc_add_arg_span(doc, start, end, style, c);
    glib::g_free(c.cast());
}

/// Spans of a run over [start, end); tables keep the grid font and size
unsafe fn add_run_spans(e: &Emit, start: c_int, end: c_int, r: &DocRun, in_table: bool) {
    let doc = e.doc;
    if end <= start {
        return;
    }
    if r.bold != 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_BOLD);
    }
    if r.italic != 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_ITALIC);
    }
    if r.underline != 0 || r.link != 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_UNDERLINE);
    }
    if r.strike != 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_STRIKE);
    }
    if r.highlight != COLOR_NONE {
        color_span(doc, start, end, STYLE_HIGHLIGHT, r.highlight);
    } else if r.link != 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_LINK);
    } else if r.color != COLOR_NONE {
        color_span(doc, start, end, STYLE_COLOR, r.color);
    }
    if in_table {
        return;
    }
    if r.vert > 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_SUPERSCRIPT);
    }
    if r.vert < 0 {
        pd::preview_doc_add_span(doc, start, end, STYLE_SUBSCRIPT);
    }
    let font = if r.font.is_null() { e.default_font } else { r.font };
    if let Some(font) = cstr(font).filter(|f| !f.is_empty()) {
        arg_span(doc, start, end, STYLE_FAMILY, font);
    }
    let size = if r.size > 0.0 { r.size } else { e.default_size };
    let scale = clamp(size / e.default_size, 0.5, 4.0);
    if r.vert == 0 && (scale < 0.99 || scale > 1.01) {
        arg_span(doc, start, end, STYLE_SCALE, glib::ascii_formatd(c"%.3f", scale).as_bytes());
    }
}

fn px(pt: f64, lo: c_int, hi: c_int) -> c_int {
    to_int(clamp(pt * PX_PER_PT + if pt >= 0.0 { 0.5 } else { -0.5 }, lo as f64, hi as f64))
}

unsafe fn append(doc: *mut PreviewDoc, text: &[u8]) {
    pd::append(doc, text);
}

unsafe fn append_style(doc: *mut PreviewDoc, style: c_int, text: &[u8]) {
    let t = glib::cstring(text);
    pd::preview_doc_append(doc, style, t.as_ptr());
}

/// Write the segments of a paragraph (outside tables)
unsafe fn emit_segments(e: &Emit, p: *mut DocParagraph) {
    for &s in items::<DocSeg>((*p).segs) {
        let start = pd::preview_doc_offset(e.doc);
        if let Some(text) = cstr((*s).text) {
            append(e.doc, text);
            add_run_spans(e, start, pd::preview_doc_offset(e.doc), &(*s).run, false);
        } else if !(*s).image.is_null() {
            let w = (*s).image_width;
            preview_doc_add_image(e.doc, (*s).image, if w > 0.0 { to_int(min(w * PX_PER_PT, MAX_IMAGE_PX)) } else { 0 });
        } else {
            append_style(e.doc, STYLE_DIM, b"[");
            append_style(e.doc, STYLE_DIM, cstr((*s).image_name).unwrap_or_default());
            append_style(e.doc, STYLE_DIM, b"]");
        }
    }
}

unsafe fn emit_paragraph(e: &Emit, p: *mut DocParagraph) {
    let pp = &(*p).layout;
    let start = pd::preview_doc_offset(e.doc);
    emit_segments(e, p);
    append(e.doc, b"\n");
    let left = px(pp.left, 0, MAX_INDENT_PX);
    let layout = PreviewParagraph {
        align: pp.align,
        left,
        right: px(pp.right, 0, MAX_INDENT_PX),
        indent: px(pp.first, left.wrapping_neg(), MAX_INDENT_PX),
        above: px(pp.before, 0, MAX_SPACE_PX),
        below: px(pp.after, 0, MAX_SPACE_PX),
    };
    if layout.align != ALIGN_LEFT || layout.left != 0 || layout.right != 0 || layout.indent != 0 || layout.above != 0 || layout.below != 0 {
        preview_doc_add_paragraph_span(e.doc, start, pd::preview_doc_offset(e.doc), &layout);
    }
    if pp.outline > 0 {
        pd::preview_doc_add_span(e.doc, start, pd::preview_doc_offset(e.doc), STYLE_OUTLINE1 + pp.outline.min(6) - 1);
    }
}

/// Centred short rule
unsafe fn emit_rule(doc: *mut PreviewDoc) {
    let start = pd::preview_doc_offset(doc);
    append_style(doc, STYLE_GRID, "────────────────────────".as_bytes());
    append(doc, b"\n");
    let layout = PreviewParagraph { align: ALIGN_CENTER, left: 0, right: 0, indent: 0, above: 8, below: 8 };
    preview_doc_add_paragraph_span(doc, start, pd::preview_doc_offset(doc), &layout);
}

// ---- Table layout ----

fn char_width(c: u32) -> c_int {
    // SAFETY: plain calls
    unsafe {
        if g_unichar_iszerowidth(c) != 0 {
            0
        } else if g_unichar_iswide(c) != 0 {
            2
        } else {
            1
        }
    }
}

/// g_utf8_get_char() at p (with g_utf8_next_char()'s step), inside s
fn utf8_char(s: &[u8], p: usize) -> (u32, usize) {
    let b = s[p];
    let (len, mask) = match b {
        0x00..=0x7F => (1, 0x7F),
        0xC0..=0xDF => (2, 0x1F),
        0xE0..=0xEF => (3, 0x0F),
        0xF0..=0xF7 => (4, 0x07),
        0xF8..=0xFB => (5, 0x03),
        0xFC..=0xFD => (6, 0x01),
        _ => return (u32::MAX, 1),
    };
    let mut c = (b & mask) as u32;
    for i in 1..len {
        match s.get(p + i) {
            Some(&n) if n & 0xC0 == 0x80 => c = (c << 6) | (n & 0x3F) as u32,
            _ => return (u32::MAX, len),
        }
    }
    (c, len)
}

/// A paragraph as characters, each with the index of its segment
struct Flat {
    chars: Vec<u32>,
    segs: Vec<usize>,
}

unsafe fn flatten(p: *mut DocParagraph) -> Flat {
    let mut f = Flat { chars: Vec::new(), segs: Vec::new() };
    for (i, &s) in items::<DocSeg>((*p).segs).iter().enumerate() {
        let image;
        let text = match cstr((*s).text) {
            Some(t) => t,
            None => {
                image = [&b"["[..], cstr((*s).image_name).unwrap_or(b"(null)"), b"]"].concat();
                &image[..]
            }
        };
        let mut c = 0;
        while c < text.len() {
            let (mut u, step) = utf8_char(text, c);
            if u == '\t' as u32 || u == 0x2002 {
                u = ' ' as u32;
            }
            f.chars.push(u);
            f.segs.push(i);
            c += step;
        }
    }
    f
}

fn flat_width(f: &Flat, a: usize, b: usize) -> c_int {
    f.chars[a..b].iter().map(|&c| char_width(c)).sum()
}

/// Lines of at most width columns: [start, end) pairs, broken at spaces
fn wrap(f: &Flat, width: c_int) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let n = f.chars.len();
    let space = ' ' as u32;
    let mut start = 0;
    while start < n {
        while start < n && f.chars[start] == space {
            start += 1;
        }
        if start >= n {
            break;
        }
        let (mut i, mut last_space, mut used) = (start, 0, 0);
        while i < n {
            let c = f.chars[i];
            let cw = char_width(c);
            if used + cw > width && i > start {
                break;
            }
            if c == space {
                last_space = i;
            }
            used += cw;
            i += 1;
        }
        let end = if i < n && last_space > start { last_space } else { i };
        lines.push((start, end));
        start = end;
    }
    lines
}

unsafe fn row_columns(r: *mut DocRow) -> c_uint {
    items::<DocCell>((*r).cells).iter().fold(0, |n: c_uint, &c| n.wrapping_add((*c).span))
}

unsafe fn cell_natural_width(c: *mut DocCell) -> c_int {
    items::<DocParagraph>((*c).paras).iter().fold(1, |w, &p| {
        let f = flatten(p);
        w.max(flat_width(&f, 0, f.chars.len()))
    })
}

/// Column widths: the natural width of the cells, capped, then the widest
/// columns shrunk until the table fits
unsafe fn column_widths(t: *mut DocTable, ncols: c_uint) -> Vec<c_int> {
    let mut widths = vec![1; ncols as usize];
    for pass in 0..2 {
        for &row in items::<DocRow>((*t).rows) {
            let mut col: c_uint = 0;
            for &cell in items::<DocCell>((*row).cells) {
                if col >= ncols {
                    break;
                }
                let span = (*cell).span.min(ncols - col);
                if (pass == 0) == (span == 1) {
                    let need = cell_natural_width(cell).min(MAX_CELL_WIDTH * span as c_int);
                    let have: c_int = -3 + widths[col as usize..(col + span) as usize].iter().map(|w| w + 3).sum::<c_int>();
                    if need > have {
                        widths[(col + span - 1) as usize] += need - have;
                    }
                }
                col += span;
            }
        }
    }
    let mut total: c_int = 1 + widths.iter().map(|w| w + 3).sum::<c_int>();
    while total > MAX_TABLE_WIDTH {
        let mut widest = 0;
        for c in 1..widths.len() {
            if widths[c] > widths[widest] {
                widest = c;
            }
        }
        if widths[widest] <= MIN_SHRUNK_WIDTH {
            break;
        }
        widths[widest] -= 1;
        total -= 1;
    }
    widths
}

unsafe fn emit_border(doc: *mut PreviewDoc, widths: &[c_int], left: &str, mid: &str, right: &str) {
    let mut line = String::from(left);
    for (c, &w) in widths.iter().enumerate() {
        line.push_str(&"─".repeat((w + 2).max(0) as usize));
        line.push_str(if c + 1 < widths.len() { mid } else { right });
    }
    line.push('\n');
    append_style(doc, STYLE_GRID, line.as_bytes());
}

/// One line of a cell: a range of a wrapped paragraph
struct CellLine<'a> {
    para: *mut DocParagraph,
    flat: &'a Flat,
    start: usize,
    end: usize,
}

unsafe fn emit_cell_line(e: &Emit, cl: Option<&CellLine>, width: c_int, header: bool) {
    let doc = e.doc;
    let used = cl.map_or(0, |cl| flat_width(cl.flat, cl.start, cl.end));
    let pad = (width - used).max(0);
    let align = cl.map(|cl| (*cl.para).layout.align);
    let before = match align {
        Some(ALIGN_CENTER) => pad / 2,
        Some(ALIGN_RIGHT) => pad,
        _ => 0,
    };
    append(doc, " ".repeat((before + 1).max(0) as usize).as_bytes());
    if let Some(cl) = cl {
        let segs = items::<DocSeg>((*cl.para).segs);
        let mut i = cl.start;
        while i < cl.end {
            let seg = cl.flat.segs[i];
            let mut j = i;
            let mut text = String::new();
            while j < cl.end && cl.flat.segs[j] == seg {
                text.push(char::from_u32(cl.flat.chars[j]).unwrap_or('\u{FFFD}'));
                j += 1;
            }
            let start = pd::preview_doc_offset(doc);
            append(doc, text.as_bytes());
            let s = segs[seg];
            add_run_spans(e, start, pd::preview_doc_offset(doc), &(*s).run, true);
            if header && (*s).run.bold == 0 {
                pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), STYLE_BOLD);
            }
            i = j;
        }
    }
    append(doc, " ".repeat((pad - before + 1).max(0) as usize).as_bytes());
    append_style(doc, STYLE_GRID, "│".as_bytes());
}

unsafe fn emit_table(e: &Emit, t: *mut DocTable) {
    let rows = items::<DocRow>((*t).rows);
    let ncols = rows.iter().map(|&r| row_columns(r)).max().unwrap_or(0).min(MAX_COLUMNS);
    if ncols == 0 {
        return;
    }
    let doc = e.doc;
    let widths = column_widths(t, ncols);
    let table_start = pd::preview_doc_offset(doc);
    emit_border(doc, &widths, "┌", "┬", "┐");
    for (r, &row) in rows.iter().enumerate() {
        // Cells of the row with their width; missing cells are empty
        let mut cells: Vec<(Vec<(*mut DocParagraph, Flat, Vec<(usize, usize)>)>, c_int)> = Vec::new();
        let mut col: c_uint = 0;
        let mut height = 1;
        for &cell in items::<DocCell>((*row).cells) {
            if col >= ncols {
                break;
            }
            let span = (*cell).span.min(ncols - col);
            let width: c_int = -3 + widths[col as usize..(col + span) as usize].iter().map(|w| w + 3).sum::<c_int>();
            let paras: Vec<_> = items::<DocParagraph>((*cell).paras)
                .iter()
                .map(|&p| {
                    let f = flatten(p);
                    let lines = wrap(&f, width);
                    (p, f, lines)
                })
                .collect();
            height = height.max(paras.iter().map(|p| p.2.len()).sum::<usize>());
            cells.push((paras, width));
            col += span;
        }
        while col < ncols {
            cells.push((Vec::new(), widths[col as usize]));
            col += 1;
        }
        let lines: Vec<(Vec<CellLine>, c_int)> = cells
            .iter()
            .map(|(paras, width)| {
                let ls = paras.iter().flat_map(|(p, f, lines)| lines.iter().map(move |&(start, end)| CellLine { para: *p, flat: f, start, end })).collect();
                (ls, *width)
            })
            .collect();
        for k in 0..height {
            append_style(doc, STYLE_GRID, "│".as_bytes());
            for (cl, width) in &lines {
                emit_cell_line(e, cl.get(k), *width, (*row).header != 0);
            }
            append(doc, b"\n");
        }
        if r + 1 < rows.len() {
            emit_border(doc, &widths, "├", "┼", "┤");
        }
    }
    emit_border(doc, &widths, "└", "┴", "┘");
    let end = pd::preview_doc_offset(doc);
    pd::preview_doc_add_span(doc, table_start, end, STYLE_TABLE);
    let layout = PreviewParagraph { align: ALIGN_LEFT, left: 0, right: 0, indent: 0, above: 0, below: 0 };
    preview_doc_add_paragraph_span(doc, table_start, end, &layout);
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_table_start(w: *mut DocWriter) {
    (*w).table_depth += 1;
    if (*w).table_depth > 1 {
        return;
    }
    end_plain_paragraph(w);
    let t = new0::<DocTable>();
    (*t).rows = glib::g_ptr_array_new_with_free_func(Some(row_free));
    (*w).table = t;
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_row_start(w: *mut DocWriter, header: Gboolean) {
    if (*w).table_depth != 1 {
        return;
    }
    doc_writer_row_end(w);
    let r = new0::<DocRow>();
    (*r).cells = glib::g_ptr_array_new_with_free_func(Some(cell_free));
    (*r).header = header;
    (*w).row = r;
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_cell_start(w: *mut DocWriter, span: c_uint) {
    if (*w).table_depth != 1 {
        return;
    }
    if (*w).row.is_null() {
        doc_writer_row_start(w, 0);
    }
    doc_writer_cell_end(w);
    let c = new0::<DocCell>();
    (*c).paras = glib::g_ptr_array_new_with_free_func(Some(para_free));
    (*c).span = span.clamp(1, MAX_COLUMNS);
    (*w).cell = c;
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_cell_end(w: *mut DocWriter) {
    if (*w).table_depth != 1 || (*w).cell.is_null() {
        return;
    }
    end_plain_paragraph(w);
    if !(*w).row.is_null() {
        glib::g_ptr_array_add((*(*w).row).cells, (*w).cell.cast());
    } else {
        cell_free((*w).cell.cast());
    }
    (*w).cell = null_mut();
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_row_end(w: *mut DocWriter) {
    if (*w).table_depth != 1 || (*w).row.is_null() {
        return;
    }
    doc_writer_cell_end(w);
    let row = (*w).row;
    if (*(*row).cells).len > 0 && (*(*(*w).table).rows).len < MAX_TABLE_ROWS {
        glib::g_ptr_array_add((*(*w).table).rows, row.cast());
    } else {
        row_free(row.cast());
    }
    (*w).row = null_mut();
}

/// # Safety
/// `w` is a writer.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_table_end(w: *mut DocWriter) {
    let wr = &mut *w;
    if wr.table_depth == 0 {
        return;
    }
    if wr.table_depth > 1 {
        wr.table_depth -= 1;
        return;
    }
    doc_writer_row_end(w);
    let wr = &mut *w;
    wr.table_depth = 0;
    para_free(wr.cur.cast());
    wr.cur = para_new();
    let t = wr.table;
    wr.table = null_mut();
    add_block(wr, BLOCK_TABLE, null_mut(), t);
}

/// # Safety
/// `w` is a writer (freed).
#[no_mangle]
pub unsafe extern "C" fn doc_writer_finish_model(w: *mut DocWriter) -> *mut DocModel {
    while (*w).table_depth > 0 {
        doc_writer_table_end(w);
    }
    end_plain_paragraph(w);
    let model = (*w).model;
    (*w).model = null_mut();
    doc_writer_free(w);
    model
}

/// # Safety
/// `model` is a model.
#[no_mangle]
pub unsafe extern "C" fn doc_model_preview(model: *const DocModel) -> *mut PreviewDoc {
    let e = Emit { doc: pd::preview_doc_new(), default_font: (*model).default_font, default_size: (*model).default_size };
    for &b in items::<DocBlock>((*model).blocks) {
        match (*b).kind {
            BLOCK_PARAGRAPH => emit_paragraph(&e, (*b).para),
            BLOCK_TABLE => emit_table(&e, (*b).table),
            _ => {
                if pd::preview_doc_offset(e.doc) > 0 {
                    emit_rule(e.doc);
                }
            }
        }
    }
    e.doc
}

/// # Safety
/// `w` is a writer (freed).
#[no_mangle]
pub unsafe extern "C" fn doc_writer_finish(w: *mut DocWriter) -> *mut PreviewDoc {
    let model = doc_writer_finish_model(w);
    let doc = doc_model_preview(model);
    doc_model_free(model);
    doc
}

/// Header or footer: dimmed
unsafe fn append_dimmed(doc: *mut PreviewDoc, part: *const PreviewDoc) {
    let start = pd::preview_doc_offset(doc);
    preview_doc_append_doc(doc, part);
    pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), STYLE_DIM);
}

unsafe fn has_text(doc: *const PreviewDoc) -> bool {
    if doc.is_null() {
        return false;
    }
    let text = pd::text(doc as *mut PreviewDoc);
    let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
    text.iter().any(|&c| !glib::is_space(c))
}

/// # Safety
/// `title`, `subtitle` and `note` are NULL or C strings; `header`, `body`
/// and `footer` NULL or documents.
#[no_mangle]
pub unsafe extern "C" fn doc_writer_page(title: *const c_char, subtitle: *const c_char, header: *const PreviewDoc, body: *const PreviewDoc, footer: *const PreviewDoc, note: *const c_char) -> *mut PreviewDoc {
    let doc = pd::preview_doc_new();
    pd::preview_doc_title(doc, title, subtitle);
    if has_text(header) {
        append_dimmed(doc, header);
        emit_rule(doc);
    }
    if !body.is_null() {
        preview_doc_append_doc(doc, body);
    }
    if has_text(footer) {
        emit_rule(doc);
        append_dimmed(doc, footer);
    }
    if !note.is_null() {
        emit_rule(doc);
        pd::preview_doc_note(doc, note);
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(s: &str) -> Flat {
        Flat { chars: s.chars().map(|c| c as u32).collect(), segs: vec![0; s.chars().count()] }
    }

    #[test]
    fn wraps_at_spaces() {
        assert_eq!(wrap(&flat("ab cd ef"), 5), vec![(0, 2), (3, 8)]);
        assert_eq!(wrap(&flat("abcdefgh"), 3), vec![(0, 3), (3, 6), (6, 8)]);
        assert!(wrap(&flat("   "), 3).is_empty());
    }

    #[test]
    fn pixels() {
        assert_eq!(px(12.0, 0, 48), 16);
        assert_eq!(px(-3.0, -10, 48), -4);
        assert_eq!(px(f64::NAN, 0, 48), c_int::MIN);
    }

    #[test]
    fn utf8_chars() {
        assert_eq!(utf8_char("é".as_bytes(), 0), (0xE9, 2));
        assert_eq!(utf8_char(b"\xC3", 0), (u32::MAX, 2));
    }
}
