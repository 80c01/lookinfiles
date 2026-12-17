//! tex_symbols: symbols by name and by text (the first of a shared text
//! wins), big operators, functions, accents, negated relations.

use crate::support::{borrowed, cstr, Suite};
use lookin::markup::tex_symbols::{
    tex_symbol_accent, tex_symbol_big_op, tex_symbol_find, tex_symbol_find_text, tex_symbol_function, tex_symbol_negated,
};
use std::ffi::{c_char, c_int};

pub const SUITE: Suite = Suite {
    name: "tex_symbols",
    display: false,
    cases: &[("find", find), ("operators", operators), ("accents", accents)],
    ..Suite::BASE
};

// TexClass (src/markup/tex_math.h)
const TEX_ORD: c_int = 0;
const TEX_REL: c_int = 3;
const TEX_OPEN: c_int = 4;
const TEX_INNER: c_int = 7;
// TexLimits (src/markup/tex_math.h)
const TEX_LIMITS_SIDE: c_int = 0;
const TEX_LIMITS_DISPLAY: c_int = 1;
const TEX_LIMITS_ALWAYS: c_int = 2;
// TexAccent (src/markup/tex_math.h)
const TEX_ACCENT_WIDE: c_int = 1;
const TEX_ACCENT_VEC: c_int = 4;
const TEX_ACCENT_UNDERBRACE: c_int = 8;

/// TexSymbol as src/markup/tex_symbols.h declares it (the Rust keeps its
/// fields to the crate)
#[repr(C)]
struct TexSymbol {
    name: *const c_char,
    text: *const c_char,
    cls: c_int,
    italic: c_int,
}

fn find_sym(name: &str) -> Option<&'static TexSymbol> {
    let n = cstr(name);
    // SAFETY: a C string; the result is NULL or a static TexSymbol of the
    // header's layout
    unsafe { (tex_symbol_find(n.as_ptr()) as *const TexSymbol).as_ref() }
}

fn find_text(text: &str) -> Option<&'static TexSymbol> {
    let t = cstr(text);
    // SAFETY: as find_sym()
    unsafe { (tex_symbol_find_text(t.as_ptr()) as *const TexSymbol).as_ref() }
}

fn str_of(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a static string of the table
    unsafe { borrowed(p) }
}

fn find() {
    let s = find_sym("alpha").expect("alpha");
    assert_eq!(str_of(s.text), Some("α"));
    assert_eq!(s.cls, TEX_ORD);
    assert!(s.italic != 0);
    let s = find_sym("Gamma").expect("Gamma");
    assert!(s.italic == 0); // uppercase Greek: upright
    assert_eq!(find_sym("leq").unwrap().cls, TEX_REL);
    assert_eq!(find_sym("ldots").unwrap().cls, TEX_INNER);
    assert_eq!(find_sym("langle").unwrap().cls, TEX_OPEN);
    assert!(find_sym("alph").is_none());
    assert!(find_sym("\\alpha").is_none());
    assert!(find_sym("").is_none());
    // "≤" is \leq and \le: the first
    assert_eq!(str_of(find_text("≤").unwrap().name), Some("leq"));
    assert_eq!(str_of(find_text("{").unwrap().name), Some("lbrace"));
    assert!(find_text("<=").is_none());
}

fn big_op(name: &str, text: &mut *const c_char, limits: &mut c_int) -> bool {
    let n = cstr(name);
    // SAFETY: a C string and two out pointers
    unsafe { tex_symbol_big_op(n.as_ptr(), text, limits) != 0 }
}

fn function(name: &str, text: &mut *const c_char, limits: &mut c_int) -> bool {
    let n = cstr(name);
    // SAFETY: a C string and two out pointers
    unsafe { tex_symbol_function(n.as_ptr(), text, limits) != 0 }
}

fn operators() {
    let mut text: *const c_char = std::ptr::null();
    let mut limits = TEX_LIMITS_ALWAYS;
    assert!(big_op("sum", &mut text, &mut limits));
    assert_eq!(str_of(text), Some("∑"));
    assert_eq!(limits, TEX_LIMITS_DISPLAY);
    assert!(big_op("int", &mut text, &mut limits));
    assert_eq!(limits, TEX_LIMITS_SIDE);
    assert!(!big_op("sin", &mut text, &mut limits));
    assert!(function("liminf", &mut text, &mut limits));
    assert_eq!(str_of(text), Some("lim inf"));
    assert_eq!(limits, TEX_LIMITS_DISPLAY);
    assert!(function("sin", &mut text, &mut limits));
    assert_eq!(limits, TEX_LIMITS_SIDE);
    assert!(!function("sum", &mut text, &mut limits));
}

fn accent(name: &str, kind: &mut c_int, glyph: &mut *const c_char) -> bool {
    let n = cstr(name);
    // SAFETY: a C string and two out pointers
    unsafe { tex_symbol_accent(n.as_ptr(), kind, glyph) != 0 }
}

fn negated(rel: &str) -> Option<&'static str> {
    let r = cstr(rel);
    // SAFETY: a C string; the result is NULL or static
    str_of(unsafe { tex_symbol_negated(r.as_ptr()) })
}

fn accents() {
    let mut kind = TEX_ACCENT_UNDERBRACE;
    let mut glyph: *const c_char = c"".as_ptr();
    assert!(accent("widehat", &mut kind, &mut glyph));
    assert_eq!(kind, TEX_ACCENT_WIDE);
    assert_eq!(str_of(glyph), Some("ˆ"));
    assert!(accent("vec", &mut kind, &mut glyph));
    assert_eq!(kind, TEX_ACCENT_VEC);
    assert!(glyph.is_null()); // drawn
    assert!(!accent("hats", &mut kind, &mut glyph));
    assert_eq!(negated("="), Some("≠"));
    assert_eq!(negated("≺"), Some("⊀"));
    assert_eq!(negated("≠"), None);
}
