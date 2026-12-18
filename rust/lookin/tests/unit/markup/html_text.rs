//! html_text: entities, attributes, tag stripping.

use crate::support::{cstr, owned, Suite};
use lookin::markup::html_text::*;
use std::ffi::{c_char, CString};
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "html_text",
    display: false,
    cases: &[
        ("entities", entities),
        ("attr", attr),
        ("find_case", find_case),
        ("strip", strip),
        ("code_lang", code_lang),
        ("meta", meta),
    ],
    ..Suite::BASE
};

fn opt(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

/// Decode every entity of s
fn decode(s: &str) -> String {
    let c = cstr(s);
    // SAFETY: a GString filled from a C string, freed into the result
    unsafe {
        let out = glib::ffi::g_string_new(null());
        let mut p = c.as_ptr();
        while *p != 0 {
            if *p == b'&' as c_char {
                html_text_append_entity(out.cast(), &mut p);
            } else {
                glib::ffi::g_string_append_c(out, *p);
                p = p.add(1);
            }
        }
        owned(glib::ffi::g_string_free(out, 0)).unwrap()
    }
}

fn check_decode(input: &str, expected: &str) {
    assert_eq!(decode(input), expected);
}

fn entities() {
    check_decode("a &amp; b &lt;c&gt;", "a & b <c>");
    check_decode("&quot;x&apos;", "\"x'");
    check_decode("&AMP;", "&"); // names ignore case
    check_decode("caf&#233; &#xE9;&#XE9;", "café éé");
    check_decode("wait&hellip; &rarr; &alpha;", "wait… → α");
    check_decode("&Delta;&delta;", "Δδ"); // names are case-sensitive
    check_decode("&Dagger;&dagger; &rArr;&rarr;", "‡† ⇒→");
    check_decode("&unknown; stays", "&unknown; stays");
    check_decode("R&D no semicolon", "R&D no semicolon");
    check_decode("&#0; &#xD800;", "&#0; &#xD800;"); // not a character
    check_decode("&averyveryverylongname;", "&averyveryverylongname;");
}

fn check_attr(tag: Option<&str>, name: &str, expected: Option<&str>) {
    let (t, n) = (tag.map(cstr), cstr(name));
    // SAFETY: NULL or C strings; the value is NULL or g_malloc'd
    let got = unsafe { owned(html_text_attr(opt(&t), n.as_ptr())) };
    assert_eq!(got.as_deref(), expected);
}

fn attr() {
    check_attr(Some("<a href=\"x.html\" title='T'>"), "href", Some("x.html"));
    check_attr(Some("<a href=\"x.html\" title='T'>"), "title", Some("T"));
    check_attr(Some("<img SRC=pic.png width=10>"), "src", Some("pic.png"));
    check_attr(Some("<img src=pic.png/>"), "src", Some("pic.png"));
    check_attr(Some("<input value = \"v\">"), "value", Some("v"));
    check_attr(Some("<a data-href=\"no\" href=\"yes\">"), "href", Some("yes")); // whole name only
    check_attr(Some("<a href=\"x\">"), "title", None);
    check_attr(Some("<br>"), "class", None);
    check_attr(None, "href", None);
}

fn find_case() {
    let s = cstr("abc <TITLE>x</title>");
    let sp = s.as_ptr();
    // SAFETY: C strings; limit NULL or inside s
    unsafe {
        assert!(html_text_find_case(sp, c"<title>".as_ptr(), null()) == sp.add(4));
        assert!(html_text_find_case(sp, c"</TITLE>".as_ptr(), null()) == sp.add(12));
        assert!(html_text_find_case(sp, c"<title>".as_ptr(), sp.add(8)).is_null()); // would end past limit
        assert!(html_text_find_case(sp, c"<body".as_ptr(), null()).is_null());
        assert!(html_text_find_case(null(), c"x".as_ptr(), null()).is_null());
    }
}

fn check_strip(input: Option<&str>, expected: &str) {
    let i = input.map(cstr);
    // SAFETY: NULL or a C string; the result is g_malloc'd
    let got = unsafe { owned(html_text_strip(opt(&i))) };
    assert_eq!(got.as_deref(), Some(expected));
}

fn strip() {
    check_strip(Some("<b>Bold</b> and <i>it&amp;alic</i>"), "Bold and it&alic");
    check_strip(Some("  lots \n\t of   space  "), "lots of space");
    check_strip(Some("<p>a</p><p>b</p>"), "ab");
    check_strip(Some("unclosed <tag"), "unclosed tag");
    check_strip(None, "");
}

fn check_lang(tag: &str, expected: Option<&str>) {
    let t = cstr(tag);
    // SAFETY: a C string; the result is NULL or g_malloc'd
    let got = unsafe { owned(html_text_code_lang(t.as_ptr())) };
    assert_eq!(got.as_deref(), expected);
}

fn code_lang() {
    check_lang("<code class=\"language-python\">", Some("python"));
    check_lang("<code class=\"hljs lang-c extra\">", Some("c"));
    check_lang("<code class=\"plain\">", None);
    check_lang("<code>", None);
}

fn check_meta(html: &str, name: &str, expected: Option<&str>) {
    let (h, n) = (cstr(html), cstr(name));
    // SAFETY: C strings; the result is NULL or g_malloc'd
    let got = unsafe { owned(html_text_meta(h.as_ptr(), n.as_ptr())) };
    assert_eq!(got.as_deref(), expected);
}

fn meta() {
    let html = concat!(
        "<head><META name=\"Author\" content=\"Ada\">",
        "<meta property=\"og:title\" content=\"Hello\"/>",
        "<meta charset=\"utf-8\"></head>"
    );
    check_meta(html, "author", Some("Ada"));
    check_meta(html, "og:title", Some("Hello"));
    check_meta(html, "description", None);
}
