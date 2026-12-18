//! vim_regex: Vim patterns on GRegex (the text objects of vim_motion, in
//! the same C test, are the case /vim_motion/textobjects of the vim_motion
//! suite: the C path kept).

use crate::support::{cstr, owned, Suite};
use glib::ffi::{g_match_info_free, g_regex_match, g_regex_unref, GMatchInfo, GRegex};
use gtk4::ffi::{
    gtk_text_buffer_get_start_iter, gtk_text_buffer_new, gtk_text_buffer_set_text, gtk_text_iter_get_offset, GtkTextBuffer,
    GtkTextIter,
};
use lookin::vim::vim_regex::{vim_regex_compile, vim_regex_count, vim_regex_expand, vim_regex_search, vim_regex_translate};
use std::ptr::null_mut;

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
    let v = cstr(vim);
    let mut caseless = 0;
    // SAFETY: a C string; the result handed over
    let got = unsafe { owned(vim_regex_translate(v.as_ptr(), &mut caseless)) };
    assert_eq!(got.as_deref(), Some(pcre));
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
    let mut caseless = 0;
    let p = cstr("\\cfoo");
    // SAFETY: a C string; the result handed over
    let _t = unsafe { owned(vim_regex_translate(p.as_ptr(), &mut caseless)) };
    assert!(caseless != 0);
}

fn compile(pattern: &str, ignorecase: bool, smartcase: bool) -> *mut GRegex {
    let p = cstr(pattern);
    // SAFETY: a C string; no error wanted
    let re = unsafe { vim_regex_compile(p.as_ptr(), ignorecase.into(), smartcase.into(), null_mut()) };
    assert!(!re.is_null());
    re
}

/// g_regex_match() of re on subject, then re unreferenced
fn matches_then_unref(re: *mut GRegex, subject: &str) -> bool {
    let s = cstr(subject);
    // SAFETY: a live regex, freed here; a C string
    unsafe {
        let ok = g_regex_match(re, s.as_ptr(), 0, null_mut()) != 0;
        g_regex_unref(re);
        ok
    }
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
    let (s, r) = (cstr(subject), cstr(rep));
    let mut mi: *mut GMatchInfo = null_mut();
    // SAFETY: a live regex and match, freed here; C strings
    unsafe {
        assert!(g_regex_match(re, s.as_ptr(), 0, &mut mi) != 0);
        let out = owned(vim_regex_expand(r.as_ptr(), mi.cast()));
        g_match_info_free(mi);
        g_regex_unref(re);
        out
    }
}

fn expand_case() {
    assert_eq!(expand("\\(a\\)\\(b\\)", "ab", "\\2\\1&").as_deref(), Some("baab"));
    assert_eq!(expand("foo", "foo", "\\U&\\E!").as_deref(), Some("FOO!"));
    assert_eq!(expand("foo", "foo", "\\u&").as_deref(), Some("Foo"));
    assert_eq!(expand("x", "x", "a\\rb\\&").as_deref(), Some("a\nb&"));
}

fn search_buffer() {
    // SAFETY: a buffer, regex and iterators of ours, freed at the end; the
    // C passes the same iterator as from and match start
    unsafe {
        let buf: *mut GtkTextBuffer = gtk_text_buffer_new(null_mut());
        let text = cstr("é foo\nbar foo");
        gtk_text_buffer_set_text(buf, text.as_ptr(), -1);
        let re = compile("foo", false, false);
        let mut from: GtkTextIter = std::mem::zeroed();
        let mut ms: GtkTextIter = std::mem::zeroed();
        let mut me: GtkTextIter = std::mem::zeroed();
        gtk_text_buffer_get_start_iter(buf, &mut from);
        let mut wrapped = 1;
        assert!(vim_regex_search(buf.cast(), re.cast(), &from, 1, 1, &mut wrapped, &mut ms, &mut me) != 0);
        assert_eq!(gtk_text_iter_get_offset(&ms), 2);
        assert_eq!(gtk_text_iter_get_offset(&me), 5);
        assert!(wrapped == 0);
        from = ms;
        assert!(vim_regex_search(buf.cast(), re.cast(), &from, 1, 1, &mut wrapped, &mut ms, &mut me) != 0);
        assert_eq!(gtk_text_iter_get_offset(&ms), 10);
        from = ms;
        assert!(vim_regex_search(buf.cast(), re.cast(), &from, 1, 1, &mut wrapped, &mut ms, &mut me) != 0);
        assert!(wrapped != 0);
        assert_eq!(gtk_text_iter_get_offset(&ms), 2);
        let pms: *mut GtkTextIter = &mut ms;
        assert!(vim_regex_search(buf.cast(), re.cast(), pms, 0, 0, &mut wrapped, pms, &mut me) == 0);
        let mut index = 0;
        assert_eq!(vim_regex_count(buf.cast(), re.cast(), &ms, &mut index), 2);
        assert_eq!(index, 1);
        g_regex_unref(re);
        glib::gobject_ffi::g_object_unref(buf.cast());
    }
}
