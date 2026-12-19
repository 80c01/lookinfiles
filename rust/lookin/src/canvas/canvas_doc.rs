//! Canvas notes (canvas/canvas_doc.rs): a page of text boxes, pictures,
//! shapes and tables placed freely, read from and written to page.xml, with
//! its media files and its Markdown export.

use crate::glib::{self, cstr, cstring, GArray, GMarkupParser, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

pub const CANVAS_PAGE_FILE: &CStr = c"page.xml";
pub const CANVAS_MEDIA_DIR: &CStr = c"media";
pub const CANVAS_EXT: &CStr = c".canvas";

/// CanvasBlockKind
pub const CANVAS_BLOCK_TEXT: c_int = 0;
pub const CANVAS_BLOCK_IMAGE: c_int = 1;
pub const CANVAS_BLOCK_SHAPE: c_int = 2;
pub const CANVAS_BLOCK_TABLE: c_int = 3;

/// CanvasStyle
pub const CANVAS_STYLE_BOLD: c_uint = 1 << 0;
pub const CANVAS_STYLE_ITALIC: c_uint = 1 << 1;
pub const CANVAS_STYLE_UNDERLINE: c_uint = 1 << 2;
pub const CANVAS_STYLE_STRIKE: c_uint = 1 << 3;
pub const CANVAS_STYLE_CODE: c_uint = 1 << 4;
pub const CANVAS_STYLE_HEADING: c_uint = 1 << 5;
pub const CANVAS_STYLE_SUBHEADING: c_uint = 1 << 6;
pub const CANVAS_STYLE_HIGHLIGHT: c_uint = 1 << 7;
pub const CANVAS_STYLE_SERIF: c_uint = 1 << 8;
pub const CANVAS_STYLE_MONO: c_uint = 1 << 9;
pub const CANVAS_STYLE_SMALL: c_uint = 1 << 10;
pub const CANVAS_STYLE_LARGE: c_uint = 1 << 11;
pub const CANVAS_STYLE_MUTED: c_uint = 1 << 12;
pub const CANVAS_STYLE_ACCENT: c_uint = 1 << 13;
pub const CANVAS_STYLE_DANGER: c_uint = 1 << 14;
pub const CANVAS_STYLE_SUCCESS: c_uint = 1 << 15;
pub const CANVAS_STYLE_WARNING: c_uint = 1 << 16;

/// CanvasShapeType
pub const CANVAS_SHAPE_RECT: c_int = 0;
pub const CANVAS_SHAPE_ROUND_RECT: c_int = 1;
pub const CANVAS_SHAPE_ELLIPSE: c_int = 2;
pub const CANVAS_SHAPE_DIAMOND: c_int = 3;
pub const CANVAS_SHAPE_LINE: c_int = 4;
pub const CANVAS_SHAPE_ARROW: c_int = 5;
pub const CANVAS_SHAPE_FREEHAND: c_int = 6;

/// CanvasFillStyle
pub const CANVAS_FILL_NONE: c_int = 0;
pub const CANVAS_FILL_SOLID: c_int = 1;
pub const CANVAS_FILL_SKETCH: c_int = 2;

#[path = "canvas_doc_export.rs"]
mod export;
pub use export::{canvas_doc_export_markdown, canvas_doc_export_path, canvas_doc_to_markdown};

const DEFAULT_TEXT_WIDTH: c_int = 300;
const PAGE_FILE: &CStr = c"page.xml"; // CANVAS_PAGE_FILE
const MEDIA_DIR: &CStr = c"media"; // CANVAS_MEDIA_DIR
const EXT: &[u8] = b".canvas"; // CANVAS_EXT
const STARTER_X: c_int = 40;
const STARTER_Y: c_int = 32;
const STARTER_WIDTH: c_int = 480;

// CanvasBlockKind
pub(crate) const BLOCK_TEXT: c_int = 0;
pub(crate) const BLOCK_IMAGE: c_int = 1;
pub(crate) const BLOCK_SHAPE: c_int = 2;
pub(crate) const BLOCK_TABLE: c_int = 3;
// CanvasStyle bits used here
const STYLE_BOLD: c_uint = 1 << 0;
const STYLE_ITALIC: c_uint = 1 << 1;
const STYLE_STRIKE: c_uint = 1 << 3;
const STYLE_CODE: c_uint = 1 << 4;
const STYLE_HEADING: c_uint = 1 << 5;
const STYLE_SUBHEADING: c_uint = 1 << 6;
const STYLE_HIGHLIGHT: c_uint = 1 << 7;

// GMarkupError, GFileError codes
use gtk4::glib::ffi::G_MARKUP_ERROR_EMPTY as MARKUP_ERROR_EMPTY;
use gtk4::glib::ffi::G_MARKUP_ERROR_INVALID_CONTENT as MARKUP_ERROR_INVALID_CONTENT;
use gtk4::glib::ffi::G_FILE_ERROR_NOENT as FILE_ERROR_NOENT;
use gtk4::glib::ffi::G_FILE_ERROR_FAILED as FILE_ERROR_FAILED;
// GFileTest
const FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;

/// Style names of the "s" attribute of <span>, in CanvasStyle bit order
const STYLE_NAMES: [&[u8]; 17] = [b"b", b"i", b"u", b"s", b"code", b"h", b"h2", b"mark", b"serif", b"mono", b"sm", b"lg", b"c-muted", b"c-accent", b"c-danger", b"c-success", b"c-warning"];
const SHAPE_NAMES: [&[u8]; 7] = [b"rect", b"round_rect", b"ellipse", b"diamond", b"line", b"arrow", b"freehand"];
const FILL_NAMES: [&[u8]; 3] = [b"none", b"solid", b"sketch"];

/// CanvasPoint (canvas_doc.rs)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasPoint {
    pub x: f64,
    pub y: f64,
}

