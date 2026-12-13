//! Styled preview documents built in worker threads (see
//! src/preview/preview_doc.h). preview_doc_appendf() takes a printf format:
//! it is static inline in the header (Rust cannot define C-variadic
//! functions) and gives its text to preview_doc_append().

use crate::glib::{self, cstr, GArray, GHashTable, GPtrArray, GString, Gboolean};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::ptr::null_mut;

// PreviewStyle (the values used in Rust)
pub const STYLE_PLAIN: c_int = 0;
pub const STYLE_TITLE: c_int = 1;
pub const STYLE_DIM: c_int = 2;
pub const STYLE_SECTION: c_int = 3;
pub const STYLE_BOLD: c_int = 4;
pub const STYLE_ITALIC: c_int = 5;
pub const STYLE_KEY: c_int = 11;
pub const STYLE_COMMENT: c_int = 15;
pub const STYLE_ADDED: c_int = 16;
pub const STYLE_REMOVED: c_int = 17;
pub const STYLE_HUNK: c_int = 18;
pub const STYLE_FILE: c_int = 19;
pub const STYLE_ERROR: c_int = 20;
pub const STYLE_WARNING: c_int = 21;
pub const STYLE_INFO: c_int = 22;
pub const STYLE_SUCCESS: c_int = 23;
pub const STYLE_INDENT: c_int = 30;
pub const STYLE_INDENT2: c_int = 31;
pub const STYLE_INDENT3: c_int = 32;
pub const STYLE_FONT: c_int = 33;
pub const STYLE_PARAGRAPH: c_int = 41;
pub const STYLE_OUTLINE1: c_int = 42;
const STYLE_COUNT: c_int = 48;

/// PreviewDocFormat
const DOC_TEXT: c_int = 0;
/// PREVIEW_DOC_LABEL_WIDTH
const LABEL_WIDTH: c_int = 14;
/// PREVIEW_DOC_IMAGE_CHAR
const IMAGE_CHAR: &[u8] = "\u{fffc}".as_bytes();
/// PREVIEW_FOLD_AUTO, PREVIEW_FOLD_OPEN
pub const FOLD_AUTO: c_int = 0;
pub const FOLD_OPEN: c_int = c_int::MAX;
/// PREVIEW_FOLD_MARK_OPEN, PREVIEW_FOLD_MARK_CLOSED
pub const FOLD_MARK_OPEN: &str = "\u{25be}";
pub const FOLD_MARK_CLOSED: &str = "\u{25b8}";
/// PreviewAlign: LEFT .. JUSTIFY
const ALIGN_JUSTIFY: c_int = 3;

/// PreviewSpan
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PreviewSpan {
    pub start: c_int,
    pub end: c_int,
    pub style: c_int,
    pub arg: *mut c_char,
}

/// PreviewImage
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PreviewImage {
    pub offset: c_int,
    pub data: *mut c_void, // GBytes
    pub max_width: c_int,
    pub width: c_int,
    pub height: c_int,
    pub stride: c_int,
}

/// PreviewFoldPoint
#[repr(C)]
pub struct PreviewFoldPoint {
    pub start: c_int,
    pub end: c_int,
    pub id: *mut c_char,
    pub folded: Gboolean,
}

/// PreviewPathPoint
#[repr(C)]
pub struct PreviewPathPoint {
    pub start: c_int,
    pub path: *mut c_char,
}

/// PreviewParagraph
#[repr(C)]
pub struct PreviewParagraph {
    pub align: c_int,
    pub left: c_int,
    pub right: c_int,
    pub indent: c_int,
    pub above: c_int,
    pub below: c_int,
}

/// PreviewFold
#[repr(C)]
pub struct PreviewFold {
    pub level: c_int,
    pub toggled: *mut GHashTable,
}

