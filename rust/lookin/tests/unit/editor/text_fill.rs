//! text_fill: paragraphs filled each on its own, with their indentation,
//! comment marks and list bullets

use crate::support::Suite;
use lookin::editor::text_fill::{fill, follow};

pub const SUITE: Suite = Suite {
    name: "text_fill",
    cases: &[("fill", fill_cases), ("words", words_kept), ("follow", followed)],
    ..Suite::BASE
};

fn fill_cases() {
    const CASES: &[(&str, usize, &str)] = &[
        ("aaaa bbbb cccc\ndddd   eeee ffff gggg", 21, "aaaa bbbb cccc dddd\neeee ffff gggg"),
        // paragraphs stay apart, with the empty lines between them
        ("aa\nbb\n\n\ncc\ndd\n", 20, "aa bb\n\n\ncc dd\n"),
        // a word longer than the width, a line of the width exactly
        ("abcdefghijkl b", 5, "abcdefghijkl\nb"),
        ("aaaa bbbb cc", 12, "aaaa bbbb cc"),
        // the indentation of the first line, then of the second
        ("  aa bb cc dd", 8, "  aa bb\n  cc dd"),
        ("    aa bb\ncc dd ee", 9, "    aa bb\ncc dd ee"),
        // comment marks
        ("// aa bb cc\n// dd", 9, "// aa bb\n// cc dd"),
        ("  # aa bb cc", 9, "  # aa bb\n  # cc"),
        ("/// aa\n///\n/// bb\n/// cc", 20, "/// aa\n///\n/// bb cc"),
        ("#include b c", 10, "#include b\nc"), // no comment
        ("> aa\n> bb", 20, "> aa bb"),
        // list items: each its own, the text under the text
        ("- aa bb cc\n- dd\n  ee", 7, "- aa bb\n  cc\n- dd ee"),
        ("10. aa bb", 6, "10. aa\n    bb"),
        ("// - aa bb\n// - cc", 7, "// - aa\n//   bb\n// - cc"),
        ("-1 is a number", 40, "-1 is a number"),
        ("2026 was", 40, "2026 was"),
        ("été déjà\nà", 10, "été déjà à"),
        // two blanks after a sentence stay, also where lines are joined
        ("Aa.  Bb.\nCc  dd", 40, "Aa.  Bb.  Cc dd"),
        ("Aa. Bb.\nCc", 40, "Aa. Bb. Cc"),
        ("Aa.  Bb cc", 7, "Aa.  Bb\ncc"),
        ("", 10, ""),
        ("   ", 10, "   "),
    ];
    for &(text, width, filled) in CASES {
        assert_eq!(fill(text, width), filled, "{text:?} at {width}");
        assert_eq!(fill(filled, width), filled, "{text:?} at {width}, twice");
    }
}

/// Whatever the width, the words are the same
fn words_kept() {
    let text = "One two, three.\nfour five\n\n  - six seven eight\n    nine\n  - ten\n\nlast (one) here\n";
    for width in 1..60 {
        let filled = fill(text, width);
        assert!(filled.split_whitespace().eq(text.split_whitespace()), "{width}: {filled:?}");
        assert_eq!(filled.matches("\n\n").count(), 2);
    }
}

/// "|" stays by its character
fn followed() {
    for (text, width, after) in [
        ("// aa bb c|c dd", 9, "// aa bb\n// c|c dd"),
        ("aa\nbb|\ncc", 20, "aa bb| cc"),
        ("|aa\nbb", 20, "|aa bb"),
        ("aa\nbb  |", 20, "aa bb|"),
        ("- aa b|b", 5, "- aa\n  b|b"),
        ("|", 20, "|"),
    ] {
        let at = text.chars().position(|c| c == '|').unwrap();
        let old = text.replace('|', "");
        let filled = fill(&old, width);
        let mut shown: Vec<char> = filled.chars().collect();
        shown.insert(follow(&old, at, &filled), '|');
        assert_eq!(shown.into_iter().collect::<String>(), after, "{text:?}");
    }
}
