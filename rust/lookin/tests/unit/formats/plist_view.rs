//! plist_view: binary property lists.

use crate::support::Suite;
use lookin::formats::plist_view::plist_view_append;
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "plist_view",
    display: false,
    cases: &[("tree", tree), ("cycle", cycle), ("same_text", same_text), ("damaged", damaged)],
    ..Suite::BASE
};

/// A list of the objects, the first at the top
fn plist(objects: &[&[u8]]) -> Vec<u8> {
    let mut b = b"bplist00".to_vec();
    let mut offsets = Vec::new();
    for o in objects {
        offsets.extend((b.len() as u32).to_be_bytes());
        b.extend(*o);
    }
    let table = b.len() as u64;
    b.extend(offsets);
    b.extend([0, 0, 0, 0, 0, 0, 4, 1]);
    b.extend((objects.len() as u64).to_be_bytes());
    b.extend(0u64.to_be_bytes());
    b.extend(table.to_be_bytes());
    b
}

fn sample() -> Vec<u8> {
    let date = [&[0x33][..], &86400f64.to_be_bytes()].concat();
    let real = [&[0x23][..], &1.5f64.to_be_bytes()].concat();
    let negative = [&[0x13][..], &(-7i64).to_be_bytes()].concat();
    plist(&[
        &[0xd3, 1, 2, 3, 4, 5, 6],
        b"\x54Name",
        b"\x54List",
        b"\x54When",
        &[0x62, 0x00, 0xc9, 0x00, 0x74],
        &[0xa5, 7, 8, 9, 10, 11],
        &date,
        &[0x10, 200],
        &negative,
        &real,
        &[0x09],
        &[0x43, 1, 2, 3],
    ])
}

fn text_of(data: &[u8]) -> Option<String> {
    let mut doc = OwnedDoc::new();
    plist_view_append(&mut doc.writer(), data, None).ok()?;
    Some(String::from_utf8(doc.text().to_vec()).unwrap())
}

fn tree() {
    let mut doc = OwnedDoc::new();
    plist_view_append(&mut doc.writer(), &sample(), None).unwrap();
    let doc = doc.into_inner();
    let text = &doc.text;
    for part in ["3 keys", "Name", "Ét", "2001-01-02 00:00:00 UTC", "200", "-7", "1.5", "true", "3 bytes"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!(!doc.folds.is_empty());
    // A list whose top is a single value, one with a long string
    assert!(text_of(&plist(&[b"\x52hi"])).unwrap().contains("hi"));
    let long = [&[0x5f, 0x10, 20][..], &[b'x'; 20]].concat();
    assert!(text_of(&plist(&[&long])).unwrap().contains(&"x".repeat(20)));
}

/// An array that holds itself ends
fn cycle() {
    assert!(text_of(&plist(&[&[0xa1, 0]])).is_some());
    assert!(text_of(&plist(&[&[0xa3, 0, 0, 0]])).is_some());
}

/// Thousands of values that are the same long text: only some are shown
fn same_text() {
    let mut long = vec![0x5f, 0x12];
    long.extend(100_000u32.to_be_bytes());
    long.resize(100_006, b'a');
    let mut array = vec![0xaf, 0x11];
    array.extend(20_000u16.to_be_bytes());
    array.resize(20_004, 1);
    let text = text_of(&plist(&[&array, &long])).unwrap();
    assert!(text.contains("aaaa") && text.len() < 40 << 20, "{}", text.len());
}

fn damaged() {
    let b = sample();
    assert!(text_of(b"").is_none());
    assert!(text_of(b"bplist00").is_none());
    for at in 0..b.len() {
        for v in [0, 0x7f, 0xff] {
            let mut bad = b.clone();
            bad[at] = v;
            let _ = text_of(&bad);
        }
        let _ = text_of(&b[at..]);
        let _ = text_of(&b[..at]);
    }
}
