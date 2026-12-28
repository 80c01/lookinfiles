//! sqlite_view: SQLite database preview.

use crate::support::preview_doc::Doc;
#[cfg(have_sqlite)]
use crate::support::tmp_dir;
use crate::support::Suite;
use lookin::formats::sqlite_view::{sqlite_view_append, sqlite_view_read_header};
#[cfg(have_sqlite)]
use lookin::preview::preview_doc::TableView;

pub const SUITE: Suite = Suite {
    name: "sqlite_view",
    display: false,
    cases: &[
        ("header", header),
        ("tables", tables),
        ("view", view),
        ("damaged_name", damaged_name),
        ("slow", slow),
        ("huge_value", huge_value),
        ("wal_not_read", wal_not_read),
        ("real_text", real_text),
    ],
    ..Suite::BASE
};

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/library.sqlite").unwrap()
}

fn header() {
    let data = fixture();
    let h = sqlite_view_read_header(&data).expect("a header");
    assert_eq!(h.page_size, 4096);
    assert_eq!(h.user_version, 7);
    assert_eq!(h.encoding, "UTF-8");
    assert_eq!(h.page_count, data.len() as u64 / 4096);
    assert!(sqlite_view_read_header(b"SQLite format 2").is_none());
}

fn tables() {
    let data = fixture();
    let mut doc = Doc::new();
    let result = sqlite_view_append(&mut doc.writer(), b"tests/fixtures/preview/library.sqlite", &data, None, None);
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
        assert_eq!((doc.get().sheets.len(), doc.get().sheet), (3, None)); // the view too
    }
    let mut bad = Doc::new();
    let error = sqlite_view_append(&mut bad.writer(), b"x", b"nope", None, None).unwrap_err();
    assert_eq!(error.message(), "not an SQLite database");
}

#[cfg(have_sqlite)]
fn shown(path: &str, view: &TableView) -> Doc {
    let head = std::fs::read(path).unwrap();
    let mut doc = Doc::new();
    sqlite_view_append(&mut doc.writer(), path.as_bytes(), &head, Some(view), None).unwrap();
    doc
}

/// Sorted and filtered, all the tables or one
fn view() {
    #[cfg(have_sqlite)]
    {
        let library = |view: &TableView| shown("tests/fixtures/preview/library.sqlite", view);
        let titles = |doc: &Doc| {
            let text = doc.text().to_string();
            let mut found: Vec<(usize, &str)> = ["Dune", "Neuromancer", "The Martian", "Hyperion"]
                .into_iter()
                .filter_map(|t| Some((text.find(t)?, t)))
                .collect();
            found.sort();
            found.into_iter().map(|f| f.1).collect::<Vec<_>>()
        };
        // By price: a NULL is last, whatever the direction
        let mut v = TableView { sheet: Some(0), ..TableView::default() };
        v.cycle(0, 4);
        let doc = library(&v);
        assert_eq!(titles(&doc), ["Neuromancer", "Dune", "The Martian", "Hyperion"]);
        assert!(doc.text().contains("▲ price") && !doc.text().contains("loans"));
        // The columns are where the headers are
        let price = &doc.get().columns[4];
        assert_eq!((price.name.as_slice(), price.sheet, price.column), (&b"price"[..], 0, 4));
        let header: String =
            doc.text().chars().skip(price.start as usize).take((price.end - price.start) as usize).collect();
        assert_eq!(header.trim(), "▲ price");
        v.cycle(0, 4);
        assert_eq!(titles(&library(&v)), ["The Martian", "Dune", "Neuromancer", "Hyperion"]);
        // All of them: only those with a row found, no list of tables
        let found = library(&TableView { filter: "martian".to_string(), ..TableView::default() });
        assert_eq!(found.text().matches("1 row matches the filter.").count(), 2); // books, recent
        assert!(!found.text().contains("CREATE TABLE loans") && !found.text().contains("Dune"));
        let none = library(&TableView { filter: "nowhere".to_string(), ..TableView::default() });
        assert_eq!(none.text().matches("0 rows match the filter.").count(), 1);
        assert_eq!(none.get().sheets.len(), 3);
        // An empty table alone
        let loans = library(&TableView { sheet: Some(1), ..TableView::default() });
        assert!(loans.text().contains("(empty)") && loans.get().columns.is_empty());
    }
}

