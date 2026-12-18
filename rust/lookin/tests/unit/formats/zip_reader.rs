//! zip_reader: ZIP central directory and entry reading.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{tmp_dir, Suite};
use gio::IOErrorEnum;
use lookin::formats::zip_reader::ZipReader;

pub const SUITE: Suite = Suite {
    name: "zip_reader",
    display: false,
    cases: &[
        ("stored_and_deflated", stored_and_deflated),
        ("zip64", zip64),
        ("errors", errors),
        ("damaged_data", damaged_data),
        ("not_a_zip", not_a_zip),
        ("truncated_archive", truncated_archive),
        ("open_file", open_file),
    ],
    ..Suite::BASE
};

/// g_assert_error(): an error of G_IO_ERROR and code
fn assert_io_error<T>(r: Result<T, glib::Error>, code: IOErrorEnum) {
    let Err(e) = r else { panic!("no error") };
    assert!(e.matches(code), "{e}");
}

fn open_bytes(data: &[u8]) -> ZipReader {
    ZipReader::from_bytes(&glib::Bytes::from(data)).unwrap()
}

fn check_entry(zip: &ZipReader, name: &str, expected: &str) {
    let data = zip.read(name.as_bytes(), 1 << 20).unwrap();
    assert_eq!(data, expected.as_bytes());
}

fn repeated_text(n: u32) -> String {
    (0..n).map(|i| format!("<w:p>line {i}</w:p>\n")).collect()
}

fn size(zip: &ZipReader, name: &str) -> i64 {
    zip.size(name.as_bytes()).map_or(-1, |s| s as i64)
}

fn stored_and_deflated() {
    let big = repeated_text(5000);
    let mut zb = ZipBuilder::new(false);
    zb.add("mimetype", "application/test", false);
    zb.add("word/document.xml", &big, true);
    zb.add("empty.txt", "", true);
    let zip = open_bytes(&zb.finish_vec());
    assert_eq!(zip.n_entries(), 3);
    assert_eq!(zip.name(1).map(|n| n.to_bytes()), Some(&b"word/document.xml"[..]));
    assert!(zip.name(3).is_none());
    assert!(zip.has(b"mimetype"));
    assert!(!zip.has(b"word"));
    assert_eq!(size(&zip, "word/document.xml"), big.len() as i64);
    assert_eq!(size(&zip, "nope"), -1);
    check_entry(&zip, "mimetype", "application/test");
    check_entry(&zip, "word/document.xml", &big);
    check_entry(&zip, "empty.txt", "");
    let info = zip.info(1).unwrap();
    assert_eq!(info.size, big.len() as u64);
    assert!(!info.is_dir && !info.encrypted);
}

fn zip64() {
    let mut zb = ZipBuilder::new(true);
    zb.add("a.txt", "alpha", false);
    zb.add("b.txt", "bravo bravo bravo bravo", true);
    let zip = open_bytes(&zb.finish_vec());
    assert_eq!(zip.n_entries(), 2);
    check_entry(&zip, "a.txt", "alpha");
    check_entry(&zip, "b.txt", "bravo bravo bravo bravo");
}

fn errors() {
    let mut zb = ZipBuilder::new(false);
    zb.add("a.txt", "0123456789", true);
    zb.add_full("secret.txt", b"xyz", false, 0x0001);
    let zip = open_bytes(&zb.finish_vec());
    assert_io_error(zip.read(b"missing", 100), IOErrorEnum::NotFound);
    assert_io_error(zip.read(b"a.txt", 9), IOErrorEnum::MessageTooLarge);
    assert_io_error(zip.read(b"secret.txt", 100), IOErrorEnum::NotSupported);
    assert!(zip.info(1).unwrap().encrypted);
}

fn damaged_data() {
    let big = repeated_text(200);
    let mut zb = ZipBuilder::new(false);
    zb.add("doc.xml", &big, true);
    // Corrupt the compressed data just after the local header and name
    let mut copy = zb.finish_vec();
    for b in &mut copy[30 + 7..30 + 7 + 40] {
        *b ^= 0x5A;
    }
    let zip = open_bytes(&copy);
    match zip.read(b"doc.xml", 1 << 20) {
        // Garbage that still inflates must not match the original
        Ok(data) => {
            assert_eq!(data.len(), big.len());
            assert!(data != big.as_bytes());
        }
        r => assert_io_error(r, IOErrorEnum::InvalidData),
    }
}

fn not_a_zip() {
    const INPUTS: &[&str] = &["", "PK", "hello world, this is plain text and not an archive at all"];
    for input in INPUTS {
        assert_io_error(ZipReader::from_bytes(&glib::Bytes::from_static(input.as_bytes())), IOErrorEnum::InvalidData);
    }
}

fn truncated_archive() {
    let mut zb = ZipBuilder::new(false);
    zb.add("a.txt", "some content here", false);
    let data = zb.finish_vec();
    // Drop the start of the file: offsets now point past the data
    match ZipReader::from_bytes(&glib::Bytes::from(&data[20..])) {
        Ok(zip) => assert!(zip.read(b"a.txt", 100).is_err()),
        Err(_) => {}
    }
}

fn open_file() {
    let mut zb = ZipBuilder::new(false);
    zb.add("hello.txt", "hello from disk", true);
    let dir = tmp_dir("zip_reader_XXXXXX");
    let path = dir.join("t.zip");
    std::fs::write(&path, zb.finish_vec()).unwrap();
    let zip = ZipReader::open(path.to_str().unwrap().as_bytes()).unwrap();
    check_entry(&zip, "hello.txt", "hello from disk");
    assert!(ZipReader::open(b"/nonexistent/file.zip").is_err());
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
