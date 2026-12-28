//! arrow_view: an Arrow file made by pyarrow (tests/fixtures/preview/trips.arrow).

use crate::support::Suite;
use lookin::formats::arrow_view::arrow_read;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::data_table::DataTable;

pub const SUITE: Suite = Suite {
    name: "arrow_view",
    display: false,
    cases: &[("file", file), ("damaged", damaged), ("deep", deep)],
    ..Suite::BASE
};

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/trips.arrow").unwrap()
}

fn read(data: &[u8]) -> Result<DataTable, String> {
    arrow_read(&mut ByteSource::from_bytes(data), None).map_err(|e| e.message().to_owned())
}

/// A column: its type, its three cells
fn column(t: &DataTable, name: &str) -> (String, Vec<String>) {
    let c = t.columns.iter().position(|c| c.0 == name).unwrap();
    let text = |c: &Option<Vec<u8>>| c.as_ref().map_or("NULL".into(), |c| String::from_utf8(c.clone()).unwrap());
    (t.columns[c].1.clone(), t.rows.iter().map(|r| text(&r[c])).collect())
}

fn file() {
    let t = read(&fixture()).unwrap();
    assert_eq!((t.total, t.rows.len(), &t.problem), (Some(3), 3, &None));
    assert_eq!(t.keys, [(b"team".to_vec(), b"demo".to_vec())]);
    let expected = [
        ("id", "int64", ["-1", "2", "NULL"]),
        ("u8", "uint8", ["255", "0", "NULL"]),
        ("f32", "float32", ["0.1", "2.5", "NULL"]),
        ("f64", "float64", ["0.1", "-1e+300", "NULL"]),
        ("ok", "bool", ["true", "false", "NULL"]),
        ("city", "string", ["Orléans", "", "NULL"]),
        ("bin", "binary", ["0x00ff", "0x6162", "NULL"]),
        ("fix", "binary (2)", ["0x6162", "0x0102", "NULL"]),
        ("price", "decimal (2)", ["-12.50", "0.05", "NULL"]),
        ("day", "date", ["2025-06-01", "1969-12-31", "NULL"]),
        ("time", "time", ["08:00:00.250000", "00:00:00", "NULL"]),
        ("at", "timestamp (UTC)", ["2025-06-01 08:00:00.250", "1969-12-31 23:59:59", "NULL"]),
        ("dur", "duration", ["5 s", "-3 s", "NULL"]),
        ("tags", "list<string>", ["[a, b]", "[]", "NULL"]),
        ("pair", "list<int32> (2)", ["[1, 2]", "[3, null]", "NULL"]),
        ("seat", "struct<row: int64, n: string>", ["{row: 3, n: x}", "{row: null, n: y}", "NULL"]),
        ("map", "map<string, int32>", ["{x: 1, y: -2}", "{}", "NULL"]),
        ("dict", "dictionary<string>", ["BUS", "RAIL", "NULL"]),
        ("null", "null", ["NULL", "NULL", "NULL"]),
    ];
    for (name, kind, cells) in expected {
        assert_eq!(column(&t, name), (kind.to_owned(), cells.map(str::to_owned).to_vec()), "{name}");
    }
}

/// Lists in lists, each of two that are the next one: 2^60 values
fn deep() {
    let started = std::time::Instant::now();
    let _ = read(&std::fs::read("tests/fixtures/preview/deep.arrows").unwrap());
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

fn damaged() {
    assert!(read(b"").is_err() && read(b"ARROW1\0\0").is_err() && read(b"FEA1....").is_err());
    let data = fixture();
    // Cut in its batch: the schema alone
    let t = read(&data[..data.len() / 2]).unwrap();
    assert!(t.total.is_none() && t.problem.is_some() && t.columns.len() == 19);
    for at in 0..data.len() {
        let mut bad = data.clone();
        bad[at] ^= 0xff;
        let _ = read(&data[..at]);
        let _ = read(&bad);
    }
}
