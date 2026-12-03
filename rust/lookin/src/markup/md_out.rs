//! Output of the rich text parsers (src/markup/md_out.h): the structures
//! stay those of the header, read by md_show.c and the parsers in C

use crate::glib::{self, cstr, g_string_append_len, g_string_free, g_string_new, GArray, GPtrArray, GString, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};

/// Character standing for an object (MD_OUT_OBJECT_CHAR)
const OBJECT_CHAR: &[u8] = "\u{fffc}".as_bytes();

const OBJECT_IMAGE: c_int = 0;
const OBJECT_GLYPH: c_int = 1;
const OBJECT_TABLE: c_int = 2;
const OBJECT_CODE: c_int = 3;
const OBJECT_MATH: c_int = 4;

/// MdObject
#[repr(C)]
pub struct MdObject {
    pub kind: c_int,
    pub offset: c_int,
    pub name: *mut c_char,
    pub text: *mut c_char,
    pub image: *mut c_void,
    pub rows: *mut GPtrArray,
    pub aligns: *mut GPtrArray,
    pub cols: c_uint,
}

/// MdSpan
#[repr(C)]
pub struct MdSpan {
    pub start: c_int,
    pub end: c_int,
    pub tag: *const c_char,
}

/// MdLinkSpan
#[repr(C)]
pub struct MdLinkSpan {
    pub start: c_int,
    pub end: c_int,
    pub url: *mut c_char,
}

/// MdSource
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MdSource {
    pub offset: c_int,
    pub line: c_int,
}

/// MdOut
#[repr(C)]
pub struct MdOut {
    pub text: *mut GString,
    pub n_chars: c_int,
    pub n_lines: c_int,
    pub spans: *mut GArray,
    pub links: *mut GArray,
    pub objects: *mut GArray,
    pub sources: *mut GArray,
}

extern "C" {
    fn g_array_set_clear_func(array: *mut GArray, clear: unsafe extern "C" fn(*mut c_void));
    fn g_array_unref(array: *mut GArray);
    fn g_ptr_array_unref(array: *mut GPtrArray);
    fn g_intern_string(s: *const c_char) -> *const c_char;
    fn g_strdup(s: *const c_char) -> *mut c_char;
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

unsafe extern "C" fn object_clear(data: *mut c_void) {
    let o = &mut *(data as *mut MdObject);
    glib::g_free(o.name.cast());
    glib::g_free(o.text.cast());
    if !o.image.is_null() {
        let image = std::mem::replace(&mut o.image, std::ptr::null_mut());
        g_object_unref(image);
    }
    if !o.rows.is_null() {
        g_ptr_array_unref(o.rows);
    }
    if !o.aligns.is_null() {
        g_ptr_array_unref(o.aligns);
    }
}

unsafe extern "C" fn link_clear(data: *mut c_void) {
    glib::g_free((*(data as *mut MdLinkSpan)).url.cast());
}

fn push<T>(array: *mut GArray, value: T) {
    // SAFETY: array holds elements of type T
    unsafe { glib::g_array_append_vals(array, (&value as *const T).cast(), 1) };
}

/// The elements of a GArray of T
///
/// # Safety
/// `array` is NULL or a GArray of T.
unsafe fn items<'a, T>(array: *const GArray) -> &'a mut [T] {
    if array.is_null() || (*array).len == 0 {
        return &mut [];
    }
    std::slice::from_raw_parts_mut((*array).data.cast(), (*array).len as usize)
}

#[no_mangle]
pub extern "C" fn md_out_new() -> *mut MdOut {
    let size = |n: usize| n as u32;
    // SAFETY: plain GLib allocations, filled before they are returned
    unsafe {
        let out = glib::g_malloc0(std::mem::size_of::<MdOut>()) as *mut MdOut;
        (*out).text = g_string_new(std::ptr::null());
        (*out).spans = glib::g_array_new(0, 0, size(std::mem::size_of::<MdSpan>()));
        (*out).links = glib::g_array_new(0, 0, size(std::mem::size_of::<MdLinkSpan>()));
        g_array_set_clear_func((*out).links, link_clear);
        (*out).objects = glib::g_array_new(0, 1, size(std::mem::size_of::<MdObject>()));
        g_array_set_clear_func((*out).objects, object_clear);
        (*out).sources = glib::g_array_new(0, 0, size(std::mem::size_of::<MdSource>()));
        out
    }
}

/// # Safety
/// `out` is NULL or from md_out_new().
#[no_mangle]
pub unsafe extern "C" fn md_out_free(out: *mut MdOut) {
    if out.is_null() {
        return;
    }
    g_string_free((*out).text, 1);
    g_array_unref((*out).spans);
    g_array_unref((*out).links);
    g_array_unref((*out).objects);
    g_array_unref((*out).sources);
    glib::g_free(out.cast());
}

/// # Safety
/// `out` is from md_out_new().
#[no_mangle]
pub unsafe extern "C" fn md_out_offset(out: *const MdOut) -> c_int {
    (*out).n_chars
}

/// # Safety
/// `out` is from md_out_new().
#[no_mangle]
pub unsafe extern "C" fn md_out_line(out: *const MdOut) -> c_int {
    (*out).n_lines
}

unsafe fn append(out: *mut MdOut, text: &[u8]) {
    g_string_append_len((*out).text, text.as_ptr().cast(), text.len() as isize);
    (*out).n_chars += glib::utf8_strlen(text) as c_int;
    (*out).n_lines += text.iter().filter(|&&c| c == b'\n').count() as c_int;
}

/// # Safety
/// `out` is from md_out_new(); `text` is NULL, a C string (len < 0) or
/// holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn md_out_append(out: *mut MdOut, text: *const c_char, len: isize) {
    if text.is_null() {
        return;
    }
    let bytes = if len < 0 { cstr(text).unwrap_or_default() } else { std::slice::from_raw_parts(text.cast(), len as usize) };
    append(out, bytes);
}