/// The points of a GArray of CanvasPoint as x0, y0, x1, y1...
///
/// # Safety
/// `pts` NULL or a GArray of CanvasPoint.
pub unsafe fn canvas_points_xy(pts: *const GArray) -> Vec<f64> {
    crate::glib::array_items::<CanvasPoint>(pts).iter().flat_map(|p| [p.x, p.y]).collect()
}

/// CanvasRun (canvas_doc.rs): [start, end) in characters
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CanvasRun {
    pub start: c_int,
    pub end: c_int,
    pub styles: c_uint,
}

/// CanvasBlock (canvas_doc.rs)
#[repr(C)]
pub struct CanvasBlock {
    pub kind: c_int,
    pub id: c_int,
    pub locked: Gboolean,
    pub group: c_int,
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
    pub angle: f64,
    pub text: *mut c_char,
    pub runs: *mut GArray, // CanvasRun
    pub centered: Gboolean,
    pub src: *mut c_char,
    pub crop_x: f64,
    pub crop_y: f64,
    pub crop_w: f64,
    pub crop_h: f64,
    pub shape_type: c_int,
    pub stroke_color: *mut c_char,
    pub fill_style: c_int,
    pub stroke_width: c_int,
    pub rough: Gboolean,
    pub points: *mut GArray, // CanvasPoint
    pub start_id: c_int,
    pub end_id: c_int,
    pub table_rows: c_int,
    pub table_cols: c_int,
    pub cells: *mut GPtrArray,   // gchar*, table_rows * table_cols
    pub col_widths: *mut GArray, // gint
}

/// CanvasDoc (canvas_doc.rs)
#[repr(C)]
pub struct CanvasDoc {
    pub blocks: *mut GPtrArray, // CanvasBlock*, drawing order
}

extern "C" {
    fn g_array_new(zero_terminated: Gboolean, clear: Gboolean, element_size: c_uint) -> *mut GArray;
    fn g_array_set_size(array: *mut GArray, length: c_uint) -> *mut GArray;
    fn g_array_append_vals(array: *mut GArray, data: *const c_void, len: c_uint) -> *mut GArray;
    fn g_array_insert_vals(array: *mut GArray, index: c_uint, data: *const c_void, len: c_uint) -> *mut GArray;
    fn g_array_remove_index(array: *mut GArray, index: c_uint) -> *mut GArray;
    fn g_array_unref(array: *mut GArray);
    fn g_ptr_array_unref(array: *mut GPtrArray);
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut c_void);
    fn g_ptr_array_remove_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
    fn g_ptr_array_steal_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
    fn g_ptr_array_remove(array: *mut GPtrArray, data: *mut c_void) -> Gboolean;
    fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
    fn g_utf8_strlen(p: *const c_char, max: isize) -> c_long;
    fn g_utf8_offset_to_pointer(s: *const c_char, offset: c_long) -> *const c_char;
    fn g_markup_escape_text(text: *const c_char, len: isize) -> *mut c_char;
    fn g_markup_error_quark() -> u32;
    fn g_file_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_set_contents(path: *const c_char, contents: *const c_char, length: isize, error: *mut *mut c_void) -> Gboolean;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_remove(filename: *const c_char) -> c_int;
    fn g_rmdir(filename: *const c_char) -> c_int;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
}

unsafe fn set_error(error: *mut *mut c_void, domain: u32, code: c_int, message: &[u8]) {
    let m = cstring(message);
    g_set_error_literal(error, domain, code, m.as_ptr());
}

unsafe fn build(dir: *const c_char, name: *const c_char) -> *mut c_char {
    g_build_filename(dir, name, null::<c_char>())
}

