//! untrusted_names: the addresses and files opened without asking, the
//! names of the copies

use crate::support::Suite;
use lookin::core::untrusted_names::{address_is_web, local_name, names_server, type_is_shown};

pub const SUITE: Suite =
    Suite { name: "untrusted_names", display: false, cases: &[("opened", opened), ("copies", copies)], ..Suite::BASE };

fn opened() {
    for uri in [&b"https://e.org"[..], b"HTTP://e.org/a", b"mailto:a@e.org"] {
        assert!(address_is_web(uri));
    }
    for uri in [&b"file:///bin/sh"[..], b"smb://host/a", b"ms-msdt:/id", b"http:", b"x https://e.org", b""] {
        assert!(!address_is_web(uri));
    }
    assert!(type_is_shown("image/png") && type_is_shown("application/pdf"));
    assert!(!type_is_shown("application/x-desktop") && !type_is_shown("application/x-msdownload"));
    assert_eq!(names_server(b"//host/share"), cfg!(windows));
    assert!(!names_server(b"/home/a.png"));
}

fn copies() {
    let name = |n: &str| String::from_utf8(local_name(n.as_bytes(), true)).unwrap();
    assert_eq!(name("10:30.log"), "10_30.log");
    assert_eq!(name("nul"), "_nul");
    assert_eq!(name("Com1.txt"), "_Com1.txt");
    assert_eq!(name("console.txt"), "console.txt");
    assert_eq!(name("é.txt"), "é.txt");
    assert_eq!(local_name(b"a:b", false), b"a:b");
}