/// PreviewDoc
#[repr(C)]
pub struct PreviewDoc {
    pub format: c_int,
    pub text: *mut GString,
    pub n_chars: c_int,
    pub spans: *mut GArray,
    pub images: *mut GArray,
    pub monospace: Gboolean,
    pub wrap: Gboolean,
    pub label_width: c_int,
    pub scroll_to_end: Gboolean,
    pub font_files: *mut GPtrArray,
    pub pages: c_uint,
    pub paged: Gboolean,
    pub parts_drawn: c_uint,
    pub parts: c_uint,
    pub image_zoom: f64,
    pub folds: *mut GArray,
    pub paths: *mut GArray,
}

extern "C" {
    fn g_utf8_strlen(p: *const c_char, max: isize) -> c_long;
    fn g_utf8_validate_len(text: *const c_char, max_len: usize, end: *mut *const c_char) -> Gboolean;
    fn g_utf8_get_char_validated(p: *const c_char, max_len: isize) -> u32;
    fn g_ascii_strncasecmp(a: *const c_char, b: *const c_char, n: usize) -> c_int;
    fn g_checksum_new(kind: c_int) -> *mut c_void;
    fn g_checksum_update(sum: *mut c_void, data: *const u8, len: isize);
    fn g_checksum_get_string(sum: *mut c_void) -> *const c_char;
    fn g_checksum_free(sum: *mut c_void);
    fn g_hash_table_get_keys_as_ptr_array(table: *mut GHashTable) -> *mut GPtrArray;
    fn g_hash_table_remove(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_hash_table_add(table: *mut GHashTable, key: *mut c_void) -> Gboolean;
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut c_void;
    fn sscanf(s: *const c_char, format: *const c_char, ...) -> c_int;
}

const G_CHECKSUM_SHA1: c_int = 1;

/// style >= PREVIEW_STYLE_COUNT: the enum is unsigned in C (no negative
/// value), so a negative style is out of range too
fn out_of_range(style: c_int) -> bool {
    style as c_uint >= STYLE_COUNT as c_uint
}

unsafe fn array_new<T>() -> *mut GArray {
    glib::g_array_new(0, 0, std::mem::size_of::<T>() as u32)
}

unsafe fn push<T>(array: *mut GArray, item: T) {
    glib::g_array_append_vals(array, (&item as *const T).cast(), 1);
}

unsafe fn items<'a, T>(array: *const GArray) -> &'a [T] {
    glib::array_items(array)
}

/// g_utf8_strlen() as the C's (gint) cast
unsafe fn strlen_chars(p: *const c_char, len: isize) -> c_int {
    g_utf8_strlen(p, len) as c_int
}

// ---------------------------------------------------------------------------
// The document

/// doc->monospace and doc->wrap
///
/// # Safety
/// `doc` is a PreviewDoc.
pub unsafe fn set_layout(doc: *mut PreviewDoc, monospace: bool, wrap: bool) {
    (*doc).monospace = monospace as Gboolean;
    (*doc).wrap = wrap as Gboolean;
}

/// doc->monospace only (wrap kept)
///
/// # Safety
/// `doc` is a PreviewDoc.
pub unsafe fn set_monospace(doc: *mut PreviewDoc) {
    (*doc).monospace = 1;
}

/// doc->text
///
/// # Safety
/// `doc` is a PreviewDoc, not changed while the result is used.
pub unsafe fn text<'a>(doc: *mut PreviewDoc) -> &'a [u8] {
    let t = (*doc).text;
    if (*t).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*t).str.cast(), (*t).len)
    }
}

/// doc->spans
///
/// # Safety
/// `doc` is a PreviewDoc, not changed while the result is used.
pub unsafe fn spans<'a>(doc: *mut PreviewDoc) -> &'a [PreviewSpan] {
    glib::array_items((*doc).spans)
}

/// Appends bytes (valid UTF-8 or not: the document checks)
///
/// # Safety
/// `doc` is a PreviewDoc.
pub unsafe fn append(doc: *mut PreviewDoc, text: &[u8]) {
    preview_doc_append_len(doc, text.as_ptr().cast(), text.len() as isize);
}

