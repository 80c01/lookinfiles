//! Application fonts by role (theme/fonts.rs)

use crate::glib::{self, cstr, strdup, Gboolean};
use std::sync::Mutex;
use std::ffi::{c_char, c_int, CStr, CString};

/// Fonts.h
pub const FONT_UI: c_int = 0;
pub const FONT_CODE: c_int = 1;

/// FONT_UI, FONT_CODE
pub const FONT_COUNT: usize = 2;

/// Scales of the text of rendered documents (headings, then the others)
pub const FONT_SCALE_H1: f64 = 2.0;
pub const FONT_SCALE_H2: f64 = 1.5;
pub const FONT_SCALE_H3: f64 = 1.25;
pub const FONT_SCALE_H4: f64 = 1.0;
pub const FONT_SCALE_H5: f64 = 0.875;
pub const FONT_SCALE_H6: f64 = 0.85;
/// Title of a preview card
pub const FONT_SCALE_TITLE: f64 = 1.2;
/// Metadata, captions, labels
pub const FONT_SCALE_SMALL: f64 = 0.85;
/// Inline code and code blocks in documents
pub const FONT_SCALE_CODE: f64 = 0.92;
pub const FONTS_MIN_SIZE: c_int = 6;
pub const FONTS_MAX_SIZE: c_int = 72;

const UI: usize = 0;
const CODE: usize = 1;
const COUNT: usize = 2;

const MIN_SIZE: c_int = 6;
const MAX_SIZE: c_int = 72;

const DEFAULTS: [(&CStr, c_int); COUNT] = [
    (c"Segoe UI, Ubuntu, Cantarell, Noto Sans, sans-serif", 13),
    (c"Consolas, DejaVu Sans Mono, Liberation Mono, Menlo, Courier New, monospace", 13),
];

struct State {
    families: [Option<CString>; COUNT], // None: the default
    sizes: [c_int; COUNT],              // 0: the default
    base_code_size: c_int,              // code size of the theme (0: the default)
}

// Global, not per thread: a worker thread may read the fonts too
static STATE: Mutex<State> = Mutex::new(State { families: [None, None], sizes: [0; COUNT], base_code_size: 0 });

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

fn valid_role(role: c_int) -> Option<usize> {
    usize::try_from(role).ok().filter(|&r| r < COUNT)
}

/// The family list of a role, as set or the default
/// The family of a role (FONT_UI...)
pub fn family(role: usize) -> Vec<u8> {
    with_state(|s| s.families[role].as_deref().unwrap_or(DEFAULTS[role].0).to_bytes().to_vec())
}

/// The same as a C string, valid until the next fonts_set() / fonts_reset()
fn family_ptr(role: usize) -> *const c_char {
    with_state(|s| s.families[role].as_deref().unwrap_or(DEFAULTS[role].0).as_ptr())
}

fn size(role: usize) -> c_int {
    let s = with_state(|s| s.sizes[role]);
    if s > 0 {
        s
    } else {
        DEFAULTS[role].1
    }
}

pub extern "C" fn fonts_family(role: c_int) -> *const c_char {
    match valid_role(role) {
        Some(r) => family_ptr(r),
        None => {
            glib::return_if_fail_warning(c"fonts_family", c"valid_role(role)");
            c"sans-serif".as_ptr()
        }
    }
}

/// The families of TeX math, best first
pub const MATH_FAMILY: &std::ffi::CStr =
    c"Latin Modern Roman, CMU Serif, STIX Two Text, Libertinus Serif, Cambria, DejaVu Serif, Noto Serif, Liberation Serif, Times New Roman, serif";

pub extern "C" fn fonts_math_family() -> *const c_char {
    MATH_FAMILY.as_ptr()
}

pub extern "C" fn fonts_size(role: c_int) -> c_int {
    match valid_role(role) {
        Some(r) => size(r),
        None => {
            glib::return_if_fail_warning(c"fonts_size", c"valid_role(role)");
            13
        }
    }
}

/// None empty, nothing that could break CSS or markup
pub fn valid_family(family: &[u8]) -> bool {
    !family.is_empty()
        && family.split(|&c| c == b',').all(|name| {
            let name = glib::strip(name);
            !name.is_empty() && name.iter().all(|&c| c.is_ascii_alphanumeric() || b" -_".contains(&c))
        })
}

