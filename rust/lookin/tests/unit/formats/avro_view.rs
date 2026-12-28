//! avro_view: Avro files, made by fastavro (tests/fixtures/preview/trips.avro)
//! or here.

use crate::support::Suite;
use lookin::formats::avro_view::avro_read;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::data_table::{data_table_append, DataTable};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "avro_view",
    display: false,
    cases: &[("file", file), ("plain", plain), ("schema", schema), ("damaged", damaged)],
    ..Suite::BASE
};

const FIXTURE: &str = "tests/fixtures/preview/trips.avro";

fn cells(t: &DataTable, row: usize) -> Vec<String> {
    t.rows[row].iter().map(|c| c.as_ref().map_or("NULL".into(), |c| String::from_utf8(c.clone()).unwrap())).collect()
}

fn read(data: &[u8]) -> Result<DataTable, String> {
    avro_read(&mut ByteSource::from_bytes(data), None).map_err(|e| e.message().to_owned())
}

fn file() {
    let t = read(&std::fs::read(FIXTURE).unwrap()).unwrap();
    assert_eq!((t.total, t.rows.len(), &t.problem), (Some(2), 2, &None));
    let row = [
        "-1",
        "Orléans",
        "-12.50",
        "2025-06-01",
        "2025-06-01 08:00:00.250",
        "[a, b]",
        "{x: 1, y: -2}",
        "RAIL",
        "true",
        "0.1",
        "{row: 3, next: {row: 4, next: null}}",
        "0x00ff",
    ];
    assert_eq!(cells(&t, 0), row);
    let row = [
        "1099511627776",
        "NULL",
        "0.05",
        "1969-12-31",
        "1969-12-31 23:59:59",
        "[]",
        "{}",
        "BUS",
        "false",
        "-1e+300",
        "{row: 0, next: null}",
        "0x6162",
    ];
    assert_eq!(cells(&t, 1), row);
    let kinds: Vec<&str> = t.columns.iter().map(|c| c.1.as_str()).collect();
    assert_eq!(kinds[..6], ["long", "string | null", "decimal (2)", "date", "timestamp", "array<string>"]);
    assert_eq!(kinds[6..8], ["map<int>", "enum demo.Mode"]);
    let mut doc = OwnedDoc::new();
    data_table_append(&mut doc.writer(), &t);
    let text = doc.into_inner().text;
    assert!(text.starts_with("2 rows × 12 columns · 1 block · DEFLATE\n"), "{text}");
}

/// A file of one schema, its blocks (records, bytes)
fn avro(schema: &str, blocks: &[(u8, &[u8])]) -> Vec<u8> {
    let long = |n: usize| {
        let mut v = n * 2;
        let mut out = Vec::new();
        while v > 0x7f {
            out.push(v as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
        out
    };
    let mut d = b"Obj\x01\x02\x16avro.schema".to_vec();
    d.extend(long(schema.len()));
    d.extend(schema.as_bytes());
    d.push(0);
    d.extend([7; 16]);
    for (n, data) in blocks {
        d.push(n * 2);
        d.extend(long(data.len()));
        d.extend(*data);
        d.extend([7; 16]);
    }
    d
}

fn plain() {
    // Values that are no record: one column; the rows shown are the first
    let t = read(&avro(r#""int""#, &[(60, &[1; 60]), (60, &[4; 60])])).unwrap();
    assert_eq!((t.total, t.rows.len(), t.columns.len()), (Some(120), 100, 1));
    assert_eq!((cells(&t, 0), cells(&t, 99)), (vec!["-1".to_owned()], vec!["2".to_owned()]));
    // An array of nulls takes no byte: it must end
    let nulls = [&[0xff; 9][..], &[1], &[0]].concat();
    let t = read(&avro(r#"{"type":"array","items":"null"}"#, &[(1, &nulls)])).unwrap();
    assert!(t.rows.is_empty() && t.problem.is_some());
}

fn schema() {
    // A type inside a type, a name of another namespace
    let s = r#"{"type":"record","name":"a.R","fields":[
        {"name":"x","type":{"type":{"type":"int","logicalType":"date"}}},
        {"name":"e","type":{"type":"enum","name":"b.E","symbols":["A"]}},
        {"name":"f","type":"b.E"},{"name":"n","type":["null",{"type":"long","logicalType":"time-micros"}]}]}"#;
    let t = read(&avro(s, &[(1, &[2, 0, 0, 2, 0x80, 0x89, 0x7a])])).unwrap();
    assert_eq!(
        t.columns.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(),
        ["date", "enum b.E", "enum b.E", "time | null"]
    );
    assert_eq!(cells(&t, 0), ["1970-01-02", "A", "A", "00:00:01"]);
    assert!(read(&avro(r#""nothing""#, &[])).is_err());
    let deep = format!("{}\"int\"{}", r#"{"type":"array","items":"#.repeat(200), "}".repeat(200));
    assert!(read(&avro(&deep, &[])).is_err());
}

fn damaged() {
    assert!(read(b"").is_err() && read(b"Obj\x01").is_err());
    let data = std::fs::read(FIXTURE).unwrap();
    let t = read(&data[..data.len() - 5]).unwrap();
    assert!(t.rows.len() == 2 && t.total.is_none() && t.problem.is_some());
    for at in 0..data.len() {
        let mut bad = data.clone();
        bad[at] ^= 0xff;
        let _ = read(&data[..at]);
        let _ = read(&bad);
    }
}