#[no_mangle]
pub extern "C" fn preview_doc_new() -> *mut PreviewDoc {
    // SAFETY: a zeroed PreviewDoc filled in
    unsafe {
        let doc = glib::g_malloc0(std::mem::size_of::<PreviewDoc>()).cast::<PreviewDoc>();
        let d = &mut *doc;
        d.format = DOC_TEXT;
        d.text = glib::g_string_new(std::ptr::null());
        d.spans = array_new::<PreviewSpan>();
        d.images = array_new::<PreviewImage>();
        d.folds = array_new::<PreviewFoldPoint>();
        d.paths = array_new::<PreviewPathPoint>();
        d.wrap = 1;
        d.image_zoom = 1.0;
        d.label_width = LABEL_WIDTH;
        doc
    }
}

/// # Safety
/// `source` is NULL or a C string the document takes
#[no_mangle]
pub unsafe extern "C" fn preview_doc_new_source(format: c_int, source: *mut c_char) -> *mut PreviewDoc {
    let doc = preview_doc_new();
    let d = &mut *doc;
    d.format = format;
    let bytes = cstr(source).unwrap_or_default();
    glib::g_string_append_len(d.text, bytes.as_ptr().cast(), bytes.len() as isize);
    d.n_chars = strlen_chars((*d.text).str, (*d.text).len as isize);
    glib::g_free(source.cast());
    doc
}

/// # Safety
/// `doc` is NULL or a document of preview_doc_new()
#[no_mangle]
pub unsafe extern "C" fn preview_doc_free(doc: *mut PreviewDoc) {
    if doc.is_null() {
        return;
    }
    let d = &mut *doc;
    for s in items::<PreviewSpan>(d.spans) {
        glib::g_free(s.arg.cast());
    }
    for i in items::<PreviewImage>(d.images) {
        g_bytes_unref(i.data);
    }
    for f in items::<PreviewFoldPoint>(d.folds) {
        glib::g_free(f.id.cast());
    }
    g_array_free(d.spans, 1);
    g_array_free(d.images, 1);
    g_array_free(d.folds, 1);
    for p in items::<PreviewPathPoint>(d.paths) {
        glib::g_free(p.path.cast());
    }
    g_array_free(d.paths, 1);
    if !d.font_files.is_null() {
        g_ptr_array_free(d.font_files, 1);
    }
    glib::g_string_free(d.text, 1);
    glib::g_free(doc.cast());
}

/// # Safety
/// `doc` is a document
#[no_mangle]
pub unsafe extern "C" fn preview_doc_offset(doc: *const PreviewDoc) -> c_int {
    (*doc).n_chars
}

/// # Safety
/// `doc` is a document; `text` NULL or len bytes (len < 0: a C string)
#[no_mangle]
pub unsafe extern "C" fn preview_doc_append_len(doc: *mut PreviewDoc, text: *const c_char, len: isize) {
    if text.is_null() {
        return;
    }
    let n = if len < 0 { libc::strlen(text) } else { len as usize };
    if n == 0 {
        return;
    }
    let d = &mut *doc;
    if g_utf8_validate_len(text, n, null_mut()) != 0 {
        glib::g_string_append_len(d.text, text, n as isize);
        d.n_chars = d.n_chars.wrapping_add(strlen_chars(text, n as isize));
    } else {
        let valid = glib::g_utf8_make_valid(text, n as isize);
        glib::g_string_append_len(d.text, valid, -1);
        d.n_chars = d.n_chars.wrapping_add(strlen_chars(valid, -1));
        glib::g_free(valid.cast());
    }
}

/// Appends bytes (made valid UTF-8)
unsafe fn append_bytes(doc: *mut PreviewDoc, text: &[u8]) {
    preview_doc_append_len(doc, text.as_ptr().cast(), text.len() as isize);
}

/// # Safety
/// `doc` is a document; `text` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_append(doc: *mut PreviewDoc, style: c_int, text: *const c_char) {
    let start = (*doc).n_chars;
    preview_doc_append_len(doc, text, -1);
    preview_doc_add_span(doc, start, (*doc).n_chars, style);
}

