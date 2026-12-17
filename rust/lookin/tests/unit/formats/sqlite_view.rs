//! sqlite_view: SQLite database preview.

use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::GError;
use lookin::formats::sqlite_view::{sqlite_view_append, sqlite_view_read_header, SqliteHeader};
use std::ffi::c_void;

pub const SUITE: Suite = Suite { name: "sqlite_view", display: false, cases: &[("header", header), ("tables", tables)], ..Suite::BASE };

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/library.sqlite").unwrap()
}

fn read_header(data: &[u8]) -> Option<SqliteHeader> {
    // SAFETY: zeroes are a valid SqliteHeader (NULL encoding)
    let mut h: SqliteHeader = unsafe { std::mem::zeroed() };
    // SAFETY: data holds len bytes
    (unsafe { sqlite_view_read_header(data.as_ptr(), data.len(), &mut h) } != 0).then_some(h)
}

fn header() {
    let data = fixture();
    let h = read_header(&data).expect("a header");
    assert_eq!(h.page_size, 4096);
    assert_eq!(h.user_version, 7);
    // SAFETY: a static string
    assert_eq!(unsafe { borrowed(h.encoding) }, Some("UTF-8"));
    assert_eq!(h.page_count, data.len() as u64 / 4096);
    assert!(read_header(b"SQLite format 2").is_none());
}

fn tables() {
    let data = fixture();
    let doc = Doc::new();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: a live document, a C string, data holds len bytes
    let ok = unsafe {
        sqlite_view_append(
            doc.ptr(),
            c"tests/fixtures/preview/library.sqlite".as_ptr(),
            data.as_ptr(),
            data.len(),
            &mut error as *mut *mut GError as *mut *mut c_void,
        )
    };
    assert!(ok != 0);
    assert!(error.is_null());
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
    let bad = Doc::new();
    // SAFETY: as above
    assert!(unsafe { sqlite_view_append(bad.ptr(), c"x".as_ptr(), b"nope".as_ptr(), 4, std::ptr::null_mut()) } == 0);
}
