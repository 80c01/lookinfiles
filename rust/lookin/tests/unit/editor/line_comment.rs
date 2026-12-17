//! line_comment: the comment syntax of a file name, comments toggled on
//! lines (at the smallest indentation) and as blocks.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::editor::line_comment::{line_comment_syntax, line_comment_toggle, LineCommentSyntax};
use std::ffi::{c_char, CStr};
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "line_comment",
    display: false,
    cases: &[("syntax", syntax), ("line", line_comments), ("block", block_comments)],
    ..Suite::BASE
};

fn empty() -> LineCommentSyntax {
    LineCommentSyntax { line: null(), open: null(), close: null() }
}

fn syn(name: Option<&str>, s: &mut LineCommentSyntax) -> bool {
    let n = name.map(cstr);
    // SAFETY: name is NULL or a C string; s is valid
    unsafe { line_comment_syntax(n.as_ref().map_or(null(), |n| n.as_ptr()), s) != 0 }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: the syntax strings are static
    unsafe { borrowed(p) }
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
    assert!(s.line.is_null());
    assert_eq!(text(s.open), Some("<!--"));
    assert_eq!(text(s.close), Some("-->"));
    assert!(syn(Some("a.css"), &mut s));
    assert_eq!(text(s.open), Some("/*"));
    assert!(!syn(Some("notes.txt"), &mut s));
    assert!(!syn(Some("README"), &mut s));
    assert!(!syn(None, &mut s));
}

fn check(t: &str, s: Option<&LineCommentSyntax>, want: &str) {
    let t = cstr(t);
    // SAFETY: a C string, the syntax NULL or valid; the result handed over
    let got = unsafe { owned(line_comment_toggle(t.as_ptr(), s.map_or(null(), |s| s as *const _))) };
    assert_eq!(got.as_deref(), Some(want));
}

fn markers(line: Option<&'static CStr>, open: Option<&'static CStr>, close: Option<&'static CStr>) -> LineCommentSyntax {
    let p = |c: Option<&'static CStr>| c.map_or(null(), |c| c.as_ptr());
    LineCommentSyntax { line: p(line), open: p(open), close: p(close) }
}

fn line_comments() {
    let c = markers(Some(c"//"), None, None);
    // At the smallest indentation, blank lines left alone
    check("    int a;\n\n        b();\n    }", Some(&c), "    // int a;\n\n    //     b();\n    // }");
    // All commented: uncommented, with one space
    check("    // int a;\n\n    //     b();\n    // }", Some(&c), "    int a;\n\n        b();\n    }");
    check("//x\n  //  y", Some(&c), "x\n   y");
    // Some commented, some not: all commented
    check("// a\nb", Some(&c), "// // a\n// b");
    check("", Some(&c), "");
    check("   \n\t", Some(&c), "   \n\t");
    let py = markers(Some(c"#"), None, None);
    check("\tif x:\n\t\tpass", Some(&py), "\t# if x:\n\t# \tpass");
    check("\t# if x:\n\t# \tpass", Some(&py), "\tif x:\n\t\tpass");
}

fn block_comments() {
    let html = markers(None, Some(c"<!--"), Some(c"-->"));
    check("  <p>a</p>\n  <br>  ", Some(&html), "  <!-- <p>a</p> -->\n  <!-- <br> -->");
    check("  <!-- <p>a</p> -->\n  <!-- <br> -->", Some(&html), "  <p>a</p>\n  <br>");
    check("<!--x-->", Some(&html), "x");
    let css = markers(None, Some(c"/*"), Some(c"*/"));
    check("a { color: red; }", Some(&css), "/* a { color: red; } */");
    check("/* a { color: red; } */", Some(&css), "a { color: red; }");
    // No syntax: unchanged
    let none = markers(None, None, None);
    check("x", Some(&none), "x");
    check("x", None, "x");
}