unsafe fn append_styled(doc: *mut PreviewDoc, style: c_int, text: &[u8]) {
    let start = (*doc).n_chars;
    append_bytes(doc, text);
    preview_doc_add_span(doc, start, (*doc).n_chars, style);
}

/// # Safety
/// `doc` is a document
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int) {
    if style == STYLE_PLAIN || out_of_range(style) || end <= start {
        return;
    }
    push((*doc).spans, PreviewSpan { start, end, style, arg: null_mut() });
}

/// # Safety
/// `doc` is a document; `arg` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_arg_span(doc: *mut PreviewDoc, start: c_int, end: c_int, style: c_int, arg: *const c_char) {
    if end <= start || arg.is_null() || style == STYLE_PLAIN || out_of_range(style) {
        return;
    }
    push((*doc).spans, PreviewSpan { start, end, style, arg: glib::g_strdup(arg) });
}

/// # Safety
/// As preview_doc_add_arg_span()
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_font_span(doc: *mut PreviewDoc, start: c_int, end: c_int, description: *const c_char) {
    preview_doc_add_arg_span(doc, start, end, STYLE_FONT, description);
}

/// # Safety
/// `doc` is a document; `para` a PreviewParagraph
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_paragraph_span(doc: *mut PreviewDoc, start: c_int, end: c_int, para: *const PreviewParagraph) {
    let p = &*para;
    let arg = glib::cstring(format!("{} {} {} {} {} {}", p.align, p.left, p.right, p.indent, p.above, p.below).as_bytes());
    preview_doc_add_arg_span(doc, start, end, STYLE_PARAGRAPH, arg.as_ptr());
}

/// # Safety
/// `arg` is NULL or a C string; `para` a PreviewParagraph
#[no_mangle]
pub unsafe extern "C" fn preview_paragraph_parse(arg: *const c_char, para: *mut PreviewParagraph) -> Gboolean {
    let mut align: c_int = 0;
    std::ptr::write_bytes(para, 0, 1);
    let p = &mut *para;
    if arg.is_null()
        || sscanf(arg, c"%d %d %d %d %d %d".as_ptr(), &mut align as *mut c_int, &mut p.left as *mut c_int, &mut p.right as *mut c_int, &mut p.indent as *mut c_int, &mut p.above as *mut c_int, &mut p.below as *mut c_int) != 6
        || !(0..=ALIGN_JUSTIFY).contains(&align)
    {
        return 0;
    }
    p.align = align;
    1
}

/// # Safety
/// `doc` and `other` are documents
#[no_mangle]
pub unsafe extern "C" fn preview_doc_append_doc(doc: *mut PreviewDoc, other: *const PreviewDoc) {
    let d = &mut *doc;
    let o = &*other;
    let base = d.n_chars;
    glib::g_string_append_len(d.text, (*o.text).str, (*o.text).len as isize);
    d.n_chars = d.n_chars.wrapping_add(o.n_chars);
    for &s in items::<PreviewSpan>(o.spans) {
        push(d.spans, PreviewSpan { start: s.start.wrapping_add(base), end: s.end.wrapping_add(base), style: s.style, arg: glib::g_strdup(s.arg) });
    }
    for &i in items::<PreviewImage>(o.images) {
        g_bytes_ref(i.data);
        push(d.images, PreviewImage { offset: i.offset.wrapping_add(base), ..i });
    }
    if !o.font_files.is_null() {
        for &f in glib::ptr_array_items::<c_char>(o.font_files) {
            preview_doc_add_font_file(doc, f);
        }
    }
    for f in items::<PreviewFoldPoint>(o.folds) {
        preview_doc_add_fold(doc, base.wrapping_add(f.start), base.wrapping_add(f.end), f.id, f.folded);
    }
    for p in items::<PreviewPathPoint>(o.paths) {
        preview_doc_add_path(doc, base.wrapping_add(p.start), p.path);
    }
}

// ---------------------------------------------------------------------------
// Folding

