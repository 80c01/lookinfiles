//! tex_symbols: symbols by name and by text (the first of a shared text
//! wins), big operators, functions, accents, negated relations.

use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::markup::tex_symbols::Accent;
use lookin::markup::tex_symbols::Limits;
use lookin::markup::tex_symbols::MathClass;
use lookin::markup::tex_symbols::{
    tex_symbol_accent, tex_symbol_big_op, tex_symbol_find, tex_symbol_find_text, tex_symbol_function,
    tex_symbol_negated, TexSymbol,
};

pub const SUITE: Suite = Suite {
    name: "tex_symbols",
    display: false,
    cases: &[("find", find), ("operators", operators), ("accents", accents)],
    ..Suite::BASE
};

// TexClass (markup/tex_math.rs)
// TexLimits (markup/tex_math.rs)
// TexAccent (markup/tex_math.rs)

fn find_sym(name: &str) -> Option<&'static TexSymbol> {
    tex_symbol_find(name.as_bytes())
}

fn find_text(text: &str) -> Option<&'static TexSymbol> {
    tex_symbol_find_text(text.as_bytes())
}

fn find() {
    let s = find_sym("alpha").expect("alpha");
    assert_eq!(utf8(s.text), Some("α"));
    assert_eq!(s.cls, MathClass::Ord);
    assert!(s.italic);
    let s = find_sym("Gamma").expect("Gamma");
    assert!(!s.italic); // uppercase Greek: upright
    assert_eq!(find_sym("leq").unwrap().cls, MathClass::Rel);
    assert_eq!(find_sym("ldots").unwrap().cls, MathClass::Inner);
    assert_eq!(find_sym("langle").unwrap().cls, MathClass::Open);
    assert!(find_sym("alph").is_none());
    assert!(find_sym("\\alpha").is_none());
    assert!(find_sym("").is_none());
    // "≤" is \leq and \le: the first
    assert_eq!(utf8(find_text("≤").unwrap().name), Some("leq"));
    assert_eq!(utf8(find_text("{").unwrap().name), Some("lbrace"));
    assert!(find_text("<=").is_none());
}

fn big_op(name: &str) -> Option<(&'static str, Limits)> {
    tex_symbol_big_op(name.as_bytes()).map(|(t, l)| (utf8(t).unwrap(), l))
}

fn function(name: &str) -> Option<(&'static str, Limits)> {
    tex_symbol_function(name.as_bytes()).map(|(t, l)| (utf8(t).unwrap(), l))
}

fn operators() {
    assert_eq!(big_op("sum"), Some(("∑", Limits::Display)));
    assert_eq!(big_op("int").map(|o| o.1), Some(Limits::Side));
    assert!(big_op("sin").is_none());
    assert_eq!(function("liminf"), Some(("lim inf", Limits::Display)));
    assert_eq!(function("sin").map(|o| o.1), Some(Limits::Side));
    assert!(function("sum").is_none());
}

fn accent(name: &str) -> Option<(Accent, Option<&'static str>)> {
    tex_symbol_accent(name.as_bytes()).map(|(k, g)| (k, g.map(|g| utf8(g).unwrap())))
}

fn negated(rel: &str) -> Option<&'static str> {
    tex_symbol_negated(rel.as_bytes()).map(|n| utf8(n).unwrap())
}

fn accents() {
    assert_eq!(accent("widehat"), Some((Accent::Wide, Some("ˆ"))));
    assert_eq!(accent("vec"), Some((Accent::Vec, None))); // drawn
    assert!(accent("hats").is_none());
    assert_eq!(negated("="), Some("≠"));
    assert_eq!(negated("≺"), Some("⊀"));
    assert_eq!(negated("≠"), None);
}