/// CLAMP() of ints as the C macro writes it
fn clamp(x: c_int, low: c_int, high: c_int) -> c_int {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

/// g_utf8_strlen(s, -1)
unsafe fn char_len(s: *const c_char) -> c_int {
    g_utf8_strlen(s, -1) as c_int
}

/// Pointer to character n of s
unsafe fn at_char(s: *const c_char, n: c_int) -> *const c_char {
    g_utf8_offset_to_pointer(s, n as c_long)
}

/// g_markup_escape_text() of [start, end)
unsafe fn escape_range(start: *const c_char, end: *const c_char) -> Vec<u8> {
    glib::take(g_markup_escape_text(start, end.offset_from(start))).unwrap_or_default()
}

fn escape(s: &[u8]) -> Vec<u8> {
    // SAFETY: s holds s.len() bytes
    unsafe { glib::take(g_markup_escape_text(s.as_ptr().cast(), s.len() as isize)).unwrap_or_default() }
}

unsafe fn make_valid(s: *const c_char) -> *mut c_char {
    g_utf8_make_valid(s, -1)
}

// ---- Blocks ----

unsafe fn block_new(kind: c_int, x: c_int, y: c_int, w: c_int, h: c_int) -> *mut CanvasBlock {
    let bp = glib::g_malloc0(std::mem::size_of::<CanvasBlock>()).cast::<CanvasBlock>();
    let b = &mut *bp;
    b.kind = kind;
    b.x = x;
    b.y = y;
    b.w = w;
    b.h = h;
    match kind {
        BLOCK_TEXT => {
            b.text = glib::strdup(b"");
            b.runs = g_array_new(0, 0, std::mem::size_of::<CanvasRun>() as c_uint);
        }
        BLOCK_IMAGE => {
            b.crop_w = 1.0;
            b.crop_h = 1.0;
        }
        BLOCK_SHAPE => {
            b.stroke_color = glib::strdup(b"fg");
            b.stroke_width = 2;
            b.rough = 1;
            b.points = g_array_new(0, 0, std::mem::size_of::<CanvasPoint>() as c_uint);
        }
        BLOCK_TABLE => {
            b.cells = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
            b.col_widths = g_array_new(0, 1, std::mem::size_of::<c_int>() as c_uint);
        }
        _ => {}
    }
    bp
}

unsafe extern "C" fn block_free(data: *mut c_void) {
    let b = data.cast::<CanvasBlock>();
    if b.is_null() {
        return;
    }
    let b = &*b;
    for p in [b.text, b.src, b.stroke_color] {
        glib::g_free(p.cast());
    }
    for a in [b.runs, b.points, b.col_widths] {
        if !a.is_null() {
            g_array_unref(a);
        }
    }
    if !b.cells.is_null() {
        g_ptr_array_unref(b.cells);
    }
    glib::g_free(data);
}

pub extern "C" fn canvas_doc_new() -> *mut CanvasDoc {
    // SAFETY: a new allocation, set before it is returned
    unsafe {
        let doc = glib::g_malloc0(std::mem::size_of::<CanvasDoc>()).cast::<CanvasDoc>();
        (*doc).blocks = glib::g_ptr_array_new_with_free_func(Some(block_free));
        doc
    }
}

/// # Safety
/// `doc` is NULL or a CanvasDoc.
pub unsafe extern "C" fn canvas_doc_free(doc: *mut CanvasDoc) {
    if doc.is_null() {
        return;
    }
    g_ptr_array_unref((*doc).blocks);
    glib::g_free(doc.cast());
}

pub(crate) unsafe fn blocks<'a>(doc: *const CanvasDoc) -> &'a [*mut CanvasBlock] {
    glib::ptr_array_items::<CanvasBlock>((*doc).blocks)
}

/// The id after the highest one in the document
unsafe fn next_id(doc: *const CanvasDoc) -> c_int {
    blocks(doc).iter().fold(0, |id, &b| id.max((*b).id)).wrapping_add(1)
}

unsafe fn add_block(doc: *mut CanvasDoc, b: *mut CanvasBlock) {
    (*b).id = next_id(doc);
    glib::g_ptr_array_add((*doc).blocks, b.cast());
}

/// # Safety
/// `doc` is a CanvasDoc; `text` NULL or a C string.
pub unsafe extern "C" fn canvas_doc_add_text(doc: *mut CanvasDoc, x: c_int, y: c_int, w: c_int, text: *const c_char) -> *mut CanvasBlock {
    let b = block_new(BLOCK_TEXT, x, y, if w > 0 { w } else { DEFAULT_TEXT_WIDTH }, 0);
    if !text.is_null() {
        glib::g_free((*b).text.cast());
        (*b).text = make_valid(text);
    }
    add_block(doc, b);
    b
}

/// # Safety
/// `doc` is a CanvasDoc; `src` NULL or a C string.
pub unsafe extern "C" fn canvas_doc_add_image(doc: *mut CanvasDoc, x: c_int, y: c_int, w: c_int, h: c_int, src: *const c_char) -> *mut CanvasBlock {
    let b = block_new(BLOCK_IMAGE, x, y, w, h);
    (*b).src = if src.is_null() { glib::strdup(b"") } else { glib::g_strdup(src) };
    add_block(doc, b);
    b
}

/// # Safety
/// `doc` is a CanvasDoc.
pub unsafe extern "C" fn canvas_doc_add_shape(doc: *mut CanvasDoc, x: c_int, y: c_int, w: c_int, h: c_int, shape_type: c_int) -> *mut CanvasBlock {
    let b = block_new(BLOCK_SHAPE, x, y, w.max(16), h.max(16));
    (*b).shape_type = shape_type;
    add_block(doc, b);
    b
}

/// # Safety
/// `doc` is a CanvasDoc.
pub unsafe extern "C" fn canvas_doc_add_table(doc: *mut CanvasDoc, x: c_int, y: c_int, rows: c_int, cols: c_int) -> *mut CanvasBlock {
    let rows = clamp(rows, 1, 50);
    let cols = clamp(cols, 1, 20);
    let b = block_new(BLOCK_TABLE, x, y, cols * 120, rows * 32);
    (*b).table_rows = rows;
    (*b).table_cols = cols;
    for _ in 0..rows * cols {
        glib::g_ptr_array_add((*b).cells, glib::strdup(b"").cast());
    }
    let width: c_int = 120;
    for _ in 0..cols {
        g_array_append_vals((*b).col_widths, (&width as *const c_int).cast(), 1);
    }
    add_block(doc, b);
    b
}

/// Index of a cell in cells, None when outside the table
unsafe fn cell_index(b: *const CanvasBlock, row: c_int, col: c_int) -> Option<usize> {
    let b = b.as_ref()?;
    if b.kind != BLOCK_TABLE || b.cells.is_null() || row < 0 || row >= b.table_rows || col < 0 || col >= b.table_cols {
        return None;
    }
    let idx = row.wrapping_mul(b.table_cols).wrapping_add(col) as c_uint;
    (idx < (*b.cells).len).then_some(idx as usize)
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_get_cell(b: *const CanvasBlock, row: c_int, col: c_int) -> *const c_char {
    match cell_index(b, row, col) {
        Some(i) => {
            let txt = *(*(*b).cells).pdata.add(i) as *const c_char;
            if txt.is_null() {
                c"".as_ptr()
            } else {
                txt
            }
        }
        None => c"".as_ptr(),
    }
}

/// # Safety
/// `b` is NULL or a CanvasBlock; `text` NULL or a C string.
pub unsafe extern "C" fn canvas_table_set_cell(b: *mut CanvasBlock, row: c_int, col: c_int, text: *const c_char) {
    if let Some(i) = cell_index(b, row, col) {
        let slot = (*(*b).cells).pdata.add(i);
        let valid = make_valid(if text.is_null() { c"".as_ptr() } else { text });
        glib::g_free(*slot);
        *slot = valid.cast();
    }
}

unsafe fn widths<'a>(b: &CanvasBlock) -> &'a mut [c_int] {
    let a = &*b.col_widths;
    if a.len == 0 {
        &mut []
    } else {
        std::slice::from_raw_parts_mut(a.data.cast::<c_int>(), a.len as usize)
    }
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_get_col_width(b: *const CanvasBlock, col: c_int) -> c_int {
    match b.as_ref() {
        Some(b) if b.kind == BLOCK_TABLE && !b.col_widths.is_null() && col >= 0 && (col as c_uint) < (*b.col_widths).len => widths(b)[col as usize],
        _ => 120,
    }
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_set_col_width(b: *mut CanvasBlock, col: c_int, width: c_int) {
    let Some(b) = b.as_mut() else {
        return;
    };
    if b.kind != BLOCK_TABLE || b.col_widths.is_null() || col < 0 || col as c_uint >= (*b.col_widths).len {
        return;
    }
    let w = widths(b);
    w[col as usize] = width.max(40);
    b.w = w.iter().fold(0 as c_int, |t, &x| t.wrapping_add(x));
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_insert_row(b: *mut CanvasBlock, at_row: c_int) {
    let Some(b) = b.as_mut() else {
        return;
    };
    if b.kind != BLOCK_TABLE || b.cells.is_null() {
        return;
    }
    let at_row = clamp(at_row, 0, b.table_rows);
    let insert_idx = at_row * b.table_cols;
    for c in 0..b.table_cols {
        g_ptr_array_insert(b.cells, insert_idx + c, glib::strdup(b"").cast());
    }
    b.table_rows += 1;
    b.h = b.table_rows * 32;
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_insert_col(b: *mut CanvasBlock, at_col: c_int) {
    let Some(b) = b.as_mut() else {
        return;
    };
    if b.kind != BLOCK_TABLE || b.cells.is_null() {
        return;
    }
    let at_col = clamp(at_col, 0, b.table_cols);
    for r in (0..b.table_rows).rev() {
        g_ptr_array_insert(b.cells, r * b.table_cols + at_col, glib::strdup(b"").cast());
    }
    b.table_cols += 1;
    let default_w: c_int = 120;
    g_array_insert_vals(b.col_widths, at_col as c_uint, (&default_w as *const c_int).cast(), 1);
    b.w = b.w.wrapping_add(default_w);
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_delete_row(b: *mut CanvasBlock, row: c_int) {
    let Some(b) = b.as_mut() else {
        return;
    };
    if b.kind != BLOCK_TABLE || b.table_rows <= 1 || row < 0 || row >= b.table_rows {
        return;
    }
    let start_idx = row * b.table_cols;
    for _ in 0..b.table_cols {
        g_ptr_array_remove_index(b.cells, start_idx as c_uint);
    }
    b.table_rows -= 1;
    b.h = b.table_rows * 32;
}

/// # Safety
/// `b` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_table_delete_col(b: *mut CanvasBlock, col: c_int) {
    let Some(b) = b.as_mut() else {
        return;
    };
    if b.kind != BLOCK_TABLE || b.table_cols <= 1 || col < 0 || col >= b.table_cols {
        return;
    }
    for r in (0..b.table_rows).rev() {
        g_ptr_array_remove_index(b.cells, (r * b.table_cols + col) as c_uint);
    }
    let w = *(*b.col_widths).data.cast::<c_int>().add(col as usize);
    g_array_remove_index(b.col_widths, col as c_uint);
    b.table_cols -= 1;
    b.w = b.w.wrapping_sub(w).max(40);
}

/// # Safety
/// `doc` is a CanvasDoc; `block` any pointer.
pub unsafe extern "C" fn canvas_doc_remove(doc: *mut CanvasDoc, block: *mut CanvasBlock) -> Gboolean {
    g_ptr_array_remove((*doc).blocks, block.cast())
}

/// # Safety
/// `doc` is a CanvasDoc; `block` any pointer.
pub unsafe extern "C" fn canvas_doc_raise(doc: *mut CanvasDoc, block: *mut CanvasBlock) {
    if let Some(i) = blocks(doc).iter().position(|&b| b == block) {
        g_ptr_array_steal_index((*doc).blocks, i as c_uint);
        glib::g_ptr_array_add((*doc).blocks, block.cast());
    }
}

unsafe fn runs<'a>(b: &CanvasBlock) -> &'a [CanvasRun] {
    glib::array_items::<CanvasRun>(b.runs)
}

/// # Safety
/// `block` is NULL or a CanvasBlock.
pub unsafe extern "C" fn canvas_block_add_run(block: *mut CanvasBlock, start: c_int, end: c_int, styles: c_uint) {
    let Some(b) = block.as_mut() else {
        return;
    };
    if b.kind != BLOCK_TEXT {
        return;
    }
    let len = char_len(b.text);
    let start = clamp(start, 0, len);
    let end = clamp(end, 0, len);
    if start >= end || styles == 0 {
        return;
    }
    // Styles of each character, then runs of equal styles again
    let mut flags = vec![0 as c_uint; len as usize];
    for r in runs(b) {
        for c in r.start.max(0)..r.end.min(len) {
            flags[c as usize] |= r.styles;
        }
    }
    for f in &mut flags[start as usize..end as usize] {
        *f |= styles;
    }
    let mut out = Vec::new();
    let mut c = 0;
    while c < flags.len() {
        let s = c;
        while c < flags.len() && flags[c] == flags[s] {
            c += 1;
        }
        if flags[s] != 0 {
            out.push(CanvasRun { start: s as c_int, end: c as c_int, styles: flags[s] });
        }
    }
    g_array_set_size(b.runs, 0);
    if !out.is_empty() {
        g_array_append_vals(b.runs, out.as_ptr().cast(), out.len() as c_uint);
    }
}

pub extern "C" fn canvas_doc_angle(a: f64) -> f64 {
    if !a.is_finite() {
        return 0.0;
    }
    let mut a = a % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    // Almost straight (or 360 after rounding): straight
    if a < 0.05 || a > 359.95 {
        0.0
    } else {
        a
    }
}

// ---- page.xml ----

struct ParseState {
    doc: *mut CanvasDoc,
    in_canvas: bool,
    text_block: *mut CanvasBlock,  // <text> being read
    table_block: *mut CanvasBlock, // <table> being read
    cell_row: c_int,
    cell_col: c_int,
    text: Vec<u8>,
    n_chars: c_int,
    spans: Vec<CanvasRun>, // open <span>s, end unused
}

unsafe fn attr(names: *mut *const c_char, values: *mut *const c_char, name: &CStr) -> *const c_char {
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        if CStr::from_ptr(*names.add(i)) == name {
            return *values.add(i);
        }
        i += 1;
    }
    null()
}

unsafe fn attr_int(names: *mut *const c_char, values: *mut *const c_char, name: &CStr) -> c_int {
    cstr(attr(names, values, name)).map_or(0, |v| glib::ascii_strtoll(v).0 as c_int)
}

/// g_strsplit(s, sep, -1): no piece for ""
fn split<'a>(s: &'a [u8], sep: u8) -> Vec<&'a [u8]> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(|&c| c == sep).collect()
    }
}

fn strtod(s: &[u8]) -> f64 {
    glib::ascii_strtod(s).0
}

/// count numbers separated by ',' into out; also reads the notes saved with
/// a ',' decimal point (French locale), where "16,3,17,0" is 16.3 and 17.0.
/// false when s holds neither form.
fn parse_numbers(s: &[u8], out: &mut [f64]) -> bool {
    let count = out.len();
    let parts = split(s, b',');
    let n = parts.len();
    if n != count && n != 2 * count {
        return false;
    }
    for (k, o) in out.iter_mut().enumerate() {
        *o = if n == count { strtod(parts[k]) } else { strtod(&[parts[2 * k], b".", parts[2 * k + 1]].concat()) };
    }
    true
}

fn parse_styles(s: Option<&[u8]>) -> c_uint {
    let Some(s) = s.filter(|s| !s.is_empty()) else {
        return 0;
    };
    let mut styles = 0;
    for word in s.split(|&c| c == b' ' || c == b',') {
        for (k, name) in STYLE_NAMES.iter().enumerate() {
            if word == *name {
                styles |= 1 << k;
            }
        }
    }
    styles
}

unsafe fn id_taken(doc: *const CanvasDoc, own: *const CanvasBlock, id: c_int) -> bool {
    blocks(doc).iter().any(|&o| o as *const CanvasBlock != own && (*o).id == id)
}

/// The id and the bound ends of the block just read; a missing or repeated
/// id keeps the new one it was given
unsafe fn read_ids(doc: *mut CanvasDoc, names: *mut *const c_char, values: *mut *const c_char) {
    let bp = *blocks(doc).last().expect("a block was just added");
    let b = &mut *bp;
    let id = attr_int(names, values, c"id");
    if id > 0 && !id_taken(doc, bp, id) {
        b.id = id;
    }
    b.locked = (attr_int(names, values, c"locked") != 0) as Gboolean;
    b.group = attr_int(names, values, c"group").max(0);
    if b.kind == BLOCK_SHAPE {
        b.start_id = attr_int(names, values, c"start").max(0);
        b.end_id = attr_int(names, values, c"end").max(0);
        if let Some(angle) = cstr(attr(names, values, c"angle")) {
            b.angle = canvas_doc_angle(strtod(angle));
        }
    }
}

unsafe extern "C" fn on_start(_: *mut c_void, element: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, error: *mut *mut c_void) {
    let st = &mut *data.cast::<ParseState>();
    let element = CStr::from_ptr(element).to_bytes();
    if !st.in_canvas {
        if element != b"canvas" {
            set_error(error, g_markup_error_quark(), MARKUP_ERROR_INVALID_CONTENT, b"not a canvas page");
            return;
        }
        st.in_canvas = true;
        return;
    }
    if !st.table_block.is_null() {
        if element == b"cell" {
            st.cell_row = attr_int(names, values, c"row");
            st.cell_col = attr_int(names, values, c"col");
            st.text.clear();
        }
        return;
    }
    if !st.text_block.is_null() {
        if element == b"span" {
            st.spans.push(CanvasRun { start: st.n_chars, end: 0, styles: parse_styles(cstr(attr(names, values, c"s"))) });
        }
        return;
    }
    let x = attr_int(names, values, c"x");
    let y = attr_int(names, values, c"y");
    let w = attr_int(names, values, c"w");
    let h = attr_int(names, values, c"h");
    let doc = st.doc;
    let before = (*(*doc).blocks).len;
    match element {
        b"text" => {
            let b = canvas_doc_add_text(doc, x, y, w, null());
            st.text_block = b;
            (*b).h = h.max(0);
            (*b).centered = (cstr(attr(names, values, c"align")) == Some(b"center")) as Gboolean;
            st.text.clear();
            st.n_chars = 0;
        }
        b"image" => {
            let src = attr(names, values, c"src");
            if cstr(src).is_some_and(|s| !s.is_empty()) {
                let b = canvas_doc_add_image(doc, x, y, w, h, src);
                if let Some(crop) = cstr(attr(names, values, c"crop")) {
                    let mut v = [0.0; 4];
                    if parse_numbers(crop, &mut v) {
                        (*b).crop_x = v[0];
                        (*b).crop_y = v[1];
                        (*b).crop_w = v[2];
                        (*b).crop_h = v[3];
                    }
                }
            }
        }
        b"shape" => {
            let kind = cstr(attr(names, values, c"type"));
            let stype = SHAPE_NAMES.iter().position(|n| kind == Some(n)).unwrap_or(0) as c_int;
            let b = &mut *canvas_doc_add_shape(doc, x, y, w, h, stype);
            let stroke = attr(names, values, c"stroke");
            if !stroke.is_null() {
                glib::g_free(b.stroke_color.cast());
                b.stroke_color = glib::g_strdup(stroke);
            }
            if let Some(fill) = cstr(attr(names, values, c"fill")) {
                if let Some(k) = FILL_NAMES.iter().position(|n| fill == *n) {
                    b.fill_style = k as c_int;
                }
            }
            let label = attr(names, values, c"label");
            if cstr(label).is_some_and(|l| !l.is_empty()) {
                b.text = make_valid(label);
            }
            b.stroke_width = attr_int(names, values, c"stroke_width").max(1);
            b.rough = (attr_int(names, values, c"rough") != 0) as Gboolean;
            if let Some(pts) = cstr(attr(names, values, c"points")).filter(|p| !p.is_empty()) {
                for pair in split(pts, b' ') {
                    let mut v = [0.0; 2];
                    if parse_numbers(pair, &mut v) {
                        let pt = CanvasPoint { x: v[0], y: v[1] };
                        g_array_append_vals(b.points, (&pt as *const CanvasPoint).cast(), 1);
                    }
                }
            }
        }
        b"table" => {
            let rows = attr_int(names, values, c"rows").max(1);
            let cols = attr_int(names, values, c"cols").max(1);
            let b = canvas_doc_add_table(doc, x, y, rows, cols);
            st.table_block = b;
            if w > 0 {
                (*b).w = w;
            }
            if h > 0 {
                (*b).h = h;
            }
            if let Some(cw) = cstr(attr(names, values, c"col_widths")) {
                for (i, part) in split(cw, b',').into_iter().enumerate().take(cols.max(0) as usize) {
                    let colw = glib::ascii_strtoll(part).0 as c_int;
                    if colw > 0 {
                        canvas_table_set_col_width(b, i as c_int, colw);
                    }
                }
            }
        }
        _ => {}
    }
    if (*(*doc).blocks).len > before {
        read_ids(doc, names, values);
    }
}

/// The text read so far as the text of the block being read
unsafe fn set_block_text(st: &ParseState) {
    let b = &mut *st.text_block;
    glib::g_free(b.text.cast());
    b.text = glib::strdup(&st.text);
}

unsafe extern "C" fn on_end(_: *mut c_void, element: *const c_char, data: *mut c_void, _: *mut *mut c_void) {
    let st = &mut *data.cast::<ParseState>();
    let element = CStr::from_ptr(element).to_bytes();
    if !st.table_block.is_null() {
        if element == b"cell" {
            let text = cstring(&st.text);
            canvas_table_set_cell(st.table_block, st.cell_row, st.cell_col, text.as_ptr());
        } else if element == b"table" {
            st.table_block = null_mut();
        }
        return;
    }
    if st.text_block.is_null() {
        return;
    }
    if element == b"span" && !st.spans.is_empty() {
        let r = st.spans.pop().expect("an open span");
        // The runs refer to the text read so far
        set_block_text(st);
        canvas_block_add_run(st.text_block, r.start, st.n_chars, r.styles);
    } else if element == b"text" {
        set_block_text(st);
        st.text_block = null_mut();
        st.spans.clear();
    }
}

unsafe extern "C" fn on_text(_: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _: *mut *mut c_void) {
    let st = &mut *data.cast::<ParseState>();
    if st.text_block.is_null() && st.table_block.is_null() {
        return;
    }
    let valid = g_utf8_make_valid(text, len as isize);
    st.n_chars = st.n_chars.wrapping_add(char_len(valid));
    st.text.extend_from_slice(glib::take(valid).unwrap_or_default().as_slice());
}

static PARSER: GMarkupParser = GMarkupParser { start_element: Some(on_start), end_element: Some(on_end), text: Some(on_text), ..GMarkupParser::NONE };

/// # Safety
/// `xml` is NULL or length bytes (a C string when length < 0); `error` NULL
/// or a GError location.
pub unsafe extern "C" fn canvas_doc_parse(xml: *const c_char, length: isize, error: *mut *mut c_void) -> *mut CanvasDoc {
    if xml.is_null() {
        set_error(error, g_markup_error_quark(), MARKUP_ERROR_EMPTY, b"empty canvas page");
        return null_mut();
    }
    let mut st = ParseState { doc: canvas_doc_new(), in_canvas: false, text_block: null_mut(), table_block: null_mut(), cell_row: 0, cell_col: 0, text: Vec::new(), n_chars: 0, spans: Vec::new() };
    let ctx = glib::g_markup_parse_context_new(&PARSER, 0, (&mut st as *mut ParseState).cast(), null_mut());
    let mut ok = glib::g_markup_parse_context_parse(ctx, xml, length, error) != 0 && glib::g_markup_parse_context_end_parse(ctx, error) != 0;
    glib::g_markup_parse_context_free(ctx);
    if ok && !st.in_canvas {
        set_error(error, g_markup_error_quark(), MARKUP_ERROR_EMPTY, b"empty canvas page");
        ok = false;
    }
    if !ok {
        canvas_doc_free(st.doc);
        return null_mut();
    }
    st.doc
}

fn append_styles(out: &mut Vec<u8>, styles: c_uint) {
    let mut first = true;
    for (k, name) in STYLE_NAMES.iter().enumerate() {
        if styles & (1 << k) == 0 {
            continue;
        }
        if !first {
            out.push(b' ');
        }
        out.extend_from_slice(name);
        first = false;
    }
}

unsafe fn append_text_body(out: &mut Vec<u8>, b: &CanvasBlock) {
    let text = b.text;
    let len = char_len(text);
    let mut pos = 0;
    for r in runs(b) {
        let start = clamp(r.start, pos, len);
        let end = clamp(r.end, start, len);
        if start == end {
            continue;
        }
        out.extend(escape_range(at_char(text, pos), at_char(text, start)));
        out.extend_from_slice(b"<span s=\"");
        append_styles(out, r.styles);
        out.extend_from_slice(b"\">");
        out.extend(escape_range(at_char(text, start), at_char(text, end)));
        out.extend_from_slice(b"</span>");
        pos = end;
    }
    let all = CStr::from_ptr(text).to_bytes().len();
    out.extend(escape_range(at_char(text, pos), text.add(all)));
}

/// The id (the bound ends, the lock, the group) of b, written after the tag
/// name of its element
fn ids(b: &CanvasBlock) -> Vec<u8> {
    let mut s = format!(" id=\"{}\"", b.id);
    if b.start_id > 0 {
        s += &format!(" start=\"{}\"", b.start_id);
    }
    if b.end_id > 0 {
        s += &format!(" end=\"{}\"", b.end_id);
    }
    if b.locked != 0 {
        s += " locked=\"1\"";
    }
    if b.group > 0 {
        s += &format!(" group=\"{}\"", b.group);
    }
    if b.kind == BLOCK_SHAPE && canvas_doc_angle(b.angle) != 0.0 {
        s += &format!(" angle=\"{}\"", glib::ascii_formatd(c"%.1f", canvas_doc_angle(b.angle)));
    }
    s.into_bytes()
}

/// A number with a '.' decimal point whatever the locale (printf would
/// write "16,3" in a French locale, read back as two numbers)
fn number(format: &CStr, v: f64) -> String {
    glib::ascii_formatd(format, v)
}

unsafe fn str_or<'a>(p: *const c_char, fallback: &'a [u8]) -> &'a [u8] {
    cstr(p).unwrap_or(fallback)
}