#[no_mangle]
pub extern "C" fn preview_fold_new(level: c_int) -> *mut PreviewFold {
    // SAFETY: a zeroed PreviewFold filled in
    unsafe {
        let fold = glib::g_malloc0(std::mem::size_of::<PreviewFold>()).cast::<PreviewFold>();
        (*fold).level = level;
        (*fold).toggled = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), None);
        fold
    }
}

/// # Safety
/// `fold` is NULL or a PreviewFold
#[no_mangle]
pub unsafe extern "C" fn preview_fold_copy(fold: *const PreviewFold) -> *mut PreviewFold {
    if fold.is_null() {
        return null_mut();
    }
    let copy = preview_fold_new((*fold).level);
    let keys = g_hash_table_get_keys_as_ptr_array((*fold).toggled);
    for &id in glib::ptr_array_items::<c_char>(keys) {
        g_hash_table_add((*copy).toggled, glib::g_strdup(id).cast());
    }
    glib::g_ptr_array_unref(keys);
    copy
}

/// # Safety
/// `fold` is NULL or a PreviewFold
#[no_mangle]
pub unsafe extern "C" fn preview_fold_free(fold: *mut PreviewFold) {
    if fold.is_null() {
        return;
    }
    glib::g_hash_table_destroy((*fold).toggled);
    glib::g_free(fold.cast());
}

/// # Safety
/// `fold` is a PreviewFold; `id` a C string
#[no_mangle]
pub unsafe extern "C" fn preview_fold_toggle(fold: *mut PreviewFold, id: *const c_char) {
    if g_hash_table_remove((*fold).toggled, id.cast()) == 0 {
        g_hash_table_add((*fold).toggled, glib::g_strdup(id).cast());
    }
}

/// # Safety
/// `fold` is NULL or a PreviewFold; `id` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_fold_is_folded(fold: *const PreviewFold, id: *const c_char, depth: c_int, level: c_int) -> Gboolean {
    let mut folded = depth > 0 && level != FOLD_AUTO && depth >= level;
    if !fold.is_null() && !id.is_null() && g_hash_table_contains((*fold).toggled, id.cast()) != 0 {
        folded = !folded;
    }
    folded as Gboolean
}

/// # Safety
/// `fold` is NULL or a PreviewFold
#[no_mangle]
pub unsafe extern "C" fn preview_fold_signature(fold: *const PreviewFold) -> *mut c_char {
    if fold.is_null() || ((*fold).level == FOLD_AUTO && glib::g_hash_table_size((*fold).toggled) == 0) {
        return glib::strdup(b"");
    }
    let keys = g_hash_table_get_keys_as_ptr_array((*fold).toggled);
    let mut ids: Vec<&[u8]> = glib::ptr_array_items::<c_char>(keys).iter().map(|&k| CStr::from_ptr(k).to_bytes()).collect();
    ids.sort(); // strcmp()
    let sum = g_checksum_new(G_CHECKSUM_SHA1);
    for id in &ids {
        g_checksum_update(sum, id.as_ptr(), id.len() as isize);
        g_checksum_update(sum, b"\n".as_ptr(), 1);
    }
    glib::g_ptr_array_unref(keys);
    let mut out = format!("{}:", (*fold).level).into_bytes();
    out.extend_from_slice(CStr::from_ptr(g_checksum_get_string(sum)).to_bytes());
    g_checksum_free(sum);
    glib::strdup(&out)
}

/// # Safety
/// `doc` is a document; `id` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_fold(doc: *mut PreviewDoc, start: c_int, end: c_int, id: *const c_char, folded: Gboolean) {
    push((*doc).folds, PreviewFoldPoint { start, end, id: glib::g_strdup(id), folded });
}

/// # Safety
/// `doc` is NULL or a document
#[no_mangle]
pub unsafe extern "C" fn preview_doc_fold_at(doc: *const PreviewDoc, offset: c_int) -> *const PreviewFoldPoint {
    let mut best: *const PreviewFoldPoint = std::ptr::null();
    if doc.is_null() {
        return best;
    }
    for point in items::<PreviewFoldPoint>((*doc).folds) {
        if offset >= point.start && offset <= point.end && (best.is_null() || point.start > (*best).start) {
            best = point;
        }
    }
    best
}

