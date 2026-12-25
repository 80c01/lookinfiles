//! selection_ranges: the ranges around a place, smallest first (words,
//! strings, brackets and their contents, statements, lines, blocks).

use crate::support::Suite;
use lookin::code::code_symbol::CodeLang;
use lookin::code::selection_ranges::{selection_ranges_around, selection_ranges_compute, SelectionRange};

pub const SUITE: Suite = Suite {
    name: "selection_ranges",
    display: false,
    cases: &[("brackets", brackets), ("string", string), ("lines", lines), ("around", around)],
    ..Suite::BASE
};

/// The ranges around the '|' of marked (removed), as "text" slices joined by " / "
fn chain(marked: &str) -> String {
    let at = marked.find('|').expect("a '|' in the text");
    let text = format!("{}{}", &marked[..at], &marked[at + 1..]);
    let r = selection_ranges_compute(text.as_bytes(), at, CodeLang::C);
    let out: Vec<&str> = r.iter().map(|s| &text[s.start..s.end]).collect();
    out.join(" / ")
}

fn brackets() {
    let c = chain("f(a, g(b|c, d));");
    assert_eq!(c, "bc / bc, d / (bc, d) / a, g(bc, d) / (a, g(bc, d)) / f(a, g(bc, d));");
}

fn string() {
    let c = chain("  x = call(\"he|llo\", ')');\n");
    assert_eq!(
        c,
        concat!(
            "hello / \"hello\" / \"hello\", ')' / (\"hello\", ')') / ",
            "x = call(\"hello\", ')'); /   x = call(\"hello\", ')');\n"
        )
    );
}

fn lines() {
    let c = chain("int f() {\n    retu|rn 1;\n}\n");
    assert_eq!(c, "return / return 1; / \n    return 1;\n / {\n    return 1;\n} / int f() {\n    return 1;\n}\n");
}

fn around() {
    let text = "f(ab)";
    let r = selection_ranges_compute(text.as_bytes(), 3, CodeLang::C);
    assert_eq!(selection_ranges_around(&r, 3, 3), Some(&SelectionRange { start: 2, end: 4 }));
    assert_eq!(selection_ranges_around(&r, 2, 4), Some(&SelectionRange { start: 1, end: 5 }));
    assert!(selection_ranges_around(&r, 0, 5).is_none());
}