/// A damaged file whose column has a name that is not UTF-8 is shown
fn damaged_name() {
    #[cfg(have_sqlite)]
    {
        let mut data = fixture();
        let at = data.windows(13).position(|w| w == b"title, author" || w == b"author TEXT, ").expect("the schema");
        let at = at + data[at..].windows(6).position(|w| w == b"author").unwrap();
        data[at + 4] = 0xff;
        let path = tmp_dir("sqlite_XXXXXX").join("damaged.sqlite");
        std::fs::write(&path, &data).unwrap();
        let doc = shown(path.to_str().unwrap(), &TableView::default());
        assert!(doc.text().contains("auth\u{fffd}r"), "{}", doc.text());
        assert!(doc.text().contains("Neuromancer"));
    }
}

/// Rows without an end: those read before the time is up, and a word on it
fn slow() {
    #[cfg(have_sqlite)]
    {
        let path = tmp_dir("sqlite_XXXXXX").join("slow.sqlite");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE t(a); INSERT INTO t VALUES (1);
                          CREATE VIEW v AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n WHERE i < 3;").unwrap();
        drop(db);
        let doc = shown(path.to_str().unwrap(), &TableView::default());
        assert!(doc.text().contains("Stopped after 2 rows"), "{}", doc.text());
        assert!(!doc.text().contains("neither sorted"));
    }
}

/// A view that asks for values of nearly 1 GB: an error, not the memory
fn huge_value() {
    #[cfg(have_sqlite)]
    {
        let path = tmp_dir("sqlite_XXXXXX").join("huge.sqlite");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE t(a); INSERT INTO t VALUES ('kept');
             CREATE VIEW v AS SELECT zeroblob(900000000) || 'x' AS big;",
        )
        .unwrap();
        drop(db);
        let doc = shown(path.to_str().unwrap(), &TableView::default());
        assert!(doc.text().contains("kept") && doc.text().contains("memory"), "{}", doc.text());
    }
}

/// The write-ahead log beside a database is not read: a crafted one can make
/// SQLite before 3.54 show memory of the process (RUSTSEC-2026-0459,
/// rust/deny.toml)
fn wal_not_read() {
    #[cfg(have_sqlite)]
    {
        let path = tmp_dir("sqlite_XXXXXX").join("log.sqlite");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
             CREATE TABLE t(a); INSERT INTO t VALUES ('in the file');
             PRAGMA wal_checkpoint(TRUNCATE); INSERT INTO t VALUES ('in the log');",
        )
        .unwrap();
        assert!(std::fs::metadata(path.with_extension("sqlite-wal")).unwrap().len() > 0);
        let doc = shown(path.to_str().unwrap(), &TableView::default());
        assert!(doc.text().contains("in the file"), "{}", doc.text());
        assert!(!doc.text().contains("in the log"), "{}", doc.text());
        drop(db);
    }
}

/// REAL values as SQLite writes them ("%!.15g")
fn real_text() {
    #[cfg(have_sqlite)]
    {
        use lookin::formats::sqlite_view::sqlite_real_text as t;
        for (v, want) in [
            (0.1, "0.1"),
            (1.0, "1.0"),
            (1e20, "1.0e+20"),
            (1.0 / 3.0, "0.333333333333333"),
            (123456789012345678.0, "1.23456789012346e+17"),
            (1e-7, "1.0e-07"),
            (-2.5e300, "-2.5e+300"),
            (f64::INFINITY, "Inf"),
            (f64::NEG_INFINITY, "-Inf"),
            (0.30000000000000004, "0.3"),
        ] {
            assert_eq!(std::str::from_utf8(&t(v)).unwrap(), want);
        }
    }
}
