//! vim_regex: Vim patterns on GRegex (the text objects of vim_motion, in
//! the same C test, are the case /vim_motion/textobjects of the vim_motion
//! suite: the C path kept).

use crate::support::Suite;
use glib::translate::from_glib_full;
use glib::{Regex, RegexMatchFlags};
use gtk4::prelude::*;
use lookin::vim::vim_regex::{compile as vim_compile, count, expand as vim_expand, search, translate as vim_translate};
use lookin::vim::vim_text::{iter_at_offset, It};

pub const SUITE: Suite = Suite {
    name: "vim_regex",
    display: false,
    cases: &[
        ("translate", translate),
        ("compile_case", compile_case),
        ("expand", expand_case),
        ("search_buffer", search_buffer),
    ],
    ..Suite::BASE
};

fn check_translate(vim: &str, pcre: &str) {
    let mut caseless = None;
    let got = vim_translate(vim.as_bytes(), &mut caseless);
    assert_eq!(String::from_utf8(got).ok().as_deref(), Some(pcre));
}
fn translate() {
    check_translate("foo", "foo");
    check_translate("a.c", "a.c");
    check_translate("a\\.c", "a\\.c");
    check_translate("(x)", "\\(x\\)");
    check_translate("\\(x\\)", "(x)");
    check_translate("a\\|b", "a|b");
    check_translate("a|b", "a\\|b");
    check_translate("a\\+", "a+");
    check_translate("a+", "a\\+");
    check_translate("a\\=", "a?");
    check_translate("a\\{2,3}", "a{2,3}");
    check_translate("a\\{-}", "a*?");
    check_translate("a\\{,3}", "a{0,3}");
    check_translate("\\<foo\\>", "\\b(?=\\w)foo\\b(?<=\\w)");
    check_translate("\\vfoo(bar)+", "foo(bar)+");
    check_translate("\\v<x>", "\\b(?=\\w)x\\b(?<=\\w)");
    check_translate("\\Va.b*", "a\\.b\\*");
    check_translate("\\d\\+", "\\d+");
    check_translate("[abc]x", "[abc]x");
    check_translate("[^\\]]", "[^\\]]");
    check_translate("foo\\zsbar", "foo\\Kbar");
    check_translate("foo\\zebar", "foo(?=bar)");
    check_translate("\\%(a\\|b\\)", "(?:a|b)");
    check_translate("a/b", "a\\/b");
    check_translate("\\a\\u", "[A-Za-z][A-Z]");
    let mut caseless = None;
    let _t = vim_translate(b"\\cfoo", &mut caseless);
    assert_eq!(caseless, Some(true));
}

fn compile(pattern: &str, ignorecase: bool, smartcase: bool) -> Regex {
    vim_compile(pattern.as_bytes(), ignorecase, smartcase).expect("a regex")
}

/// g_regex_match() of re on subject
fn matches_then_unref(re: Regex, subject: &str) -> bool {
    re.match_(glib::GString::from(subject).as_gstr(), RegexMatchFlags::DEFAULT).is_ok_and(|mi| mi.matches())
}

fn compile_case() {
    assert!(matches_then_unref(compile("foo", true, true), "FOO"));
    assert!(!matches_then_unref(compile("Foo", true, true), "FOO"));
    assert!(!matches_then_unref(compile("\\CFoo", true, false), "FOO"));
    // \S is not an uppercase letter of the pattern: smartcase stays caseless
    assert!(matches_then_unref(compile("\\Sfoo", true, true), "xFOO"));
    assert!(matches_then_unref(compile("^b", false, false), "a\nb"));
}

fn expand(pattern: &str, subject: &str, rep: &str) -> Option<String> {
    let re = compile(pattern, false, false);
    let subject = glib::GString::from(subject);
    let mi = re.match_(subject.as_gstr(), RegexMatchFlags::DEFAULT).expect("a match");
    assert!(mi.matches());
    String::from_utf8(vim_expand(rep.as_bytes(), &mi)).ok()
}

fn expand_case() {
    assert_eq!(expand("\\(a\\)\\(b\\)", "ab", "\\2\\1&").as_deref(), Some("baab"));
    assert_eq!(expand("foo", "foo", "\\U&\\E!").as_deref(), Some("FOO!"));
    assert_eq!(expand("foo", "foo", "\\u&").as_deref(), Some("Foo"));
    assert_eq!(expand("x", "x", "a\\rb\\&").as_deref(), Some("a\nb&"));
}

fn search_buffer() {
    // SAFETY: a new buffer, owned by the value
    let buf: gtk4::TextBuffer = unsafe { from_glib_full(gtk4::ffi::gtk_text_buffer_new(std::ptr::null_mut())) };
    buf.set_text("é foo\nbar foo");
    let re = compile("foo", false, false);
    let from = iter_at_offset(&buf, 0);
    let mut wrapped = true;
    let (ms, me) = search(&buf, &re, &from, true, true, &mut wrapped).expect("found");
    assert_eq!(ms.off(), 2);
    assert_eq!(me.off(), 5);
    assert!(!wrapped);
    let (ms, _) = search(&buf, &re, &ms, true, true, &mut wrapped).expect("found");
    assert_eq!(ms.off(), 10);
    let (ms, _) = search(&buf, &re, &ms, true, true, &mut wrapped).expect("found");
    assert!(wrapped);
    assert_eq!(ms.off(), 2);
    let from: It = ms;
    assert!(search(&buf, &re, &from, false, false, &mut wrapped).is_none());
    assert_eq!(count(&buf, &re, Some(&ms)), (2, 1));
}
