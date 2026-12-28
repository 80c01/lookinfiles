//! shortcut_info: Windows shortcuts.

use crate::support::Suite;
use lookin::formats::shortcut_info::{shortcut_info_append, shortcut_info_parse};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "shortcut_info",
    display: false,
    cases: &[("local", local), ("network", network), ("damaged", damaged)],
    ..Suite::BASE
};

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn header(flags: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x4c];
    b[..8].copy_from_slice(b"\x4c\0\0\0\x01\x14\x02\0");
    b[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
    // 2023-11-14 22:13:20 UTC
    b[0x2c..0x34].copy_from_slice(&((1_700_000_000u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
    b[0x34..0x38].copy_from_slice(&1234u32.to_le_bytes());
    b[0x3c..0x40].copy_from_slice(&3u32.to_le_bytes());
    b
}

fn string(s: &str) -> Vec<u8> {
    let units: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [&((units.len() / 2) as u16).to_le_bytes()[..], &units].concat()
}

/// An item list, a path on a disk, a description and arguments
fn build() -> Vec<u8> {
    let mut b = header(0b1010_0111);
    b.extend([3, 0, 9, 9, 9]);
    let path = b"C:\\Caf\xe9\\app.exe\0";
    b.extend(words(&[0x1c + path.len() as u32, 0x1c, 1, 0, 0x1c, 0, 0]));
    b.extend(path);
    b.extend(string("Héron"));
    b.extend(string("--open \"x y\""));
    b
}

fn local() {
    let b = build();
    let i = shortcut_info_parse(&b).unwrap();
    assert_eq!(i.target.as_deref(), Some("C:\\Café\\app.exe"));
    assert_eq!(i.strings[0].as_deref(), Some("Héron"));
    assert_eq!(i.strings[3].as_deref(), Some("--open \"x y\""));
    assert_eq!((i.target_size, i.window, i.modified), (1234, 3, Some(1_700_000_000)));
    let mut doc = OwnedDoc::new();
    shortcut_info_append(&mut doc.writer(), &b).unwrap();
    let text = std::str::from_utf8(doc.text()).unwrap();
    for part in ["Café\\app.exe", "--open", "maximized", "Héron"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

fn network() {
    let mut b = header(0b1000_0010);
    let share = [&words(&[0x20, 0, 0x14, 0, 0])[..], b"\\\\srv\\docs\0"].concat();
    let suffix = b"a.txt\0";
    let end = 0x1c + share.len() as u32;
    b.extend(words(&[end + suffix.len() as u32, 0x1c, 2, 0, 0, 0x1c, end]));
    b.extend([&share[..], suffix].concat());
    assert_eq!(shortcut_info_parse(&b).unwrap().target.as_deref(), Some("\\\\srv\\docs\\a.txt"));
}

fn damaged() {
    let b = build();
    for len in 0..b.len() {
        let _ = shortcut_info_parse(&b[..len]);
    }
    assert!(shortcut_info_parse(&b[..0x40]).is_err());
    for at in 8..b.len() {
        for v in [0, 0x7f, 0xff] {
            let mut bad = b.clone();
            bad[at] = v;
            let _ = shortcut_info_append(&mut OwnedDoc::new().writer(), &bad);
        }
    }
}
