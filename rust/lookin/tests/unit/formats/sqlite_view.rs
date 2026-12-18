//! sqlite_view: SQLite database preview.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use lookin::formats::sqlite_view::{sqlite_view_append, sqlite_view_read_header};

pub const SUITE: Suite = Suite { name: "sqlite_view", display: false, cases: &[("header", header), ("tables", tables)], ..Suite::BASE };

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/library.sqlite").unwrap()
}

fn header() {
    let data = fixture();
    let h = sqlite_view_read_header(&data).expect("a header");
    assert_eq!(h.page_size, 4096);
    assert_eq!(h.user_version, 7);
    assert_eq!(h.encoding, c"UTF-8");
    assert_eq!(h.page_count, data.len() as u64 / 4096);
    assert!(sqlite_view_read_header(b"SQLite format 2").is_none());
}

fn tables() {
    let data = fixture();
    let mut doc = Doc::new();
    let result = sqlite_view_append(&mut doc.writer(), b"tests/fixtures/preview/library.sqlite", &data);
    assert!(result.is_ok(), "{result:?}");
    let out = doc.text();
    assert!(out.contains("User version   7"));
    #[cfg(have_sqlite)]
    {
        assert!(out.contains("books  │ table │    4 │ id, title, author, year, price, cover"));
        assert!(out.contains("recent │ view  │"));
        assert!(out.contains("CREATE TABLE books"));
        assert!(out.contains("Neuromancer"));
        assert!(out.contains("<blob 7 bytes>"));
        assert!(out.contains("NULL"));
        // loans has no rows
        assert!(out.contains("loans\nCREATE TABLE loans"));
    }
    let mut bad = Doc::new();
    let error = sqlite_view_append(&mut bad.writer(), b"x", b"nope").unwrap_err();
    assert_eq!(error.message(), "not an SQLite database");
}