/// # Safety
/// `family` is NULL or a C string.
pub unsafe extern "C" fn fonts_valid_family(family: *const c_char) -> Gboolean {
    cstr(family).is_some_and(valid_family) as Gboolean
}

/// # Safety
/// `family` is NULL or a C string.
pub unsafe extern "C" fn fonts_set(role: c_int, family: *const c_char, size_px: c_int) -> Gboolean {
    let Some(r) = valid_role(role) else {
        glib::return_if_fail_warning(c"fonts_set", c"valid_role(role)");
        return 0;
    };
    let family = cstr(family);
    if family.is_some_and(|f| !valid_family(f)) || (size_px != 0 && !(MIN_SIZE..=MAX_SIZE).contains(&size_px)) {
        return 0;
    }
    with_state(|s| {
        if let Some(f) = family {
            s.families[r] = Some(CString::new(f).unwrap_or_default());
        }
        if size_px != 0 {
            s.sizes[r] = size_px;
        }
    });
    1
}

pub extern "C" fn fonts_reset() {
    with_state(|s| {
        s.families = [None, None];
        s.sizes = [0; COUNT];
    });
}

pub extern "C" fn fonts_mark_base() {
    let code = size(CODE);
    with_state(|s| s.base_code_size = code);
}

pub extern "C" fn fonts_zoom_percent() -> c_int {
    let base = with_state(|s| s.base_code_size);
    let base = if base > 0 { base } else { DEFAULTS[CODE].1 };
    (size(CODE) * 100 + base / 2) / base
}

fn is_generic(name: &[u8]) -> bool {
    [&b"sans-serif"[..], b"serif", b"monospace", b"cursive", b"fantasy", b"system-ui"].iter().any(|g| name.eq_ignore_ascii_case(g))
}

/// The family list for CSS: "'Segoe UI', 'Ubuntu', ..., sans-serif"
pub fn css_family(role: usize) -> Vec<u8> {
    let family = family(role);
    let mut css = Vec::new();
    if family.is_empty() {
        return css;
    }
    for name in family.split(|&c| c == b',').map(glib::strip) {
        if !css.is_empty() {
            css.extend_from_slice(b", ");
        }
        if is_generic(name) {
            css.extend_from_slice(name);
        } else {
            css.push(b'\'');
            css.extend_from_slice(name);
            css.push(b'\'');
        }
    }
    css
}

pub extern "C" fn fonts_css_family(role: c_int) -> *mut c_char {
    // fonts_family() of an invalid role warns and gives "sans-serif"
    match valid_role(role) {
        Some(r) => strdup(&css_family(r)),
        None => {
            fonts_family(role);
            strdup(b"sans-serif")
        }
    }
}

/// The value of a token, None if unknown
fn token_value(name: &[u8]) -> Option<Vec<u8>> {
    let ui = size(UI);
    let px = |n: c_int| format!("{n}px").into_bytes();
    Some(match name {
        b"font_ui" => css_family(UI),
        b"font_code" => css_family(CODE),
        b"size_small" => px((ui - 2).max(6)),
        b"size_bar" => px((ui - 1).max(6)),
        b"size_normal" => px(ui),
        b"size_title" => px((ui * 6 + 2) / 5),
        b"size_code" => px(size(CODE)),
        _ => return None,
    })
}

/// Copy of css with the @font_... and @size_... tokens replaced
pub fn expand(css: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(css.len());
    let mut p = 0;
    while p < css.len() {
        if css[p] == b'@' {
            let end = p + 1 + css[p + 1..].iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_').count();
            if let Some(v) = token_value(&css[p + 1..end]) {
                out.extend_from_slice(&v);
                p = end;
                continue;
            }
        }
        out.push(css[p]);
        p += 1;
    }
    out
}

/// # Safety
/// `css` is NULL or a C string.
pub unsafe extern "C" fn fonts_expand(css: *const c_char) -> *mut c_char {
    match cstr(css) {
        Some(c) => strdup(&expand(c)),
        None => {
            glib::return_if_fail_warning(c"fonts_expand", c"css != NULL");
            std::ptr::null_mut()
        }
    }
}
