//! web_address: address bar text to URI.

use crate::support::{cstr, owned, Suite};
use lookin::preview::web_address::{web_address_is_web, web_address_shown, web_address_to_uri};
use std::ffi::{c_char, CString};

pub const SUITE: Suite = Suite {
    name: "web_address",
    display: false,
    cases: &[
        ("uris", uris),
        ("hosts", hosts),
        ("paths", paths),
        ("search", search),
        ("empty", empty),
        ("is_web", is_web),
        ("shown", shown),
    ],
    ..Suite::BASE
};

/// WEB_ADDRESS_SEARCH (src/preview/web_address.h)
const WEB_ADDRESS_SEARCH: &str = "https://duckduckgo.com/?q=";

fn ptr(c: &Option<CString>) -> *const c_char {
    c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

fn to_uri(text: Option<&str>) -> Option<String> {
    let t = text.map(cstr);
    // SAFETY: NULL or a C string; the result is NULL or g_malloc'd
    unsafe { owned(web_address_to_uri(ptr(&t))) }
}

fn check(text: &str, expected: &str) {
    assert_eq!(to_uri(Some(text)).as_deref(), Some(expected));
}

fn uris() {
    check("https://example.org/a?b=1", "https://example.org/a?b=1");
    check("  http://example.org  ", "http://example.org");
    check("about:blank", "about:blank");
    check("file:///tmp/a.html", "file:///tmp/a.html");
    check("ftp://host/file", "ftp://host/file");
}

fn hosts() {
    check("example.org", "https://example.org");
    check("example.org/docs/a.html", "https://example.org/docs/a.html");
    check("sub-domain.example.co.uk:8443/x", "https://sub-domain.example.co.uk:8443/x");
    check("localhost:8080", "http://localhost:8080");
    check("localhost", "http://localhost");
    check("127.0.0.1:3000/app", "http://127.0.0.1:3000/app");
}

fn paths() {
    check("/tmp/a b.html", "file:///tmp/a%20b.html");
    // SAFETY: GLib's home, a path built and turned into a URI, both freed
    let expected = unsafe {
        let home = glib::ffi::g_build_filename(glib::ffi::g_get_home_dir(), c"doc.html".as_ptr(), std::ptr::null::<c_char>());
        let uri = owned(glib::ffi::g_filename_to_uri(home, std::ptr::null(), std::ptr::null_mut()));
        glib::ffi::g_free(home.cast());
        uri.unwrap()
    };
    check("~/doc.html", &expected);
}

fn search() {
    check("gtk webkit", &format!("{WEB_ADDRESS_SEARCH}gtk%20webkit"));
    check("word", &format!("{WEB_ADDRESS_SEARCH}word"));
    check("a.", &format!("{WEB_ADDRESS_SEARCH}a."));
    check("c++ & rust", &format!("{WEB_ADDRESS_SEARCH}c%2B%2B%20%26%20rust"));
    check("localhost:8080 x", &format!("{WEB_ADDRESS_SEARCH}localhost%3A8080%20x"));
}

fn empty() {
    assert_eq!(to_uri(None), None);
    assert_eq!(to_uri(Some("")), None);
    assert_eq!(to_uri(Some("   ")), None);
}

fn web(uri: Option<&str>) -> bool {
    let u = uri.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { web_address_is_web(ptr(&u)) != 0 }
}

fn is_web() {
    assert!(web(Some("https://example.org")));
    assert!(web(Some("HTTP://example.org")));
    assert!(!web(Some("file:///tmp")));
    assert!(!web(Some("mailto:a@b.c")));
    assert!(!web(None));
}

fn show(uri: Option<&str>) -> bool {
    let u = uri.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { web_address_shown(ptr(&u)) != 0 }
}

fn shown() {
    assert!(show(Some("https://example.org")));
    assert!(show(Some("HTTP://example.org")));
    assert!(show(Some("file:///tmp/a.html")));
    assert!(show(Some("about:blank")));
    assert!(show(Some("data:text/html,x")));
    assert!(show(Some("no scheme")));
    assert!(show(None));
    assert!(!show(Some("mailto:a@example.org")));
    assert!(!show(Some("apt:hello")));
}
