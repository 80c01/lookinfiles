//! line_comment: the comment syntax of a file name, comments toggled on
//! lines (at the smallest indentation) and as blocks.

use crate::support::Suite;
use lookin::editor::line_comment::{syntax as name_syntax, toggle_text, LineCommentSyntax};

pub const SUITE: Suite = Suite {
    name: "line_comment",
    display: false,
    cases: &[("syntax", syntax), ("line", line_comments), ("block", block_comments)],
    ..Suite::BASE
};

fn empty() -> LineCommentSyntax {
    LineCommentSyntax::default()
}

/// The syntax of name into s, false (s unchanged) for none
fn syn(name: Option<&str>, s: &mut LineCommentSyntax) -> bool {
    match name.and_then(|n| name_syntax(n.as_bytes())) {
        Some(found) => {
            *s = found;
            true
        }
        None => false,
    }
}

fn text(p: Option<&'static str>) -> Option<&'static str> {
    p
}

fn syntax() {
    let mut s = empty();
    assert!(syn(Some("/w/a.c"), &mut s));
    assert_eq!(text(s.line), Some("//"));
    assert!(syn(Some("Main.JAVA"), &mut s));
    assert_eq!(text(s.line), Some("//"));
    assert!(syn(Some("x.py"), &mut s));
    assert_eq!(text(s.line), Some("#"));
    assert!(syn(Some("/p/Makefile"), &mut s));
    assert_eq!(text(s.line), Some("#"));
    assert!(syn(Some("q.sql"), &mut s));
    assert_eq!(text(s.line), Some("--"));
    assert!(syn(Some("doc.tex"), &mut s));
    assert_eq!(text(s.line), Some("%"));
    assert!(syn(Some(".vimrc"), &mut s));
    assert_eq!(text(s.line), Some("\""));
    assert!(syn(Some("page.html"), &mut s));
    assert!(s.line.is_none());
    assert_eq!(text(s.open), Some("<!--"));
    assert_eq!(text(s.close), Some("-->"));
    assert!(syn(Some("a.css"), &mut s));
    assert_eq!(text(s.open), Some("/*"));
    assert!(!syn(Some("notes.txt"), &mut s));
    assert!(!syn(Some("README"), &mut s));
    assert!(!syn(None, &mut s));
}

fn check(t: &str, s: Option<&LineCommentSyntax>, want: &str) {
    let got = match s {
        Some(s) => toggle_text(t.as_bytes(), s),
        None => t.as_bytes().to_vec(),
    };
    assert_eq!(String::from_utf8(got).ok().as_deref(), Some(want));
}

fn markers(line: Option<&'static str>, open: Option<&'static str>, close: Option<&'static str>) -> LineCommentSyntax {
    LineCommentSyntax { line, open, close }
}

fn line_comments() {
    let c = markers(Some("//"), None, None);
    // At the smallest indentation, blank lines left alone
    check("    int a;\n\n        b();\n    }", Some(&c), "    // int a;\n\n    //     b();\n    // }");
    // All commented: uncommented, with one space
    check("    // int a;\n\n    //     b();\n    // }", Some(&c), "    int a;\n\n        b();\n    }");
    check("//x\n  //  y", Some(&c), "x\n   y");
    // Some commented, some not: all commented
    check("// a\nb", Some(&c), "// // a\n// b");
    check("", Some(&c), "");
    check("   \n\t", Some(&c), "   \n\t");
    let py = markers(Some("#"), None, None);
    check("\tif x:\n\t\tpass", Some(&py), "\t# if x:\n\t# \tpass");
    check("\t# if x:\n\t# \tpass", Some(&py), "\tif x:\n\t\tpass");
}

fn block_comments() {
    let html = markers(None, Some("<!--"), Some("-->"));
    check("  <p>a</p>\n  <br>  ", Some(&html), "  <!-- <p>a</p> -->\n  <!-- <br> -->");
    check("  <!-- <p>a</p> -->\n  <!-- <br> -->", Some(&html), "  <p>a</p>\n  <br>");
    check("<!--x-->", Some(&html), "x");
    let css = markers(None, Some("/*"), Some("*/"));
    check("a { color: red; }", Some(&css), "/* a { color: red; } */");
    check("/* a { color: red; } */", Some(&css), "a { color: red; }");
    // No syntax: unchanged
    let none = markers(None, None, None);
    check("x", Some(&none), "x");
    check("x", None, "x");
}
