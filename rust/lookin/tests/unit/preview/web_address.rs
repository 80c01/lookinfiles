//! web_address: address bar text to URI.

use crate::support::Suite;
use lookin::preview::web_address::{web_address_is_web, web_address_shown, web_address_to_uri};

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

fn to_uri(text: &str) -> Option<String> {
    web_address_to_uri(text.as_bytes()).map(|u| String::from_utf8(u).unwrap())
}

fn check(text: &str, expected: &str) {
    assert_eq!(to_uri(text).as_deref(), Some(expected));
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
    let expected = glib::filename_to_uri(glib::home_dir().join("doc.html"), None).unwrap();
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
    assert_eq!(to_uri(""), None);
    assert_eq!(to_uri("   "), None);
}

fn web(uri: &str) -> bool {
    web_address_is_web(uri.as_bytes())
}

fn is_web() {
    assert!(web("https://example.org"));
    assert!(web("HTTP://example.org"));
    assert!(!web("file:///tmp"));
    assert!(!web("mailto:a@b.c"));
}

fn show(uri: &str) -> bool {
    web_address_shown(uri.as_bytes())
}

fn shown() {
    assert!(show("https://example.org"));
    assert!(show("HTTP://example.org"));
    assert!(show("file:///tmp/a.html"));
    assert!(show("about:blank"));
    assert!(show("data:text/html,x"));
    assert!(show("no scheme"));
    assert!(!show("mailto:a@example.org"));
    assert!(!show("apt:hello"));
}
