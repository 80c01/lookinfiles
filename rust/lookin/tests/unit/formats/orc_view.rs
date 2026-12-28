//! orc_view: an ORC file made by pyarrow (tests/fixtures/preview/trips.orc),
//! runs of integers from the specification of the format.

use crate::support::Suite;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::data_table::DataTable;
use lookin::formats::orc_streams::{Packing, Stream};
use lookin::formats::orc_view::orc_read;
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "orc_view",
    display: false,
    cases: &[("file", file), ("runs", runs), ("damaged", damaged)],
    ..Suite::BASE
};

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/trips.orc").unwrap()
}

fn read(data: &[u8]) -> Result<DataTable, String> {
    orc_read(ByteSource::from_bytes(data), None).map_err(|e| e.message().to_owned())
}

fn file() {
    let t = read(&fixture()).unwrap();
    assert_eq!((t.total, t.rows.len(), &t.problem), (Some(3), 3, &None));
    let expected = [
        ("id", "bigint", ["-1", "2", "NULL"]),
        ("i8", "tinyint", ["-128", "5", "NULL"]),
        ("i16", "smallint", ["300", "-5", "NULL"]),
        ("f32", "float", ["0.1", "2.5", "NULL"]),
        ("f64", "double", ["0.1", "-1e+300", "NULL"]),
        ("ok", "boolean", ["true", "false", "NULL"]),
        ("city", "string", ["Orléans", "", "NULL"]),
        ("bin", "binary", ["0x00ff", "0x6162", "NULL"]),
        ("price", "decimal (2)", ["-12.50", "0.05", "NULL"]),
        ("wide", "decimal (2)", ["-123456789012345678901234567.89", "0.05", "NULL"]),
        ("day", "date", ["2025-06-01", "1969-12-31", "NULL"]),
        ("at", "timestamp", ["2025-06-01 08:00:00.250000000", "1969-12-31 23:59:58.500000000", "NULL"]),
        ("utc", "timestamp (UTC)", ["2025-06-01 08:00:00.250000000", "2015-01-01 00:00:00", "NULL"]),
        ("tags", "array<string>", ["[a, b]", "[]", "NULL"]),
        ("seat", "struct<row: bigint, n: string>", ["{row: 3, n: x}", "{row: null, n: y}", "NULL"]),
        ("map", "map<string, int>", ["{x: 1, y: -2}", "{}", "NULL"]),
    ];
    assert_eq!(t.columns.len(), expected.len());
    for (c, (name, kind, cells)) in expected.into_iter().enumerate() {
        let text = |c: &Option<Vec<u8>>| c.as_ref().map_or("NULL".into(), |c| String::from_utf8(c.clone()).unwrap());
        let found: Vec<String> = t.rows.iter().map(|r| text(&r[c])).collect();
        assert_eq!((t.columns[c].0.as_str(), t.columns[c].1.as_str()), (name, kind));
        assert_eq!(found, cells, "{name}");
    }
}

/// The integers of runs of the second version
fn integers(data: &[u8], n: usize, signed: bool) -> Option<Vec<i64>> {
    let src = RefCell::new(ByteSource::from_bytes(data));
    let packing = Packing { codec: None, block: 1 };
    let mut stream = Stream::new(&src, packing, 0, data.len() as u64)?;
    stream.integers(n, signed, true)
}

/// The examples of the specification
fn runs() {
    assert_eq!(integers(&[0x0a, 0x27, 0x10], 5, false).unwrap(), [10000; 5]);
    let direct = [0x5e, 0x03, 0x5c, 0xa1, 0xab, 0x1e, 0xde, 0xad, 0xbe, 0xef];
    assert_eq!(integers(&direct, 4, false).unwrap(), [23713, 43806, 57005, 48879]);
    let patched = [
        0x8e, 0x13, 0x2b, 0x21, 0x07, 0xd0, 0x1e, 0x00, 0x14, 0x70, 0x28, 0x32, 0x3c, 0x46, 0x50, 0x5a, 0x64, 0x6e,
        0x78, 0x82, 0x8c, 0x96, 0xa0, 0xaa, 0xb4, 0xbe, 0xfc, 0xe8,
    ];
    let expected = [
        2030, 2000, 2020, 1000000, 2040, 2050, 2060, 2070, 2080, 2090, 2100, 2110, 2120, 2130, 2140, 2150, 2160, 2170,
        2180, 2190,
    ];
    assert_eq!(integers(&patched, 20, false).unwrap(), expected);
    let delta = [0xc6, 0x09, 0x02, 0x02, 0x22, 0x42, 0x42, 0x46];
    assert_eq!(integers(&delta, 10, false).unwrap(), [2, 3, 5, 7, 11, 13, 17, 19, 23, 29]);
    assert_eq!(integers(&delta, 11, false), None);
}

fn damaged() {
    assert!(read(b"").is_err() && read(b"ORC").is_err());
    let data = fixture();
    for at in 0..data.len() {
        let mut bad = data.clone();
        bad[at] ^= 0xff;
        let _ = read(&data[at..]);
        let _ = read(&bad);
    }
}
