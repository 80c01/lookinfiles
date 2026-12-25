//! parse_error (rust/lookin/src/core/parse_error.rs): the error of the
//! readers of formats.

use crate::support::Suite;
use gtk4::gio::IOErrorEnum;
use lookin::core::parse_error::ParseError;

pub const SUITE: Suite = Suite {
    name: "parse_error",
    display: false,
    cases: &[("message", message), ("bytes_made_valid", bytes_made_valid), ("as_a_glib_error", as_a_glib_error)],
    ..Suite::BASE
};

fn message() {
    let e = ParseError::from("bad header".to_string());
    assert_eq!(e.message(), "bad header");
    assert_eq!(e.to_string(), "bad header");
    assert_eq!(ParseError::default().message(), "");
}

fn bytes_made_valid() {
    assert_eq!(ParseError::from(b"tag \xff".to_vec()).message(), "tag \u{fffd}");
    assert_eq!(ParseError::from(b"tag\0 more".to_vec()).message(), "tag");
}

fn as_a_glib_error() {
    let e = gtk4::glib::Error::from(ParseError::from("bad header".to_string()));
    assert!(e.matches(IOErrorEnum::InvalidData));
    assert_eq!(e.message(), "bad header");
}
