//! Application fonts by role (theme/fonts.rs)

#![forbid(unsafe_code)]

use crate::glib;
use std::ffi::c_int;
use std::sync::Mutex;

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

const DEFAULTS: [(&str, c_int); COUNT] = [
    ("Segoe UI, Ubuntu, Cantarell, Noto Sans, sans-serif", 13),
    ("Consolas, DejaVu Sans Mono, Liberation Mono, Menlo, Courier New, monospace", 13),
];

struct State {
    families: [Option<String>; COUNT], // None: the default
    sizes: [c_int; COUNT],             // 0: the default
    base_code_size: c_int,             // code size of the theme (0: the default)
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
fn family(role: usize) -> String {
    with_state(|s| s.families[role].clone().unwrap_or_else(|| DEFAULTS[role].0.to_owned()))
}

fn size(role: usize) -> c_int {
    let s = with_state(|s| s.sizes[role]);
    if s > 0 {
        s
    } else {
        DEFAULTS[role].1
    }
}

/// The family list of a role (FONT_UI...): "Segoe UI, Ubuntu, ..., sans-serif"
pub fn fonts_family(role: c_int) -> String {
    match valid_role(role) {
        Some(r) => family(r),
        None => {
            glib::return_if_fail_warning(c"fonts_family", c"valid_role(role)");
            "sans-serif".to_owned()
        }
    }
}

/// The families of TeX math, best first
pub const MATH_FAMILY: &str =
    "Latin Modern Roman, CMU Serif, STIX Two Text, Libertinus Serif, Cambria, DejaVu Serif, Noto Serif, Liberation Serif, Times New Roman, serif";

/// MATH_FAMILY
pub fn fonts_math_family() -> &'static str {
    MATH_FAMILY
}

/// The size of a role in pixels
pub fn fonts_size(role: c_int) -> c_int {
    match valid_role(role) {
        Some(r) => size(r),
        None => {
            glib::return_if_fail_warning(c"fonts_size", c"valid_role(role)");
            13
        }
    }
}

/// A family list to accept: not empty, nothing that could break CSS or
/// markup (names of letters, digits, spaces, '-' and '_')
pub fn fonts_valid_family(family: &[u8]) -> bool {
    !family.is_empty()
        && family.split(|&c| c == b',').all(|name| {
            let name = glib::strip(name);
            !name.is_empty() && name.iter().all(|&c| c.is_ascii_alphanumeric() || b" -_".contains(&c))
        })
}

/// Set the family list (None: keep it) and the size (0: keep it) of a
/// role; false, changing nothing, when one is invalid
pub fn fonts_set(role: c_int, family: Option<&[u8]>, size_px: c_int) -> bool {
    let Some(r) = valid_role(role) else {
        glib::return_if_fail_warning(c"fonts_set", c"valid_role(role)");
        return false;
    };
    if family.is_some_and(|f| !fonts_valid_family(f)) || (size_px != 0 && !(MIN_SIZE..=MAX_SIZE).contains(&size_px)) {
        return false;
    }
    with_state(|s| {
        if let Some(f) = family {
            // ASCII: checked above
            s.families[r] = Some(String::from_utf8_lossy(f).into_owned());
        }
        if size_px != 0 {
            s.sizes[r] = size_px;
        }
    });
    true
}

/// The default families and sizes
pub fn fonts_reset() {
    with_state(|s| {
        s.families = [None, None];
        s.sizes = [0; COUNT];
    });
}

/// The current code size is the theme's (100 % of the zoom)
pub fn fonts_mark_base() {
    let code = size(CODE);
    with_state(|s| s.base_code_size = code);
}

/// The code size in percent of the theme's
pub fn fonts_zoom_percent() -> c_int {
    let base = with_state(|s| s.base_code_size);
    let base = if base > 0 { base } else { DEFAULTS[CODE].1 };
    (size(CODE) * 100 + base / 2) / base
}

fn is_generic(name: &str) -> bool {
    ["sans-serif", "serif", "monospace", "cursive", "fantasy", "system-ui"].iter().any(|g| name.eq_ignore_ascii_case(g))
}

/// The family list for CSS: "'Segoe UI', 'Ubuntu', ..., sans-serif"
fn css_family(role: usize) -> String {
    let family = family(role);
    let mut css = String::new();
    if family.is_empty() {
        return css;
    }
    for name in family.split(',').map(str::trim) {
        if !css.is_empty() {
            css.push_str(", ");
        }
        if is_generic(name) {
            css.push_str(name);
        } else {
            css.push('\'');
            css.push_str(name);
            css.push('\'');
        }
    }
    css
}

/// The family list of a role for CSS: "'Segoe UI', 'Ubuntu', ..., sans-serif"
pub fn fonts_css_family(role: c_int) -> String {
    // fonts_family() of an invalid role warns and gives "sans-serif"
    match valid_role(role) {
        Some(r) => css_family(r),
        None => fonts_family(role),
    }
}

/// The value of a token, None if unknown
fn token_value(name: &[u8]) -> Option<String> {
    let ui = size(UI);
    let px = |n: c_int| format!("{n}px");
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
pub fn fonts_expand(css: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(css.len());
    let mut p = 0;
    while p < css.len() {
        if css[p] == b'@' {
            let end = p + 1 + css[p + 1..].iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_').count();
            if let Some(v) = token_value(&css[p + 1..end]) {
                out.extend_from_slice(v.as_bytes());
                p = end;
                continue;
            }
        }
        out.push(css[p]);
        p += 1;
    }
    out
}