unsafe fn append_block(out: &mut Vec<u8>, b: &CanvasBlock) {
    match b.kind {
        BLOCK_TEXT => {
            out.extend_from_slice(b"  <text");
            out.extend(ids(b));
            out.extend_from_slice(format!(" x=\"{}\" y=\"{}\" w=\"{}\"", b.x, b.y, b.w).as_bytes());
            if b.h > 0 {
                out.extend_from_slice(format!(" h=\"{}\"", b.h).as_bytes());
            }
            if b.centered != 0 {
                out.extend_from_slice(b" align=\"center\"");
            }
            out.push(b'>');
            append_text_body(out, b);
            out.extend_from_slice(b"</text>\n");
        }
        BLOCK_IMAGE => {
            out.extend_from_slice(b"  <image");
            out.extend(ids(b));
            out.extend_from_slice(format!(" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\" src=\"", b.x, b.y, b.w, b.h).as_bytes());
            out.extend(escape(str_or(b.src, b"(null)")));
            out.push(b'"');
            if b.crop_w > 0.0 && b.crop_h > 0.0 && (b.crop_x > 0.001 || b.crop_y > 0.001 || b.crop_w < 0.999 || b.crop_h < 0.999) {
                let crop = [b.crop_x, b.crop_y, b.crop_w, b.crop_h].map(|v| number(c"%.4f", v)).join(",");
                out.extend_from_slice(b" crop=\"");
                out.extend(escape(crop.as_bytes()));
                out.push(b'"');
            }
            out.extend_from_slice(b"/>\n");
        }
        BLOCK_SHAPE => {
            let points: Vec<String> = if b.points.is_null() { Vec::new() } else { glib::array_items::<CanvasPoint>(b.points).iter().map(|p| format!("{},{}", number(c"%.1f", p.x), number(c"%.1f", p.y))).collect() };
            out.extend_from_slice(b"  <shape");
            out.extend(ids(b));
            out.extend_from_slice(b" type=\"");
            out.extend(escape(SHAPE_NAMES[b.shape_type as usize]));
            out.extend_from_slice(format!("\" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\" stroke=\"", b.x, b.y, b.w, b.h).as_bytes());
            out.extend(escape(str_or(b.stroke_color, b"fg")));
            out.extend_from_slice(b"\" fill=\"");
            out.extend(escape(FILL_NAMES[b.fill_style as usize]));
            out.extend_from_slice(format!("\" stroke_width=\"{}\" rough=\"{}\" points=\"", b.stroke_width, (b.rough != 0) as c_int).as_bytes());
            out.extend(escape(points.join(" ").as_bytes()));
            out.push(b'"');
            if let Some(label) = cstr(b.text).filter(|t| !t.is_empty()) {
                // The label, its line breaks kept as character references
                let esc = escape(label);
                out.extend_from_slice(b" label=\"");
                for &c in &esc {
                    if c == b'\n' {
                        out.extend_from_slice(b"&#10;");
                    } else {
                        out.push(c);
                    }
                }
                out.push(b'"');
            }
            out.extend_from_slice(b"/>\n");
        }
        BLOCK_TABLE => {
            let cw: Vec<String> = if b.col_widths.is_null() { Vec::new() } else { widths(b).iter().map(|w| w.to_string()).collect() };
            out.extend_from_slice(b"  <table");
            out.extend(ids(b));
            out.extend_from_slice(format!(" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\" rows=\"{}\" cols=\"{}\" col_widths=\"{}\">\n", b.x, b.y, b.w, b.h, b.table_rows, b.table_cols, cw.join(",")).as_bytes());
            for r in 0..b.table_rows {
                for c in 0..b.table_cols {
                    let cell = CStr::from_ptr(canvas_table_get_cell(b, r, c)).to_bytes();
                    out.extend_from_slice(format!("    <cell row=\"{r}\" col=\"{c}\">").as_bytes());
                    out.extend(escape(cell));
                    out.extend_from_slice(b"</cell>\n");
                }
            }
            out.extend_from_slice(b"  </table>\n");
        }
        _ => {}
    }
}

