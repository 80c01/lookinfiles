//! zip_reader: ZIP central directory and entry reading.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{borrowed, cstr, tmp_dir, Suite};
use gio::ffi::{g_io_error_quark, G_IO_ERROR_INVALID_DATA, G_IO_ERROR_MESSAGE_TOO_LARGE, G_IO_ERROR_NOT_FOUND, G_IO_ERROR_NOT_SUPPORTED};
use glib::ffi::{g_bytes_get_data, g_bytes_get_size, g_bytes_new, g_bytes_new_static, g_bytes_unref, g_clear_error, GBytes, GError};
use lookin::formats::zip_reader::{
    zip_reader_free, zip_reader_get_n_entries, zip_reader_get_name, zip_reader_get_size, zip_reader_has, zip_reader_new_from_bytes,
    zip_reader_open, zip_reader_read, ZipReader,
};
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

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

fn eloc(err: &mut *mut GError) -> *mut *mut c_void {
    (err as *mut *mut GError).cast()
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

fn clear(err: &mut *mut GError) {
    // SAFETY: NULL or an error of ours
    unsafe { g_clear_error(err) };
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

fn open_bytes(bytes: *mut GBytes) -> *mut ZipReader {
    let mut err: *mut GError = null_mut();
    // SAFETY: live bytes; an error location of ours
    let zip = unsafe { zip_reader_new_from_bytes(bytes.cast(), eloc(&mut err)) };
    assert!(err.is_null());
    assert!(!zip.is_null());
    zip
}

fn read(zip: *mut ZipReader, name: &str, max: usize, err: &mut *mut GError) -> *mut GBytes {
    let n = cstr(name);
    // SAFETY: a live reader; a C string; an error location of ours
    unsafe { zip_reader_read(zip, n.as_ptr(), max, eloc(err)).cast() }
}

fn check_entry(zip: *mut ZipReader, name: &str, expected: &str) {
    let mut err: *mut GError = null_mut();
    let b = read(zip, name, 1 << 20, &mut err);
    assert!(err.is_null());
    let data = bytes_of(b);
    assert_eq!(data.len(), expected.len());
    assert_eq!(data, expected.as_bytes());
    // NUL-terminated
    // SAFETY: the reader keeps a NUL after the data
    unsafe { assert_eq!(*(g_bytes_get_data(b, null_mut()) as *const u8).add(data.len()), 0) };
    // SAFETY: the bytes handed over
    unsafe { g_bytes_unref(b) };
}

fn repeated_text(n: u32) -> String {
    (0..n).map(|i| format!("<w:p>line {i}</w:p>\n")).collect()
}

fn has(zip: *mut ZipReader, name: &str) -> bool {
    let n = cstr(name);
    // SAFETY: a live reader; a C string
    unsafe { zip_reader_has(zip, n.as_ptr()) != 0 }
}

fn size(zip: *mut ZipReader, name: &str) -> i64 {
    let n = cstr(name);
    // SAFETY: a live reader; a C string
    unsafe { zip_reader_get_size(zip, n.as_ptr()) }
}

fn stored_and_deflated() {
    let big = repeated_text(5000);
    let mut zb = ZipBuilder::new(false);
    zb.add("mimetype", "application/test", false);
    zb.add("word/document.xml", &big, true);
    zb.add("empty.txt", "", true);
    let bytes = zb.finish();

    let zip = open_bytes(bytes);
    // SAFETY: a live reader; its name
    unsafe {
        assert_eq!(zip_reader_get_n_entries(zip), 3);
        assert_eq!(borrowed(zip_reader_get_name(zip, 1)), Some("word/document.xml"));
    }
    assert!(has(zip, "mimetype"));
    assert!(!has(zip, "word"));
    assert_eq!(size(zip, "word/document.xml"), big.len() as i64);
    assert_eq!(size(zip, "nope"), -1);
    check_entry(zip, "mimetype", "application/test");
    check_entry(zip, "word/document.xml", &big);
    check_entry(zip, "empty.txt", "");

    // SAFETY: the reader and bytes of ours, freed once
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }
}

fn zip64() {
    let mut zb = ZipBuilder::new(true);
    zb.add("a.txt", "alpha", false);
    zb.add("b.txt", "bravo bravo bravo bravo", true);
    let bytes = zb.finish();

    let zip = open_bytes(bytes);
    // SAFETY: a live reader
    assert_eq!(unsafe { zip_reader_get_n_entries(zip) }, 2);
    check_entry(zip, "a.txt", "alpha");
    check_entry(zip, "b.txt", "bravo bravo bravo bravo");
    // SAFETY: the reader and bytes of ours, freed once
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }
}