/// # Safety
/// `out` is from md_out_new(); `text` and `tag` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn md_out_append_tagged(out: *mut MdOut, text: *const c_char, tag: *const c_char) {
    let start = (*out).n_chars;
    md_out_append(out, text, -1);
    md_out_tag_from(out, start, tag);
}

/// # Safety
/// `out` is from md_out_new(); `tag` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn md_out_tag_from(out: *mut MdOut, start: c_int, tag: *const c_char) {
    if tag.is_null() || start >= (*out).n_chars {
        return;
    }
    push((*out).spans, MdSpan { start, end: (*out).n_chars, tag: g_intern_string(tag) });
}

/// # Safety
/// `out` is from md_out_new(); `url` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn md_out_link_from(out: *mut MdOut, start: c_int, url: *const c_char) {
    if url.is_null() || start >= (*out).n_chars {
        return;
    }
    push((*out).links, MdLinkSpan { start, end: (*out).n_chars, url: g_strdup(url) });
}

/// Adds an object here, then its character when it takes room in the text
unsafe fn add_object(out: *mut MdOut, object: MdObject, in_text: bool) {
    push((*out).objects, object);
    if in_text {
        append(out, OBJECT_CHAR);
    }
}

fn object(kind: c_int, offset: c_int) -> MdObject {
    MdObject {
        kind,
        offset,
        name: std::ptr::null_mut(),
        text: std::ptr::null_mut(),
        image: std::ptr::null_mut(),
        rows: std::ptr::null_mut(),
        aligns: std::ptr::null_mut(),
        cols: 0,
    }
}

/// # Safety
/// `out` is from md_out_new(); `image` is a GObject.
#[no_mangle]
pub unsafe extern "C" fn md_out_add_image(out: *mut MdOut, image: *mut c_void) {
    add_object(out, MdObject { image: g_object_ref(image), ..object(OBJECT_IMAGE, (*out).n_chars) }, true);
}

/// # Safety
/// `out` is from md_out_new(); `glyph` and `tag` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn md_out_add_glyph(out: *mut MdOut, glyph: *const c_char, tag: *const c_char) {
    let start = (*out).n_chars;
    add_object(out, MdObject { name: g_strdup(glyph), ..object(OBJECT_GLYPH, start) }, true);
    append(out, b" ");
    md_out_tag_from(out, start, tag);
}

/// # Safety
/// `out` is from md_out_new(); rows and aligns are owned by the object.
#[no_mangle]
pub unsafe extern "C" fn md_out_add_table(out: *mut MdOut, rows: *mut GPtrArray, aligns: *mut GPtrArray, cols: c_uint) {
    add_object(out, MdObject { rows, aligns, cols, ..object(OBJECT_TABLE, (*out).n_chars) }, true);
    append(out, b"\n");
}

/// # Safety
/// `out` is from md_out_new(); `tex` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn md_out_add_math(out: *mut MdOut, tex: *const c_char, display: Gboolean) {
    let name = if display != 0 { g_strdup(c"display".as_ptr()) } else { std::ptr::null_mut() };
    add_object(out, MdObject { text: g_strdup(tex), name, ..object(OBJECT_MATH, (*out).n_chars) }, true);
}

/// # Safety
/// `out` is from md_out_new(); `tex` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn md_out_add_display_math(out: *mut MdOut, tex: *const c_char) {
    let text = &*(*out).text;
    if text.len > 0 && *text.str.add(text.len - 1) != b'\n' as c_char {
        append(out, b"\n");
    }
    let start = (*out).n_chars;
    md_out_add_math(out, tex, 1);
    append(out, b"\n");
    md_out_tag_from(out, start, c"md_math_display".as_ptr());
}

/// # Safety
/// `out` is from md_out_new(); `code` and `info` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn md_out_add_code(out: *mut MdOut, start: c_int, code: *const c_char, info: *const c_char) {
    add_object(out, MdObject { name: g_strdup(info), text: g_strdup(code), ..object(OBJECT_CODE, start) }, false);
}

/// # Safety
/// `out` is from md_out_new().
#[no_mangle]
pub unsafe extern "C" fn md_out_mark_source(out: *mut MdOut, line: c_int) {
    if let Some(last) = items::<MdSource>((*out).sources).last() {
        // Same offset: the lines since the last point printed nothing
        if line <= last.line || last.offset == (*out).n_chars {
            return;
        }
    }
    push((*out).sources, MdSource { offset: (*out).n_chars, line });
}

/// The last point whose key is at or before value (the first one if none)
fn last_at_or_before(sources: &[MdSource], key: impl Fn(&MdSource) -> c_int, value: c_int) -> Option<MdSource> {
    let after = sources.partition_point(|s| key(s) <= value);
    sources.get(after.saturating_sub(1)).copied()
}

/// # Safety
/// `sources` is NULL or a GArray of MdSource.
#[no_mangle]
pub unsafe extern "C" fn md_source_offset(sources: *const GArray, line: c_int) -> c_int {
    last_at_or_before(items(sources), |s| s.line, line).map_or(-1, |s| s.offset)
}

/// # Safety
/// `sources` is NULL or a GArray of MdSource.
#[no_mangle]
pub unsafe extern "C" fn md_source_line(sources: *const GArray, offset: c_int) -> c_int {
    last_at_or_before(items(sources), |s| s.offset, offset).map_or(-1, |s| s.line)
}
