//! The outline of a Jupyter notebook for the tagbar of its tab
//! (src/jupyter/ipynb_outline.h)

use crate::glib::{self, cstr, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void};

const CELL_MARKDOWN: c_int = 1;

extern "C" {
    fn ipynb_doc_n_cells(doc: *const c_void) -> c_uint;
    fn ipynb_doc_cell_type(doc: *const c_void, index: c_uint) -> c_int;
    fn ipynb_doc_cell_source(doc: *const c_void, index: c_uint) -> *mut c_char;
    fn code_outline_entries_new() -> *mut GPtrArray;
    fn code_outline_markdown(text: *const c_char, len: usize) -> *mut GPtrArray;
    fn g_ptr_array_extend_and_steal(array: *mut GPtrArray, other: *mut GPtrArray);
}

/// CodeOutlineEntry (code_outline_tree.h)
#[repr(C)]
struct CodeOutlineEntry {
    name: *mut c_char,
    detail: *mut c_char,
    container: *mut c_char,
    kind: c_int,
    level: c_int,
    declaration: Gboolean,
    line: c_int,
    column: c_int,
}

/// The headings of the Markdown cell at index (a new array)
unsafe fn cell_headings(doc: *const c_void, index: c_uint) -> *mut GPtrArray {
    let source = ipynb_doc_cell_source(doc, index);
    let len = cstr(source).map_or(0, <[u8]>::len);
    let headings = code_outline_markdown(source, len);
    glib::g_free(source.cast());
    headings
}

/// # Safety
/// `doc` is NULL or an IpynbDoc.
#[no_mangle]
pub unsafe extern "C" fn ipynb_outline_headings(doc: *const c_void) -> *mut GPtrArray {
    let out = code_outline_entries_new();
    let n = if doc.is_null() { 0 } else { ipynb_doc_n_cells(doc) };
    for i in 0..n {
        if ipynb_doc_cell_type(doc, i) != CELL_MARKDOWN {
            continue;
        }
        let headings = cell_headings(doc, i);
        for &e in glib::ptr_array_items::<CodeOutlineEntry>(headings) {
            (*e).column = (*e).line;
            (*e).line = i as c_int;
        }
        g_ptr_array_extend_and_steal(out, headings);
    }
    out
}

/// # Safety
/// `a` and `b` are NULL or arrays of CodeOutlineEntry*.
#[no_mangle]
pub unsafe extern "C" fn ipynb_outline_same(a: *const GPtrArray, b: *const GPtrArray) -> Gboolean {
    let (xa, xb) = (glib::ptr_array_items::<CodeOutlineEntry>(a), glib::ptr_array_items::<CodeOutlineEntry>(b));
    (xa.len() == xb.len()
        && xa.iter().zip(xb).all(|(&x, &y)| {
            let (x, y) = (&*x, &*y);
            x.level == y.level && x.line == y.line && x.column == y.column && cstr(x.name) == cstr(y.name)
        })) as Gboolean
}

/// # Safety
/// `doc` is NULL or an IpynbDoc.
#[no_mangle]
pub unsafe extern "C" fn ipynb_outline_cell_level(doc: *const c_void, index: c_uint) -> c_uint {
    if doc.is_null() || ipynb_doc_cell_type(doc, index) != CELL_MARKDOWN {
        return 0;
    }
    let headings = cell_headings(doc, index);
    let level = glib::ptr_array_items::<CodeOutlineEntry>(headings).iter().map(|&e| (*e).level).filter(|&l| l > 0).min().unwrap_or(0);
    glib::g_ptr_array_unref(headings);
    level as c_uint
}

fn section_end(levels: &[c_uint], index: usize) -> usize {
    let n = levels.len();
    if index >= n {
        return n;
    }
    let level = levels[index];
    let mut end = index + 1;
    if level == 0 {
        return end;
    }
    while end < n && (levels[end] == 0 || levels[end] > level) {
        end += 1;
    }
    end
}

unsafe fn slice<'a, T>(p: *const T, n: c_uint) -> &'a [T] {
    if p.is_null() || n == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(p, n as usize)
    }
}

/// # Safety
/// `levels` holds n values.
#[no_mangle]
pub unsafe extern "C" fn ipynb_outline_section_end(levels: *const c_uint, n: c_uint, index: c_uint) -> c_uint {
    section_end(slice(levels, n), index as usize) as c_uint
}

/// # Safety
/// `levels`, `collapsed` and `hidden` hold n values each.
#[no_mangle]
pub unsafe extern "C" fn ipynb_outline_hidden(levels: *const c_uint, collapsed: *const Gboolean, n: c_uint, hidden: *mut Gboolean) {
    let (levels, collapsed) = (slice(levels, n), slice(collapsed, n));
    if n == 0 {
        return;
    }
    let hidden = std::slice::from_raw_parts_mut(hidden, n as usize);
    let mut i = 0;
    while i < levels.len() {
        hidden[i] = 0;
        if levels[i] == 0 || collapsed[i] == 0 {
            i += 1;
            continue;
        }
        let end = section_end(levels, i);
        for h in &mut hidden[i + 1..end] {
            *h = 1;
        }
        i = end;
    }
}