fn errors() {
    let mut zb = ZipBuilder::new(false);
    zb.add("a.txt", "0123456789", true);
    zb.add_full("secret.txt", b"xyz", false, 0x0001);
    let bytes = zb.finish();
    let zip = open_bytes(bytes);
    let mut err: *mut GError = null_mut();

    assert!(read(zip, "missing", 100, &mut err).is_null());
    assert_io_error(err, G_IO_ERROR_NOT_FOUND);
    clear(&mut err);

    assert!(read(zip, "a.txt", 9, &mut err).is_null());
    assert_io_error(err, G_IO_ERROR_MESSAGE_TOO_LARGE);
    clear(&mut err);

    assert!(read(zip, "secret.txt", 100, &mut err).is_null());
    assert_io_error(err, G_IO_ERROR_NOT_SUPPORTED);
    clear(&mut err);

    // SAFETY: the reader and bytes of ours, freed once
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(bytes);
    }
}

fn damaged_data() {
    let big = repeated_text(200);
    let mut zb = ZipBuilder::new(false);
    zb.add("doc.xml", &big, true);
    let bytes = zb.finish();

    // Corrupt the compressed data just after the local header and name
    let mut copy = bytes_of(bytes).to_vec();
    for b in &mut copy[30 + 7..30 + 7 + 40] {
        *b ^= 0x5A;
    }
    // SAFETY: the bytes are copied
    let damaged = unsafe { g_bytes_new(copy.as_ptr().cast(), copy.len()) };
    let zip = open_bytes(damaged);
    let mut err: *mut GError = null_mut();
    let b = read(zip, "doc.xml", 1 << 20, &mut err);
    if !b.is_null() {
        // Garbage that still inflates must not match the original
        // SAFETY: live bytes
        assert!(unsafe { g_bytes_get_size(b) } == big.len());
        assert!(bytes_of(b) != big.as_bytes());
        // SAFETY: the bytes handed over
        unsafe { g_bytes_unref(b) };
    } else {
        assert_io_error(err, G_IO_ERROR_INVALID_DATA);
        clear(&mut err);
    }
    // SAFETY: the reader and bytes of ours, freed once
    unsafe {
        zip_reader_free(zip);
        g_bytes_unref(damaged);
        g_bytes_unref(bytes);
    }
}

fn not_a_zip() {
    const INPUTS: &[&str] = &["", "PK", "hello world, this is plain text and not an archive at all"];
    for input in INPUTS {
        // SAFETY: static text
        let bytes = unsafe { g_bytes_new_static(input.as_ptr().cast(), input.len()) };
        let mut err: *mut GError = null_mut();
        // SAFETY: live bytes; an error location of ours
        assert!(unsafe { zip_reader_new_from_bytes(bytes.cast(), eloc(&mut err)) }.is_null());
        assert_io_error(err, G_IO_ERROR_INVALID_DATA);
        clear(&mut err);
        // SAFETY: the bytes of ours
        unsafe { g_bytes_unref(bytes) };
    }
}

fn truncated_archive() {
    let mut zb = ZipBuilder::new(false);
    zb.add("a.txt", "some content here", false);
    let bytes = zb.finish();
    let data = bytes_of(bytes);
    // Drop the start of the file: offsets now point past the data
    // SAFETY: the bytes are copied
    let cut = unsafe { g_bytes_new(data[20..].as_ptr().cast(), data.len() - 20) };
    let mut err: *mut GError = null_mut();
    // SAFETY: live bytes; an error location of ours
    let zip = unsafe { zip_reader_new_from_bytes(cut.cast(), eloc(&mut err)) };
    if !zip.is_null() {
        assert!(read(zip, "a.txt", 100, &mut err).is_null());
        assert!(!err.is_null());
        // SAFETY: the reader of ours
        unsafe { zip_reader_free(zip) };
    }
    assert!(!err.is_null());
    clear(&mut err);
    // SAFETY: the bytes of ours
    unsafe {
        g_bytes_unref(cut);
        g_bytes_unref(bytes);
    }
}

fn open_file() {
    let mut zb = ZipBuilder::new(false);
    zb.add("hello.txt", "hello from disk", true);
    let bytes = zb.finish();
    let dir = tmp_dir("zip_reader_XXXXXX");
    let path = dir.join("t.zip");
    std::fs::write(&path, bytes_of(bytes)).unwrap();
    let mut err: *mut GError = null_mut();
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a C string; an error location of ours
    let zip = unsafe { zip_reader_open(p.as_ptr(), eloc(&mut err)) };
    assert!(err.is_null());
    check_entry(zip, "hello.txt", "hello from disk");
    // SAFETY: the reader of ours
    unsafe { zip_reader_free(zip) };

    // SAFETY: a C string; an error location of ours
    assert!(unsafe { zip_reader_open(c"/nonexistent/file.zip".as_ptr(), eloc(&mut err)) }.is_null());
    assert!(!err.is_null());
    clear(&mut err);

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    // SAFETY: the bytes of ours
    unsafe { g_bytes_unref(bytes) };
}