/// # Safety
/// `doc` is NULL or a document; `id` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_fold_find(doc: *const PreviewDoc, id: *const c_char) -> *const PreviewFoldPoint {
    if doc.is_null() || id.is_null() {
        return std::ptr::null();
    }
    let want = cstr(id);
    items::<PreviewFoldPoint>((*doc).folds).iter().find(|p| cstr(p.id) == want).map_or(std::ptr::null(), |p| p as *const PreviewFoldPoint)
}

/// # Safety
/// `doc` is a document; `path` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_path(doc: *mut PreviewDoc, start: c_int, path: *const c_char) {
    push((*doc).paths, PreviewPathPoint { start, path: glib::g_strdup(path) });
}

/// # Safety
/// `doc` is NULL or a document
#[no_mangle]
pub unsafe extern "C" fn preview_doc_path_at(doc: *const PreviewDoc, offset: c_int) -> *const c_char {
    if doc.is_null() {
        return std::ptr::null();
    }
    let paths = items::<PreviewPathPoint>((*doc).paths);
    // Last point with start <= offset
    let (mut lo, mut hi) = (0usize, paths.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if paths[mid].start <= offset {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo > 0 {
        paths[lo - 1].path
    } else {
        std::ptr::null()
    }
}

/// "1,234,567"
fn count(n: u64) -> Vec<u8> {
    let digits = n.to_string().into_bytes();
    let len = digits.len();
    let mut out = Vec::with_capacity(len + len / 3);
    for (i, &d) in digits.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(b',');
        }
        out.push(d);
    }
    out
}

#[no_mangle]
pub extern "C" fn preview_doc_count(n: u64) -> *mut c_char {
    glib::strdup(&count(n))
}

/// # Safety
/// `doc` is NULL or a document
#[no_mangle]
pub unsafe extern "C" fn preview_doc_size(doc: *const PreviewDoc) -> usize {
    if doc.is_null() {
        return 0;
    }
    let d = &*doc;
    let mut bytes = std::mem::size_of::<PreviewDoc>()
        + (*d.text).len
        + (*d.spans).len as usize * std::mem::size_of::<PreviewSpan>()
        + (*d.folds).len as usize * std::mem::size_of::<PreviewFoldPoint>()
        + (*d.paths).len as usize * std::mem::size_of::<PreviewPathPoint>();
    for i in items::<PreviewImage>(d.images) {
        bytes += if i.data.is_null() { 0 } else { g_bytes_get_size(i.data) };
    }
    bytes
}

/// # Safety
/// `text` and `font` are NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn preview_symbol_text(text: *const c_char, font: *const c_char) -> *mut c_char {
    const BULLET: &[u8] = "•".as_bytes();
    if text.is_null() || *text == 0 {
        return glib::strdup(BULLET);
    }
    let mut c = g_utf8_get_char_validated(text, -1);
    if c == u32::MAX || c == u32::MAX - 1 {
        return glib::strdup(BULLET);
    }
    let font_is = |name: &CStr| !font.is_null() && g_ascii_strncasecmp(font, name.as_ptr(), name.to_bytes().len()) == 0;
    let mut symbol = font_is(c"Symbol") || font_is(c"Wingdings");
    if (0xF000..=0xF0FF).contains(&c) {
        c -= 0xF000;
        symbol = true;
    }
    if symbol {
        const SYMBOLS: [(u32, &str); 10] = [(0xB7, "•"), (0xA7, "▪"), (0x6E, "■"), (0x71, "❑"), (0x76, "❖"), (0xD8, "➢"), (0xFC, "✓"), (0xA8, "◆"), (0x6C, "●"), (0x77, "◆")];
        return glib::strdup(SYMBOLS.iter().find(|s| s.0 == c).map_or(BULLET, |s| s.1.as_bytes()));
    }
    if c == u32::from(b'o') && font_is(c"Courier") {
        return glib::strdup("◦".as_bytes());
    }
    glib::g_strdup(text)
}

