//! hdf5_view: an HDF5 file made by h5py (tests/fixtures/preview/waves.h5).

use crate::support::Suite;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::hdf5_view::hdf5_append;
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite =
    Suite { name: "hdf5_view", display: false, cases: &[("tree", tree), ("damaged", damaged)], ..Suite::BASE };

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/waves.h5").unwrap()
}

fn show(data: &[u8]) -> Result<String, String> {
    let mut doc = OwnedDoc::new();
    hdf5_append(&mut doc.writer(), ByteSource::from_bytes(data), None).map_err(|e| e.message().to_owned())?;
    Ok(doc.into_inner().text)
}

/// The cells of the line of an object
fn cells(text: &str, name: &str) -> Vec<String> {
    let line = text.lines().find(|l| l.split('│').next().is_some_and(|c| c.trim() == name));
    line.unwrap_or_else(|| panic!("{name} in {text}")).split('│').skip(1).map(|c| c.trim().to_owned()).collect()
}

fn tree() {
    let t = show(&fixture()).unwrap();
    assert!(t.starts_with("10 datasets · 2 groups\n"), "{t}");
    assert_eq!(cells(&t, "grid"), ["float32", "3 × 4", "", "[0, 0.5, 1, 1.5, 2, 2.5, 3, 3.5, 4, 4.5, 5, 5.5]"]);
    assert_eq!(cells(&t, "packed")[..3], ["int32", "10 × 100", "blocks of 5 × 50 · shuffle · deflate"]);
    assert_eq!(cells(&t, "hard"), ["int64", "a single value", "", "42"]);
    assert_eq!(cells(&t, "scalar")[0], "→ shown above");
    assert_eq!(cells(&t, "name")[3], "hello");
    assert_eq!(cells(&t, "names"), ["string (3)", "2", "", "[ab, cde]"]);
    assert_eq!(cells(&t, "vlen"), ["string", "2", "", "[é, two]"]);
    assert_eq!(cells(&t, "rec"), ["{a: int32, b: float64}", "2", "", "[{a: 1, b: 2.5}, {a: 3, b: 4.5}]"]);
    assert_eq!(cells(&t, "grow")[..3], ["uint16", "0 × 3 (∞ × 3)", "blocks of 4 × 3"]);
    assert_eq!(cells(&t, "empty")[..2], ["float64", "empty"]);
    assert_eq!(cells(&t, "flag"), ["bool", "2", "", "[TRUE, FALSE]"]);
    assert_eq!(cells(&t, "link")[0], "→ /run/first/grid");
    assert_eq!(cells(&t, "ext")[0], "→ other.h5:/x");
    let attributes = t.split("Attributes").nth(1).unwrap();
    for part in ["Demo é", "2025-06-01", "m/s", "[0, 5.5]", "/run/first/grid"] {
        assert!(attributes.contains(part), "{part} in {attributes}");
    }
}

fn damaged() {
    assert!(show(b"").is_err() && show(b"\x89HDF\r\n\x1a\n").is_err());
    let data = fixture();
    // After a block of the user
    let after = [&[b'x'; 512][..], &data].concat();
    assert!(show(&after).unwrap().contains("grid"));
    for at in (0..data.len()).step_by(3) {
        let mut bad = data.clone();
        bad[at] ^= 0xff;
        let _ = show(&data[..at]);
        let _ = show(&bad);
    }
}
