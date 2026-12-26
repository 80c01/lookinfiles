//! ole_reader: OLE2 compound files built in memory
//! (support/ole_builder.rs), the LibreOffice fixtures, and damaged files.

use crate::support::ole_builder::OleBuilder;
use crate::support::utf8::utf8;
use crate::support::Suite;
use gio::IOErrorEnum;
use glib::Bytes;
use lookin::office::ole_reader::{OleEntryKind, OleError, OleReader};

pub const SUITE: Suite = Suite {
    name: "ole_reader",
    display: false,
    cases: &[("entries", entries), ("read", read_case), ("damaged", damaged), ("fixtures", fixtures)],
    ..Suite::BASE
};

/// g_assert_error(): the error is of G_IO_ERROR and code
fn assert_io_error<T>(result: Result<T, OleError>, code: IOErrorEnum) {
    let Err(e) = result else { panic!("an error expected") };
    assert_eq!(e.kind::<IOErrorEnum>(), Some(code));
}

fn sample_file() -> Bytes {
    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &b"short text"[..10]);
    let big: Vec<u8> = (0..10000).map(|i| b'a' + (i % 26) as u8).collect();
    ob.add("1Table", &big);
    ob.add("ObjectPool/_1234/Contents", &b"nested"[..6]);
    ob.add("\x05SummaryInformation", b"");
    Bytes::from_owned(ob.finish_vec())
}

fn open_bytes(file: &Bytes) -> Result<OleReader, OleError> {
    OleReader::from_bytes(file)
}

fn entries() {
    let file = sample_file();
    let ole = open_bytes(&file).unwrap();
    let mut s = String::new();
    for i in 0..ole.n_entries() {
        let info = ole.info(i).unwrap();
        s.push_str(&format!("{}:{}:{};", utf8(&info.path).unwrap(), info.type_ as i32 + 1, info.size));
    }
    assert_eq!(
        s,
        "\x05SummaryInformation:2:0;1Table:2:10000;ObjectPool:1:0;ObjectPool/_1234:1:0;\
         ObjectPool/_1234/Contents:2:6;WordDocument:2:10;"
    );
    assert!(ole.info(ole.n_entries()).is_none());
    assert!(ole.has(b"worddocument"));
    assert!(!ole.has(b"Workbook"));
    assert!(ole.root_clsid().is_none());
}

fn read_case() {
    let file = sample_file();
    let mut ole = open_bytes(&file).unwrap();
    // Mini stream
    assert_eq!(ole.read(b"WordDocument", 1000).unwrap(), b"short text");
    // Regular sectors
    let d = ole.read(b"1Table", 1 << 20).unwrap();
    assert_eq!(d.len(), 10000);
    assert_eq!(d[0], b'a');
    assert_eq!(d[9999], b'a' + (9999 % 26) as u8);
    assert_eq!(ole.read(b"ObjectPool/_1234/Contents", 100).unwrap(), b"nested");
    assert_eq!(ole.read(b"\x05SummaryInformation", 100).unwrap().len(), 0);
    // Errors: too large, missing, storage
    assert_io_error(ole.read(b"1Table", 100), IOErrorEnum::NoSpace);
    assert_io_error(ole.read(b"Nope", 100), IOErrorEnum::NotFound);
    assert!(ole.read(b"ObjectPool", 100).is_err());
}

/// Patch a little-endian u32 of a copy of data
fn patched(data: &[u8], offset: usize, value: u32) -> Bytes {
    let mut copy = data.to_vec();
    copy[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    Bytes::from_owned(copy)
}

fn damaged() {
    let file = sample_file();
    let raw: &[u8] = &file;
    let len = raw.len();
    // Not a compound file, too short
    assert!(open_bytes(&Bytes::from_static(b"PK\x03\x04 not ole")).is_err());
    assert!(open_bytes(&Bytes::from(&raw[..600])).is_err());
    // A loop in the FAT: the regular stream's chain points to itself
    assert!(open_bytes(&file).is_ok());
    // Sector of 1Table: the last of the file; its FAT entry is in sector 0
    // (offset 512 + 4 * sector)
    let total = (len / 512 - 1) as u32;
    let first = total - 10000_u32.div_ceil(512);
    let looped = patched(raw, 512 + 4 * (first as usize + 1), first);
    let mut ole = open_bytes(&looped).unwrap();
    assert_io_error(ole.read(b"1Table", 1 << 20), IOErrorEnum::InvalidData);
    // Other streams still read
    assert!(ole.read(b"WordDocument", 100).is_ok());
    // Out-of-range sector
    let far = patched(raw, 512 + 4 * first as usize, 999999);
    let mut ole = open_bytes(&far).unwrap();
    assert!(ole.read(b"1Table", 1 << 20).is_err());
    // Truncated in the middle of a stream
    let half = Bytes::from(&raw[..len - 2048]);
    if let Ok(mut ole) = open_bytes(&half) {
        assert!(ole.read(b"1Table", 1 << 20).is_err());
    }
    // A directory whose sibling links form a loop
    let dirloop = patched(raw, (raw[0x30] as usize + 1) * 512 + 128 + 0x48, 1);
    let _ = open_bytes(&dirloop);
}

fn fixtures() {
    let files = ["report.doc", "budget.xls", "roadmap.ppt"];
    let streams = ["WordDocument", "Workbook", "PowerPoint Document"];
    for (file, stream) in files.iter().zip(streams) {
        let path = std::path::Path::new("tests").join("fixtures").join("preview").join(file);
        let p = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        let mut ole = OleReader::open(&p).unwrap();
        assert!(ole.has(stream.as_bytes()));
        assert!(ole.has(b"\x05SummaryInformation"));
        for k in 0..ole.n_entries() {
            let info = ole.info(k).unwrap();
            if info.type_ != OleEntryKind::Stream {
                continue;
            }
            let size = info.size;
            assert_eq!(ole.read_entry(k, 1 << 24).unwrap().len() as u64, size);
        }
    }
}