// ---------------------------------------------------------------------------
// Document colours

#[no_mangle]
pub extern "C" fn preview_color_format(rgb: u32) -> *mut c_char {
    glib::strdup(format!("#{:02x}{:02x}{:02x}", (rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF).as_bytes())
}

/// # Safety
/// `text` is NULL or a C string; `rgb` points to a guint32
#[no_mangle]
pub unsafe extern "C" fn preview_color_parse(text: *const c_char, rgb: *mut u32) -> Gboolean {
    let Some(mut t) = cstr(text) else { return 0 };
    if t.first() == Some(&b'#') {
        t = &t[1..];
    }
    let mut v: u32 = 0;
    for i in 0..6 {
        let Some(d) = t.get(i).and_then(|&c| (c as char).to_digit(16)) else { return 0 };
        v = (v << 4) | d;
    }
    if t.len() != 6 {
        return 0;
    }
    *rgb = v;
    1
}

fn channel_linear(c: u32) -> f64 {
    let v = (c & 0xFF) as f64 / 255.0;
    if v <= 0.03928 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(rgb: u32) -> f64 {
    0.2126 * channel_linear(rgb >> 16) + 0.7152 * channel_linear(rgb >> 8) + 0.0722 * channel_linear(rgb)
}

#[no_mangle]
pub extern "C" fn preview_color_contrast(a: u32, b: u32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    // MAX() and MIN() of C: the second one on ties and NaN
    let hi = if la > lb { la } else { lb };
    let lo = if la < lb { la } else { lb };
    (hi + 0.05) / (lo + 0.05)
}

/// Mix of a and b: t = 0 gives a, t = 1 gives b
fn mix(a: u32, b: u32, t: f64) -> u32 {
    let mut out = 0u32;
    for shift in [16, 8, 0] {
        let ca = ((a >> shift) & 0xFF) as f64;
        let cb = ((b >> shift) & 0xFF) as f64;
        let x = ca + (cb - ca) * t + 0.5;
        // CLAMP(x, 0, 255)
        let x = if x > 255.0 {
            255.0
        } else if x < 0.0 {
            0.0
        } else {
            x
        };
        out |= (x as u32) << shift;
    }
    out
}

const READABLE_CONTRAST: f64 = 4.5;

#[no_mangle]
pub extern "C" fn preview_color_readable(color: u32, background: u32, text: u32) -> u32 {
    if preview_color_contrast(color, background) >= READABLE_CONTRAST {
        return color;
    }
    let (r, g, b) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
    let hi = r.max(g.max(b));
    let lo = r.min(g.min(b));
    if hi - lo < 40 {
        return text; // black on a dark theme, white on a light one
    }
    // Towards white on a dark background, towards black on a light one
    let target = if luminance(background) < 0.4 { 0xFFFFFF } else { 0x000000 };
    for step in 1..=10 {
        let c = mix(color, target, step as f64 / 10.0);
        if preview_color_contrast(c, background) >= READABLE_CONTRAST {
            return c;
        }
    }
    text
}

/// # Safety
/// `doc` is a document; `path` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_font_file(doc: *mut PreviewDoc, path: *const c_char) {
    let d = &mut *doc;
    if d.font_files.is_null() {
        d.font_files = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    }
    glib::g_ptr_array_add(d.font_files, glib::g_strdup(path).cast());
}

/// # Safety
/// `doc` is a document; `data` NULL or a GBytes
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_image(doc: *mut PreviewDoc, data: *mut c_void, max_width: c_int) {
    if data.is_null() {
        return;
    }
    push((*doc).images, PreviewImage { offset: (*doc).n_chars, data: g_bytes_ref(data), max_width, width: 0, height: 0, stride: 0 });
    append_bytes(doc, IMAGE_CHAR);
}

/// # Safety
/// `doc` is a document; `pixels` NULL or a GBytes
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_pixels(doc: *mut PreviewDoc, pixels: *mut c_void, width: c_int, height: c_int, stride: c_int, max_width: c_int) {
    if pixels.is_null() || width <= 0 || height <= 0 || stride < width.wrapping_mul(4) || g_bytes_get_size(pixels) < (stride as usize).wrapping_mul(height as usize) {
        return;
    }
    push((*doc).images, PreviewImage { offset: (*doc).n_chars, data: g_bytes_ref(pixels), max_width, width, height, stride });
    append_bytes(doc, IMAGE_CHAR);
}

// ---------------------------------------------------------------------------
// Summary card

unsafe fn text_of<'a>(doc: *const PreviewDoc) -> &'a [u8] {
    let t = &*(*doc).text;
    if t.len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(t.str.cast(), t.len)
    }
}

