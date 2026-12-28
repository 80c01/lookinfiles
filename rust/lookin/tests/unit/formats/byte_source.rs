//! byte_source: reads at offsets, numbers of records.

use crate::support::Suite;
use lookin::formats::byte_source::{ByteSource, Fields};

pub const SUITE: Suite = Suite {
    name: "byte_source",
    display: false,
    cases: &[("reads", reads), ("file", file), ("fields", fields)],
    ..Suite::BASE
};

fn reads() {
    let mut s = ByteSource::from_bytes(b"abc\0def");
    assert_eq!(s.len(), 7);
    assert!(!s.is_empty());
    assert_eq!(s.read(4, 3).unwrap(), b"def");
    assert_eq!(s.read(7, 0).unwrap(), b"");
    assert_eq!(s.read(5, 3), None);
    assert_eq!(s.read(u64::MAX, 2), None);
    assert_eq!(s.read(0, usize::MAX), None); // nothing allocated
    assert_eq!(s.read_up_to(5, 100), b"ef");
    assert_eq!(s.read_up_to(50, 100), b"");
    assert_eq!(s.read_name(1, 100).unwrap(), b"bc");
    assert_eq!(s.read_name(4, 2).unwrap(), b"de");
    assert_eq!(s.read_name(7, 2), None);
}

fn file() {
    let path = std::env::temp_dir().join(format!("lookin-byte-source-{}", std::process::id()));
    std::fs::write(&path, b"0123456789").unwrap();
    let mut s = ByteSource::open(path.to_str().unwrap().as_bytes()).unwrap();
    assert_eq!(s.read(8, 2).unwrap(), b"89");
    assert_eq!(s.read(2, 2).unwrap(), b"23");
    std::fs::remove_file(&path).unwrap();
    assert!(ByteSource::open(b"/nonexistent/file").is_err());
}

fn fields() {
    let data = [1, 2, 3, 4, 5, 6, 7, 8];
    assert_eq!(Fields::le(&data).u16(0), Some(0x0201));
    assert_eq!(Fields::be(&data).u16(0), Some(0x0102));
    assert_eq!(Fields::le(&data).u32(4), Some(0x0807_0605));
    assert_eq!(Fields::be(&data).u64(0), Some(0x0102_0304_0506_0708));
    assert_eq!(Fields::le(&data).u8(7), Some(8));
    assert_eq!(Fields::le(&data).u32(5), None);
    assert_eq!(Fields::le(&data).u64(usize::MAX), None);
}