/// # Safety
/// `doc` is NULL or a CanvasDoc.
pub unsafe extern "C" fn canvas_doc_to_xml(doc: *const CanvasDoc) -> *mut c_char {
    let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<canvas version=\"1\">\n".to_vec();
    if !doc.is_null() {
        for &b in blocks(doc) {
            append_block(&mut out, &*b);
        }
    }
    out.extend_from_slice(b"</canvas>\n");
    glib::strdup(&out)
}

/// # Safety
/// `dir` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn canvas_doc_load(dir: *const c_char, error: *mut *mut c_void) -> *mut CanvasDoc {
    if g_file_test(dir, FILE_TEST_IS_DIR) == 0 {
        set_error(error, g_file_error_quark(), FILE_ERROR_NOENT, &[&b"no canvas note at "[..], str_or(dir, b"(null)")].concat());
        return null_mut();
    }
    let path = build(dir, PAGE_FILE.as_ptr());
    let mut xml: *mut c_char = null_mut();
    let mut len = 0usize;
    let mut doc = null_mut();
    if g_file_test(path, FILE_TEST_EXISTS) == 0 {
        doc = canvas_doc_new();
    } else if g_file_get_contents(path, &mut xml, &mut len, error) != 0 {
        doc = canvas_doc_parse(xml, len as isize, error);
    }
    glib::g_free(xml.cast());
    glib::g_free(path.cast());
    doc
}