unsafe fn ends_with_newline(doc: *const PreviewDoc) -> bool {
    let t = text_of(doc);
    t.is_empty() || t[t.len() - 1] == b'\n'
}

/// # Safety
/// `doc` is a document; `title` and `subtitle` NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn preview_doc_title(doc: *mut PreviewDoc, title: *const c_char, subtitle: *const c_char) {
    if !ends_with_newline(doc) {
        append_bytes(doc, b"\n");
    }
    append_styled(doc, STYLE_TITLE, cstr(title).unwrap_or_default());
    append_bytes(doc, b"\n");
    if let Some(s) = cstr(subtitle).filter(|s| !s.is_empty()) {
        append_styled(doc, STYLE_DIM, s);
        append_bytes(doc, b"\n");
    }
    append_bytes(doc, b"\n");
}

/// # Safety
/// `doc` is a document; `title` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_section(doc: *mut PreviewDoc, title: *const c_char) {
    if !ends_with_newline(doc) {
        append_bytes(doc, b"\n");
    }
    let t = text_of(doc);
    let len = t.len();
    if len > 0 && !(len >= 2 && t[len - 2] == b'\n') {
        append_bytes(doc, b"\n");
    }
    preview_doc_append(doc, STYLE_SECTION, title);
    append_bytes(doc, b"\n");
}

/// # Safety
/// `doc` is a document; `label` and `value` NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn preview_doc_field_styled(doc: *mut PreviewDoc, label: *const c_char, value: *const c_char, value_style: c_int) {
    let Some(value) = cstr(value).filter(|v| !v.is_empty()) else { return };
    let mut padded = cstr(label).unwrap_or_default().to_vec();
    let label_width = (*doc).label_width;
    let width = preview_text_width(label);
    let mut i = width;
    while i < label_width as c_uint {
        padded.push(b' ');
        i += 1;
    }
    padded.push(b' ');
    append_styled(doc, STYLE_DIM, &padded);
    // Continuation lines of a multi-line value line up with the first one
    for (i, line) in value.split(|&c| c == b'\n').enumerate() {
        if i > 0 {
            append_bytes(doc, b"\n");
            let mut j = 0;
            while j <= (*doc).label_width {
                append_bytes(doc, b" ");
                j += 1;
            }
        }
        append_styled(doc, value_style, line);
    }
    append_bytes(doc, b"\n");
}

/// # Safety
/// As preview_doc_field_styled()
#[no_mangle]
pub unsafe extern "C" fn preview_doc_field(doc: *mut PreviewDoc, label: *const c_char, value: *const c_char) {
    preview_doc_field_styled(doc, label, value, STYLE_PLAIN);
}

/// # Safety
/// `doc` is a document; `text` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_item(doc: *mut PreviewDoc, text: *const c_char) {
    append_bytes(doc, b"  ");
    preview_doc_append_len(doc, text, -1);
    append_bytes(doc, b"\n");
}

/// # Safety
/// `doc` is a document; `text` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_doc_note(doc: *mut PreviewDoc, text: *const c_char) {
    if !ends_with_newline(doc) {
        append_bytes(doc, b"\n");
    }
    preview_doc_append(doc, STYLE_DIM, text);
    append_bytes(doc, b"\n");
}

#[path = "preview_doc_table.rs"]
mod table;
pub use table::*;
