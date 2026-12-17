//! fold_ranges: the fold style of a file name and the ranges computed for
//! each style (braces, comments, imports, regions, indentation, Markdown,
//! LaTeX), then normalized and queried.

use crate::support::{cstr, Suite};
use lookin::code::fold_ranges::*;
use lookin::glib::{array_from, array_items, g_array_unref, GArray};
use std::ffi::c_int;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "fold_ranges",
    display: false,
    cases: &[
        ("style", style),
        ("braces", braces),
        ("braces_ignored", braces_ignored),
        ("comments_and_imports", comments_and_imports),
        ("regions", regions),
        ("indent", indent),
        ("markdown", markdown),
        ("latex", latex),
        ("normalize", normalize),
    ],
    ..Suite::BASE
};

// FoldStyle, FoldKind (src/code/fold_ranges.h)
const FOLD_STYLE_INDENT: c_int = 0;
const FOLD_STYLE_BRACES: c_int = 1;
const FOLD_STYLE_BRACES_HASH: c_int = 2;
const FOLD_STYLE_MARKDOWN: c_int = 3;
const FOLD_STYLE_LATEX: c_int = 4;
const FOLD_KIND_COMMENT: c_int = 1;
const FOLD_KIND_IMPORTS: c_int = 2;

/// "start-end" of every range, space-separated
fn describe(r: *const GArray) -> String {
    // SAFETY: an array of FoldRange
    let items: &[FoldRange] = unsafe { array_items(r) };
    items.iter().map(|f| format!("{}-{}", f.start, f.end)).collect::<Vec<_>>().join(" ")
}

fn compute(text: &str, style: c_int) -> *mut GArray {
    let t = cstr(text);
    // SAFETY: a C string (len -1)
    unsafe { fold_ranges_compute(t.as_ptr(), -1, style) }
}

fn unref(r: *mut GArray) {
    // SAFETY: an array the case owns
    unsafe { g_array_unref(r) };
}

fn check(text: &str, style: c_int, want: &str) {
    let r = compute(text, style);
    assert_eq!(describe(r), want, "{text:?}");
    unref(r);
}

fn style_for(name: Option<&str>) -> c_int {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { fold_style_for_name(n.as_ref().map_or(null(), |n| n.as_ptr())) }
}

fn style() {
    assert_eq!(style_for(Some("/a/b.c")), FOLD_STYLE_BRACES);
    assert_eq!(style_for(Some("x.rs")), FOLD_STYLE_BRACES);
    assert_eq!(style_for(Some("x.json")), FOLD_STYLE_BRACES);
    assert_eq!(style_for(Some("x.py")), FOLD_STYLE_INDENT);
    assert_eq!(style_for(Some("README.md")), FOLD_STYLE_MARKDOWN);
    assert_eq!(style_for(Some("a.tex")), FOLD_STYLE_LATEX);
    assert_eq!(style_for(Some("a.pl")), FOLD_STYLE_BRACES_HASH);
    assert_eq!(style_for(Some("notes.txt")), FOLD_STYLE_INDENT);
    assert_eq!(style_for(None), FOLD_STYLE_INDENT);
}

fn braces() {
    // The closing line stays shown
    check(
        "int f(void) {\n    if (x) {\n        y();\n    } else {\n        z();\n    }\n}\n",
        FOLD_STYLE_BRACES,
        "0-5 1-2 3-4",
    );
    // Nothing between the lines: nothing to fold
    check("f() {\n}\n", FOLD_STYLE_BRACES, "");
    // A close not at the start of its line is hidden with the block
    check("x = [\n  1,\n  2];\nnext\n", FOLD_STYLE_BRACES, "0-2");
}

fn braces_ignored() {
    // Braces in strings, characters, comments and preprocessor lines
    check("a {\n  s = \"}\";\n  c = '}';\n  // }\n#define X }\n  b;\n}\n", FOLD_STYLE_BRACES, "0-5");
    // A Rust lifetime is not a character
    check("fn f<'a>(x: &'a str) {\n  x;\n  y;\n}\n", FOLD_STYLE_BRACES, "0-2");
    // Unbalanced closes are skipped
    check("}\n{\n a\n b\n}\n", FOLD_STYLE_BRACES, "1-3");
}

