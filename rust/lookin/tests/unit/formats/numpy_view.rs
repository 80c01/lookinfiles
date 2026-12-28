//! numpy_view: NumPy arrays and their archives.

use crate::support::Suite;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::numpy_view::{numpy_archive_append, numpy_header, numpy_view_append};
use lookin::formats::zip_reader::ZipReader;
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "numpy_view",
    display: false,
    cases: &[
        ("header", header),
        ("values", values),
        ("types", types),
        ("dimensions", dimensions),
        ("archive", archive),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

fn npy(descr: &str, fortran: bool, shape: &str, data: &[u8]) -> Vec<u8> {
    let order = if fortran { "True" } else { "False" };
    let mut h = format!("{{'descr': {descr}, 'fortran_order': {order}, 'shape': {shape}, }}");
    while (h.len() + 11) % 64 != 0 {
        h.push(' ');
    }
    h.push('\n');
    [b"\x93NUMPY\x01\0", &(h.len() as u16).to_le_bytes()[..], h.as_bytes(), data].concat()
}

fn shown(data: &[u8]) -> String {
    let mut doc = OwnedDoc::new();
    numpy_view_append(&mut doc.writer(), &mut ByteSource::from_bytes(data)).unwrap();
    String::from_utf8(doc.text().to_vec()).unwrap()
}

/// The lines of the table, their cells joined by one space
fn rows(text: &str) -> Vec<String> {
    text.lines().map(|l| l.replace('│', " ").split_whitespace().collect::<Vec<_>>().join(" ")).collect()
}

fn i16s(v: impl IntoIterator<Item = i16>) -> Vec<u8> {
    v.into_iter().flat_map(i16::to_le_bytes).collect()
}

fn header() {
    let b = npy("'<f8'", false, "(3, 4)", &[]);
    let h = numpy_header(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!((h.descr.as_str(), h.fortran_order, h.shape), ("<f8", false, vec![3, 4]));
    assert_eq!(h.data, b.len() as u64);
    let b = npy("[('x', '<f4'), ('v', '<i4', (2,))]", true, "(5,)", &[]);
    let h = numpy_header(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(h.descr, "[('x', '<f4'), ('v', '<i4', (2,))]");
    assert_eq!((h.fortran_order, h.shape), (true, vec![5]));
}

fn values() {
    let by_rows = shown(&npy("'<i2'", false, "(2, 3)", &i16s(1..=6)));
    assert!(by_rows.contains("int16") && by_rows.contains("2 × 3"));
    assert!(rows(&by_rows).contains(&"0 1 2 3".into()) && rows(&by_rows).contains(&"1 4 5 6".into()), "{by_rows}");
    let by_columns = shown(&npy("'<i2'", true, "(2, 3)", &i16s(1..=6)));
    assert!(rows(&by_columns).contains(&"0 1 3 5".into()), "{by_columns}");
}

fn types() {
    let one = |descr: &str, data: &[u8]| rows(&shown(&npy(descr, false, "(1,)", data)));
    let has = |rows: Vec<String>, line: &str| assert!(rows.contains(&line.to_string()), "{line} in {rows:?}");
    has(one("'>f4'", &0.1f32.to_be_bytes()), "0 0.1");
    has(one("'<f8'", &1.5e300f64.to_le_bytes()), "0 1.5e300");
    has(one("'<f2'", &0xc100u16.to_le_bytes()), "0 -2.5");
    has(one("'|i1'", &[0xff]), "0 -1");
    has(one("'|b1'", &[1]), "0 True");
    has(one("'<c8'", &[1f32.to_le_bytes(), (-2f32).to_le_bytes()].concat()), "0 1-2i");
    has(one("'|S4'", b"ab\0\0"), "0 ab");
    has(one("'<U2'", &[0xe9u32.to_le_bytes(), [0; 4]].concat()), "0 é");
    has(one("'<M8[D]'", &1i64.to_le_bytes()), "0 1970-01-02");
    has(one("'<M8[ms]'", &1_700_000_000_123i64.to_le_bytes()), "0 2023-11-14 22:13:20");
    has(one("'<M8[s]'", &i64::MIN.to_le_bytes()), "0 NaT");
    // Python objects: no values
    assert!(shown(&npy("'|O'", false, "(1,)", b"x")).contains("|O"));
}

fn dimensions() {
    let text = shown(&npy("'<i2'", false, "(2, 2, 2)", &i16s(1..=8)));
    assert!(text.contains("[0]") && rows(&text).contains(&"1 3 4".into()), "{text}");
    let text = shown(&npy("'<i2'", true, "(2, 2, 2)", &i16s(1..=8)));
    assert!(rows(&text).contains(&"0 1 5".into()) && rows(&text).contains(&"1 3 7".into()), "{text}");
    let text = shown(&npy("'<i2'", false, "(200, 30)", &i16s(0..6000)));
    assert!(text.contains("first 100 rows and 20 columns"));
    assert!(shown(&npy("'<i2'", false, "()", &i16s([7]))).contains("single value"));
    assert!(shown(&npy("'<i2'", false, "(0, 3)", &[])).contains("0 × 3"));
    // Sizes no file has
    shown(&npy("'<f8'", true, "(18446744073709551615, 18446744073709551615, 9)", &[0; 8]));
}

/// A ZIP archive of stored files
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let at = out.len() as u32;
        let size = (data.len() as u32).to_le_bytes();
        let common =
            [&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &[0; 4], &size, &size, &(name.len() as u16).to_le_bytes(), &[0, 0]]
                .concat();
        out.extend([b"PK\x03\x04", &common[..], name.as_bytes(), data].concat());
        directory.extend([b"PK\x01\x02\x14\0", &common[..], &[0; 10], &at.to_le_bytes(), name.as_bytes()].concat());
    }
    let n = (files.len() as u16).to_le_bytes();
    let (size, at) = ((directory.len() as u32).to_le_bytes(), (out.len() as u32).to_le_bytes());
    out.extend([&directory[..], b"PK\x05\x06\0\0\0\0", &n, &n, &size, &at, &[0, 0]].concat());
    out
}

fn archive() {
    let bytes =
        zip(&[("a.npy", &npy("'<i2'", false, "(2,)", &i16s([10, 20]))), ("bad.npy", b"xx"), ("note.txt", b"n")]);
    let reader = ZipReader::from_bytes(&glib::Bytes::from(&bytes)).unwrap();
    let mut doc = OwnedDoc::new();
    numpy_archive_append(&mut doc.writer(), &reader).unwrap();
    let text = std::str::from_utf8(doc.text()).unwrap();
    assert!(rows(text).contains(&"1 20".into()) && text.contains("damaged") && !text.contains("note"), "{text}");
    let empty = ZipReader::from_bytes(&glib::Bytes::from(&zip(&[("x", b"")]))).unwrap();
    assert!(numpy_archive_append(&mut OwnedDoc::new().writer(), &empty).is_err());
}

fn damaged() {
    let b = npy("'<i2'", false, "(2, 3)", &i16s(1..=6));
    for len in 0..b.len() {
        let _ = numpy_view_append(&mut OwnedDoc::new().writer(), &mut ByteSource::from_bytes(&b[..len]));
    }
    for at in 0..b.len() {
        for v in [0, b'9', 0xff] {
            let mut bad = b.clone();
            bad[at] = v;
            let _ = numpy_view_append(&mut OwnedDoc::new().writer(), &mut ByteSource::from_bytes(&bad));
        }
    }
}