/// # Safety
/// `doc` is a CanvasDoc; `dir` a C string; `error` NULL or a GError
/// location.
pub unsafe extern "C" fn canvas_doc_save(doc: *const CanvasDoc, dir: *const c_char, error: *mut *mut c_void) -> Gboolean {
    if g_mkdir_with_parents(dir, 0o755) != 0 {
        set_error(error, g_file_error_quark(), FILE_ERROR_FAILED, &[&b"cannot create "[..], str_or(dir, b"(null)")].concat());
        return 0;
    }
    let path = build(dir, PAGE_FILE.as_ptr());
    let xml = canvas_doc_to_xml(doc);
    let ok = g_file_set_contents(path, xml, -1, error);
    glib::g_free(xml.cast());
    glib::g_free(path.cast());
    ok
}

/// # Safety
/// `dir` is a C string; `title` NULL or a C string; `error` NULL or a
/// GError location.
pub unsafe extern "C" fn canvas_doc_create(dir: *const c_char, title: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let doc = canvas_doc_new();
    if cstr(title).is_some_and(|t| !t.is_empty()) {
        let b = canvas_doc_add_text(doc, STARTER_X, STARTER_Y, STARTER_WIDTH, title);
        canvas_block_add_run(b, 0, char_len((*b).text), STYLE_HEADING);
    }
    let ok = canvas_doc_save(doc, dir, error);
    canvas_doc_free(doc);
    ok
}

