//! sqlite_view: SQLite database preview.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use lookin::formats::sqlite_view::{sqlite_view_append, sqlite_view_read_header};

pub const SUITE: Suite = Suite { name: "sqlite_view", display: false, cases: &[("header", header), ("tables", tables), ("real_text", real_text)], ..Suite::BASE };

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
        // REAL values as SQLite writes them
        for price in ["9.99", "7.5", "12.0"] {
            assert!(out.contains(price), "{price}");
        }
        assert!(out.contains("<blob 7 bytes>"));
        assert!(out.contains("NULL"));
        // loans has no rows
        assert!(out.contains("loans\nCREATE TABLE loans"));
    }
    let mut bad = Doc::new();
    let error = sqlite_view_append(&mut bad.writer(), b"x", b"nope").unwrap_err();
    assert_eq!(error.message(), "not an SQLite database");
}

/// REAL values as SQLite writes them ("%!.15g")
fn real_text() {
    #[cfg(have_sqlite)]
    {
        use lookin::formats::sqlite_view::sqlite_real_text as t;
        for (v, want) in [(0.1, "0.1"), (1.0, "1.0"), (1e20, "1.0e+20"), (1.0 / 3.0, "0.333333333333333"),
                          (123456789012345678.0, "1.23456789012346e+17"), (1e-7, "1.0e-07"), (-2.5e300, "-2.5e+300"),
                          (f64::INFINITY, "Inf"), (f64::NEG_INFINITY, "-Inf"), (0.30000000000000004, "0.3")] {
            assert_eq!(std::str::from_utf8(&t(v)).unwrap(), want);
        }
    }
}