fn comments_and_imports() {
    check("/*\n * a\n */\nint x;\n", FOLD_STYLE_BRACES, "0-2");
    check("// a\n// b\n// c\nint x;\n", FOLD_STYLE_BRACES, "0-2");
    check("#include <a.h>\n#include <b.h>\n\n#include \"c.h\"\nint x;\n", FOLD_STYLE_BRACES, "0-3");
    let r = compute("/*\n a\n*/\n", FOLD_STYLE_BRACES);
    // SAFETY: an array of FoldRange
    assert_eq!(unsafe { array_items::<FoldRange>(r) }[0].kind, FOLD_KIND_COMMENT);
    unref(r);
    let r = compute("import a\nimport b\n", FOLD_STYLE_BRACES);
    // SAFETY: an array of FoldRange
    let items: &[FoldRange] = unsafe { array_items(r) };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, FOLD_KIND_IMPORTS);
    unref(r);
    check("# a\n# b\nsub f {\n  1;\n  2;\n}\n", FOLD_STYLE_BRACES_HASH, "0-1 2-4");
}

fn regions() {
    check("// #region setup\nint a;\nint b;\n// #endregion\n", FOLD_STYLE_BRACES, "0-3");
    check("#pragma region X\nint a;\n#pragma endregion\n", FOLD_STYLE_BRACES, "0-2");
}

fn indent() {
    check("def f():\n    if x:\n        y()\n\n    return 1\n\nz = 2\n", FOLD_STYLE_INDENT, "0-4 1-2");
    check("a:\n  b: 1\n  c:\n    - d\n", FOLD_STYLE_INDENT, "0-3 2-3");
    check("one\ntwo\n", FOLD_STYLE_INDENT, "");
    // Tabs count to the next multiple of 8
    check("all:\n\tcc a.c\n\tcc b.c\nclean:\n\trm x\n", FOLD_STYLE_INDENT, "0-2 3-4");
}

fn markdown() {
    check("# A\ntext\n## B\nmore\n\n# C\n```\n# not a heading\n```\n", FOLD_STYLE_MARKDOWN, "0-3 2-3 5-8 6-8");
    check("#hashtag\n#\n", FOLD_STYLE_MARKDOWN, "");
}

fn latex() {
    check(
        concat!(
            "\\section{A}\n",
            "text\n",
            "\\begin{itemize}\n",
            "\\item x\n",
            "\\end{itemize}\n",
            "\\subsection*{B}\n",
            "b\n",
            "\\section{C}\n",
            "c\n",
            "\\end{document}\n"
        ),
        FOLD_STYLE_LATEX,
        "0-6 2-3 5-6 7-8",
    );
}

fn normalize() {
    let input = [
        FoldRange { start: 5, end: 9, kind: 0 },
        FoldRange { start: 1, end: 3, kind: 0 },
        FoldRange { start: 1, end: 8, kind: 0 },
        FoldRange { start: 4, end: 4, kind: 0 },
        FoldRange { start: 6, end: 50, kind: 0 },
    ];
    let r = array_from(&input);
    // SAFETY: an array of FoldRange the case owns
    unsafe {
        fold_ranges_normalize(r, 20);
        assert_eq!(describe(r), "1-8 5-9 6-19");
        assert_eq!(fold_ranges_starting(r, 5), 1);
        assert_eq!(fold_ranges_starting(r, 2), -1);
        assert_eq!(fold_ranges_innermost(r, 7), 2);
        assert_eq!(fold_ranges_innermost(r, 5), 1);
        assert_eq!(fold_ranges_innermost(r, 1), 0);
        assert_eq!(fold_ranges_innermost(r, 0), -1);
        assert_eq!(fold_ranges_innermost(r, 25), -1);
    }
    unref(r);
}