/// Names in a directory (none if it does not open)
unsafe fn dir_names(dir: *const c_char) -> Option<Vec<std::ffi::CString>> {
    let d = g_dir_open(dir, 0, null_mut());
    if d.is_null() {
        return None;
    }
    let mut names = Vec::new();
    while let Some(n) = cstr(g_dir_read_name(d)) {
        names.push(cstring(n));
    }
    g_dir_close(d);
    Some(names)
}

/// # Safety
/// `dir` is a C string.
pub unsafe extern "C" fn canvas_doc_delete(dir: *const c_char) -> Gboolean {
    let media = build(dir, MEDIA_DIR.as_ptr());
    for name in dir_names(media).unwrap_or_default() {
        let full = build(media, name.as_ptr());
        if g_file_test(full, FILE_TEST_IS_REGULAR) != 0 {
            g_remove(full);
        }
        glib::g_free(full.cast());
    }
    g_rmdir(media);
    glib::g_free(media.cast());
    let page = build(dir, PAGE_FILE.as_ptr());
    g_remove(page);
    glib::g_free(page.cast());
    g_rmdir(dir);
    (g_file_test(dir, FILE_TEST_EXISTS) == 0) as Gboolean
}

// ---- Media ----

/// # Safety
/// `doc` is a CanvasDoc; `dir` a C string.
pub unsafe extern "C" fn canvas_doc_prune_media(doc: *const CanvasDoc, dir: *const c_char) -> c_uint {
    let media = build(dir, MEDIA_DIR.as_ptr());
    let mut removed: c_uint = 0;
    if let Some(names) = dir_names(media) {
        let used: Vec<&[u8]> = blocks(doc).iter().filter(|&&b| (*b).kind == BLOCK_IMAGE).filter_map(|&b| cstr((*b).src)).collect();
        for name in names {
            let rel = [MEDIA_DIR.to_bytes(), b"/", name.as_bytes()].concat();
            if !used.contains(&rel.as_slice()) {
                let full = build(media, name.as_ptr());
                if g_file_test(full, FILE_TEST_IS_REGULAR) != 0 && g_remove(full) == 0 {
                    removed += 1;
                }
                glib::g_free(full.cast());
            }
        }
    }
    glib::g_free(media.cast());
    removed
}

