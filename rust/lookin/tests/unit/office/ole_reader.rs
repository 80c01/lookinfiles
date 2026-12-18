//! ole_reader: OLE2 compound files built in memory
//! (support/ole_builder.rs), the LibreOffice fixtures, and damaged files.

use crate::support::ole_builder::OleBuilder;
use crate::support::{borrowed, cstr, Suite};
use gio::ffi::{g_io_error_quark, G_IO_ERROR_INVALID_DATA, G_IO_ERROR_NOT_FOUND, G_IO_ERROR_NO_SPACE};
use glib::ffi::{g_bytes_get_data, g_bytes_get_size, g_bytes_new, g_bytes_new_static, g_bytes_unref, g_clear_error, GBytes, GError};
use lookin::office::ole_reader::{
    ole_reader_free, ole_reader_get_info, ole_reader_get_n_entries, ole_reader_get_root_clsid, ole_reader_has, ole_reader_new_from_bytes,
    ole_reader_open, ole_reader_read, ole_reader_read_entry, OleEntryInfo, OleReader,
};
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "ole_reader",
    display: false,
    cases: &[("entries", entries), ("read", read_case), ("damaged", damaged), ("fixtures", fixtures)],
    ..Suite::BASE
};

// OleEntryType of src/office/ole_reader.h
use lookin::office::ole_reader::OLE_ENTRY_STREAM;

fn eloc(err: &mut *mut GError) -> *mut *mut c_void {
    (err as *mut *mut GError).cast()
}

fn clear(err: &mut *mut GError) {
    // SAFETY: NULL or an error of ours
    unsafe { g_clear_error(err) };
}

/// g_assert_error(): err is set, of G_IO_ERROR and code
fn assert_io_error(err: *mut GError, code: c_int) {
    assert!(!err.is_null());
    // SAFETY: a live error
    unsafe {
        assert_eq!((*err).domain, g_io_error_quark());
        assert_eq!((*err).code, code);
    }
}

fn bytes_of<'a>(b: *mut GBytes) -> &'a [u8] {
    let mut len = 0usize;
    // SAFETY: live bytes, read while they live
    unsafe {
        let p = g_bytes_get_data(b, &mut len) as *const u8;
        if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(p, len)
        }
    }
}

/// The bytes are NUL-terminated after their size
fn nul_terminated(b: *mut GBytes) -> bool {
    // SAFETY: live bytes the reader keeps NUL-terminated
    unsafe { *(g_bytes_get_data(b, null_mut()) as *const u8).add(g_bytes_get_size(b)) == 0 }
}

fn sample_file() -> *mut GBytes {
    let mut ob = OleBuilder::new();
    ob.add("WordDocument", &b"short text"[..10]);
    let big: Vec<u8> = (0..10000).map(|i| b'a' + (i % 26) as u8).collect();
    ob.add("1Table", &big);
    ob.add("ObjectPool/_1234/Contents", &b"nested"[..6]);
    ob.add("\x05SummaryInformation", b"");
    ob.finish()
}

fn open_bytes(file: *mut GBytes, err: Option<&mut *mut GError>) -> *mut OleReader {
    let e = err.map_or(null_mut(), eloc);
    // SAFETY: live bytes; NULL or an error location of ours
    unsafe { ole_reader_new_from_bytes(file.cast(), e) }
}

fn has(ole: *mut OleReader, path: &str) -> bool {
    let p = cstr(path);
    // SAFETY: a live reader; a C string
    unsafe { ole_reader_has(ole, p.as_ptr()) != 0 }
}

fn read(ole: *mut OleReader, path: &str, max: usize, err: &mut *mut GError) -> *mut GBytes {
    let p = cstr(path);
    // SAFETY: a live reader; a C string; an error location of ours
    unsafe { ole_reader_read(ole, p.as_ptr(), max, eloc(err)).cast() }
}

fn info(ole: *mut OleReader, i: u32) -> (bool, OleEntryInfo) {
    let mut info = OleEntryInfo { name: null(), path: null(), type_: 0, size: 0, depth: 0 };
    // SAFETY: a live reader; an info of ours
    let ok = unsafe { ole_reader_get_info(ole, i, &mut info) } != 0;
    (ok, info)
}

fn n_entries(ole: *mut OleReader) -> u32 {
    // SAFETY: a live reader
    unsafe { ole_reader_get_n_entries(ole) }
}

fn free(ole: *mut OleReader) {
    // SAFETY: a reader of ours, freed once
    unsafe { ole_reader_free(ole) };
}

fn unref(b: *mut GBytes) {
    // SAFETY: bytes of ours
    unsafe { g_bytes_unref(b) };
}

fn entries() {
    let file = sample_file();
    let mut err: *mut GError = null_mut();
    let ole = open_bytes(file, Some(&mut err));
    assert!(err.is_null());
    let mut s = String::new();
    for i in 0..n_entries(ole) {
        let (ok, info) = info(ole, i);
        assert!(ok);
        // SAFETY: the path the reader keeps
        s.push_str(&format!("{}:{}:{};", unsafe { borrowed(info.path) }.unwrap(), info.type_, info.size));
    }
    assert_eq!(
        s,
        "\x05SummaryInformation:2:0;1Table:2:10000;ObjectPool:1:0;ObjectPool/_1234:1:0;\
         ObjectPool/_1234/Contents:2:6;WordDocument:2:10;"
    );
    assert!(has(ole, "worddocument"));
    assert!(!has(ole, "Workbook"));
    // SAFETY: a live reader
    assert!(unsafe { ole_reader_get_root_clsid(ole) }.is_null());
    free(ole);
    unref(file);
}

