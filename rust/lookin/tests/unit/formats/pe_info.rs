//! pe_info: Windows programs, on a small file built here.

use crate::support::Suite;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::pe_info::{pe_info_read, Import};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "pe_info",
    display: false,
    cases: &[("library", library), ("document", document), ("damaged", damaged)],
    ..Suite::BASE
};

const RVA: u32 = 0x1000;
const RAW: usize = 0x200;

fn put(b: &mut [u8], at: usize, data: &[u8]) {
    b[at..at + data.len()].copy_from_slice(data);
}

fn put32(b: &mut [u8], at: usize, v: u32) {
    put(b, at, &v.to_le_bytes());
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A block of version details: its lengths, its key, its value, its children
fn version_block(key: &str, value: &[u8], is_text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let pad = |b: &mut Vec<u8>| b.resize(b.len().next_multiple_of(4), 0);
    let mut b = vec![0u8; 6];
    b.extend(utf16(key));
    pad(&mut b);
    b.extend(value);
    for child in children {
        pad(&mut b);
        b.extend(child);
    }
    let len = b.len() as u16;
    let value_len = if is_text { value.len() / 2 } else { value.len() } as u16;
    put(&mut b, 0, &len.to_le_bytes());
    put(&mut b, 2, &value_len.to_le_bytes());
    put(&mut b, 4, &u16::from(is_text).to_le_bytes());
    b
}

/// A 64-bit library: one section with an import, two exports and a version
fn build() -> Vec<u8> {
    let mut b = vec![0u8; RAW + 0x1000];
    put(&mut b, 0, b"MZ");
    put32(&mut b, 0x3c, 0x40);
    put(&mut b, 0x40, b"PE\0\0");
    put(&mut b, 0x44, &0x8664u16.to_le_bytes());
    put(&mut b, 0x46, &1u16.to_le_bytes());
    put32(&mut b, 0x48, 1_700_000_000);
    put(&mut b, 0x54, &240u16.to_le_bytes());
    put(&mut b, 0x56, &0x2022u16.to_le_bytes());
    let o = 0x58;
    put(&mut b, o, &0x20bu16.to_le_bytes());
    put32(&mut b, o + 16, 0x1234);
    put(&mut b, o + 24, &0x1_8000_0000u64.to_le_bytes());
    put(&mut b, o + 68, &2u16.to_le_bytes());
    put32(&mut b, o + 108, 16);
    for (i, (address, size)) in [(RVA, 40), (RVA + 0x100, 40), (RVA + 0x400, 0x400)].into_iter().enumerate() {
        put32(&mut b, o + 112 + i * 8, address);
        put32(&mut b, o + 116 + i * 8, size);
    }
    let s = o + 240;
    put(&mut b, s, b".rdata");
    for (i, v) in [0x1000, RVA, 0x1000, RAW as u32].into_iter().enumerate() {
        put32(&mut b, s + 8 + i * 4, v);
    }
    // Exports
    put32(&mut b, RAW + 24, 2);
    put32(&mut b, RAW + 32, RVA + 0x40);
    put32(&mut b, RAW + 0x40, RVA + 0x50);
    put32(&mut b, RAW + 0x44, RVA + 0x60);
    put(&mut b, RAW + 0x50, b"lib_open\0");
    put(&mut b, RAW + 0x60, b"lib_close\0");
    // Imports: three functions of KERNEL32.dll
    put32(&mut b, RAW + 0x100, RVA + 0x180);
    put32(&mut b, RAW + 0x10c, RVA + 0x160);
    put(&mut b, RAW + 0x160, b"KERNEL32.dll\0");
    for i in 0..3 {
        put32(&mut b, RAW + 0x180 + i * 8, 0x5000 + i as u32);
    }
    // Resources: type 16 > name 1 > a language > the data
    let r = RAW + 0x400;
    for (at, id, next) in [(0, 16, 0x8000_0020u32), (0x20, 1, 0x8000_0040), (0x40, 1033, 0x60)] {
        put(&mut b, r + at + 14, &1u16.to_le_bytes());
        put32(&mut b, r + at + 16, id);
        put32(&mut b, r + at + 20, next);
    }
    let string = |k: &str, v: &str| version_block(k, &utf16(v), true, &[]);
    let table = version_block("040904b0", &[], true, &[string("ProductName", "Héron"), string("FileVersion", "1.2.3")]);
    let strings = version_block("StringFileInfo", &[], true, &[table]);
    let version = version_block("VS_VERSION_INFO", &[0u8; 52], false, &[strings]);
    put32(&mut b, r + 0x60, RVA + 0x480);
    put32(&mut b, r + 0x64, version.len() as u32);
    put(&mut b, RAW + 0x480, &version);
    b
}

fn library() {
    let b = build();
    let i = pe_info_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(i.machine, 0x8664);
    assert!(i.is_64 && i.is_dll && !i.signed && !i.dotnet);
    assert_eq!((i.subsystem, i.entry, i.image_base, i.n_sections), (2, 0x1234, 0x1_8000_0000, 1));
    assert_eq!(i.built, Some(1_700_000_000));
    assert_eq!(i.imports, [Import { library: b"KERNEL32.dll".to_vec(), functions: 3 }]);
    assert_eq!(i.n_exports, 2);
    assert_eq!(i.exports, [b"lib_open".to_vec(), b"lib_close".to_vec()]);
    let version: Vec<_> = i.version.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(version, [("ProductName", "Héron"), ("FileVersion", "1.2.3")]);
}

fn document() {
    let b = build();
    let i = pe_info_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(i.type_name(), "Windows library");
    let mut doc = OwnedDoc::new();
    i.append(&mut doc.writer());
    let text = std::str::from_utf8(doc.text()).unwrap();
    for part in ["x86-64 (64-bit)", "0x180001234", "Héron", "KERNEL32.dll · 3 functions", "lib_close"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

fn damaged() {
    let b = build();
    assert!(pe_info_read(&mut ByteSource::from_bytes(b"")).is_err());
    assert!(pe_info_read(&mut ByteSource::from_bytes(b"MZ")).is_err());
    assert!(pe_info_read(&mut ByteSource::from_bytes(&b[..0x100])).is_err());
    // Cut in its section: the headers still tell
    assert!(pe_info_read(&mut ByteSource::from_bytes(&b[..RAW + 0x100])).unwrap().imports.is_empty());
    // No byte makes it panic
    for at in 0..b.len() {
        if b[at] != 0 {
            for v in [0, 0xff] {
                let mut bad = b.clone();
                bad[at] = v;
                let _ = pe_info_read(&mut ByteSource::from_bytes(&bad));
            }
        }
    }
}