/// # Safety
/// `dir` is a C string; `ext` NULL or a C string.
pub unsafe extern "C" fn canvas_doc_new_media_path(dir: *const c_char, ext: *const c_char) -> *mut c_char {
    let media = build(dir, MEDIA_DIR.as_ptr());
    let mut max: u64 = 0;
    for name in dir_names(media).unwrap_or_default() {
        let (n, read) = glib::ascii_strtoull(name.as_bytes(), 10);
        if read != 0 && n > max {
            max = n;
        }
    }
    glib::g_free(media.cast());
    let mut e = cstr(ext).filter(|e| !e.is_empty()).unwrap_or(b"png");
    if e[0] == b'.' {
        e = &e[1..];
    }
    let path = [format!("media/{:04}.", max.wrapping_add(1)).as_bytes(), e].concat();
    glib::strdup(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let mut v = [0.0; 2];
        assert!(parse_numbers(b"16,3,17,0", &mut v));
        assert_eq!(v, [16.3, 17.0]);
        assert!(parse_numbers(b"1.5,2", &mut v));
        assert_eq!(v, [1.5, 2.0]);
        assert!(!parse_numbers(b"", &mut v));
        assert!(!parse_numbers(b"1,2,3", &mut v));
    }

    #[test]
    fn styles_and_angles() {
        assert_eq!(parse_styles(Some(b"b i,code  x")), 1 | 2 | 16);
        assert_eq!(canvas_doc_angle(-30.0), 330.0);
        assert_eq!(canvas_doc_angle(359.97), 0.0);
        assert_eq!(canvas_doc_angle(f64::NAN), 0.0);
    }
}