fn read_case() {
    let file = sample_file();
    let ole = open_bytes(file, None);
    let mut err: *mut GError = null_mut();
    // Mini stream
    let b = read(ole, "WordDocument", 1000, &mut err);
    assert!(err.is_null());
    assert_eq!(bytes_of(b), b"short text");
    assert!(nul_terminated(b)); // NUL-terminated
    unref(b);
    // Regular sectors
    let b = read(ole, "1Table", 1 << 20, &mut err);
    assert!(err.is_null());
    let d = bytes_of(b);
    assert_eq!(d.len(), 10000);
    assert_eq!(d[0], b'a');
    assert_eq!(d[9999], b'a' + (9999 % 26) as u8);
    unref(b);
    let b = read(ole, "ObjectPool/_1234/Contents", 100, &mut err);
    assert_eq!(bytes_of(b), b"nested");
    assert!(nul_terminated(b));
    unref(b);
    let b = read(ole, "\x05SummaryInformation", 100, &mut err);
    assert_eq!(bytes_of(b).len(), 0);
    unref(b);
    // Errors: too large, missing, storage
    assert!(read(ole, "1Table", 100, &mut err).is_null());
    assert_io_error(err, G_IO_ERROR_NO_SPACE);
    clear(&mut err);
    assert!(read(ole, "Nope", 100, &mut err).is_null());
    assert_io_error(err, G_IO_ERROR_NOT_FOUND);
    clear(&mut err);
    assert!(read(ole, "ObjectPool", 100, &mut err).is_null());
    clear(&mut err);
    free(ole);
    unref(file);
}

/// Patch a little-endian u32 of a copy of data
fn patched(data: *mut GBytes, offset: usize, value: u32) -> *mut GBytes {
    let mut copy = bytes_of(data).to_vec();
    copy[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    // SAFETY: the bytes are copied
    unsafe { g_bytes_new(copy.as_ptr().cast(), copy.len()) }
}

fn new_bytes(data: &[u8]) -> *mut GBytes {
    // SAFETY: the bytes are copied
    unsafe { g_bytes_new(data.as_ptr().cast(), data.len()) }
}

fn damaged() {
    let file = sample_file();
    let raw = bytes_of(file);
    let len = raw.len();
    let mut err: *mut GError = null_mut();
    // Not a compound file, too short
    // SAFETY: static bytes
    let junk = unsafe { g_bytes_new_static(b"PK\x03\x04 not ole".as_ptr().cast(), 14) };
    assert!(open_bytes(junk, Some(&mut err)).is_null());
    clear(&mut err);
    unref(junk);
    let cut = new_bytes(&raw[..600]);
    assert!(open_bytes(cut, Some(&mut err)).is_null());
    clear(&mut err);
    unref(cut);
    // A loop in the FAT: the regular stream's chain points to itself
    let ole = open_bytes(file, None);
    assert!(!ole.is_null());
    free(ole);
    // Sector of 1Table: the last of the file; its FAT entry is in sector 0
    // (offset 512 + 4 * sector)
    let total = (len / 512 - 1) as u32;
    let first = total - (10000 + 511) / 512;
    let looped = patched(file, 512 + 4 * (first as usize + 1), first);
    let ole = open_bytes(looped, Some(&mut err));
    assert!(err.is_null());
    assert!(read(ole, "1Table", 1 << 20, &mut err).is_null());
    assert_io_error(err, G_IO_ERROR_INVALID_DATA);
    clear(&mut err);
    // Other streams still read
    let b = read(ole, "WordDocument", 100, &mut err);
    assert!(!b.is_null());
    unref(b);
    free(ole);
    unref(looped);
    // Out-of-range sector
    let far = patched(file, 512 + 4 * first as usize, 999999);
    let ole = open_bytes(far, None);
    assert!(read(ole, "1Table", 1 << 20, &mut err).is_null());
    clear(&mut err);
    free(ole);
    unref(far);
    // Truncated in the middle of a stream
    let half = new_bytes(&raw[..len - 2048]);
    let ole = open_bytes(half, Some(&mut err));
    if !ole.is_null() {
        assert!(read(ole, "1Table", 1 << 20, &mut err).is_null());
        clear(&mut err);
        free(ole);
    }
    clear(&mut err);
    unref(half);
    // A directory whose sibling links form a loop
    let dirloop = patched(file, (raw[0x30] as usize + 1) * 512 + 128 + 0x48, 1);
    let ole = open_bytes(dirloop, None);
    if !ole.is_null() {
        free(ole);
    }
    unref(dirloop);
    unref(file);
}

fn fixtures() {
    let files = ["report.doc", "budget.xls", "roadmap.ppt"];
    let streams = ["WordDocument", "Workbook", "PowerPoint Document"];
    for (file, stream) in files.iter().zip(streams) {
        let path = std::path::Path::new("tests").join("fixtures").join("preview").join(file);
        let p = cstr(path.to_str().unwrap());
        let mut err: *mut GError = null_mut();
        // SAFETY: a C string; an error location of ours
        let ole = unsafe { ole_reader_open(p.as_ptr(), eloc(&mut err)) };
        assert!(err.is_null());
        assert!(has(ole, stream));
        assert!(has(ole, "\x05SummaryInformation"));
        for k in 0..n_entries(ole) {
            let (_, info) = info(ole, k);
            if info.type_ != OLE_ENTRY_STREAM {
                continue;
            }
            // SAFETY: a live reader; an error location of ours
            let b: *mut GBytes = unsafe { ole_reader_read_entry(ole, k, 1 << 24, eloc(&mut err)) }.cast();
            assert!(err.is_null());
            assert_eq!(bytes_of(b).len() as u64, info.size);
            unref(b);
        }
        free(ole);
    }
}
