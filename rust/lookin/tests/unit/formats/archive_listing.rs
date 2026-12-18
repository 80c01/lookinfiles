//! archive_listing: ZIP, tar, gzip and ar listings.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{borrowed, cstr, tmp_dir, Suite};
use gio::ffi::{
    g_converter_input_stream_new, g_file_info_new, g_file_info_set_name, g_memory_input_stream_new_from_data, g_memory_output_stream_new_resizable,
    g_memory_output_stream_steal_as_bytes, g_output_stream_splice, g_zlib_compressor_new, g_zlib_compressor_set_file_info, GConverter,
    GMemoryOutputStream, G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET, G_ZLIB_COMPRESSOR_FORMAT_GZIP,
};
use glib::ffi::{g_bytes_get_data, g_bytes_unref, GBytes, GError};
use glib::gobject_ffi::g_object_unref;
use lookin::formats::archive_listing::{archive_list, archive_listing_can_list, archive_listing_format_name, archive_listing_free, ArchiveEntry, ArchiveListing};
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "archive",
    display: false,
    cases: &[("zip", zip), ("tar", tar), ("gzip_single", gzip_single), ("ar", ar), ("other_compressions", other_compressions)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// ArchiveEntryType of src/formats/archive_listing.h
use lookin::formats::archive_listing::ARCHIVE_ENTRY_DIR;
const ARCHIVE_ENTRY_SYMLINK: c_int = 2;

thread_local! {
    static TMP_DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    TMP_DIR.with(|t| *t.borrow_mut() = tmp_dir("archive-XXXXXX"));
}

fn fini() {
    TMP_DIR.with(|t| {
        let _ = std::fs::remove_dir(&*t.borrow());
    });
}

fn write_file(name: &str, data: &[u8]) -> PathBuf {
    let path = TMP_DIR.with(|t| t.borrow().join(name));
    std::fs::write(&path, data).unwrap();
    path
}

/// A listing, freed with it
struct Listing(*mut ArchiveListing);

impl Drop for Listing {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a listing of archive_list(), freed once
            unsafe { archive_listing_free(self.0) };
        }
    }
}

impl Listing {
    fn get(&self) -> &ArchiveListing {
        assert!(!self.0.is_null());
        // SAFETY: a live listing
        unsafe { &*self.0 }
    }
    fn entries(&self) -> &[ArchiveEntry] {
        // SAFETY: the GArray of ArchiveEntry the listing keeps
        unsafe { crate::support::garray::items(self.get().entries.cast()) }
    }
    fn entry(&self, i: usize) -> &ArchiveEntry {
        &self.entries()[i]
    }
    fn format(&self) -> Option<&str> {
        // SAFETY: a static name
        unsafe { borrowed(self.get().format) }
    }
}

fn s<'a>(p: *const std::ffi::c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live listing
    unsafe { borrowed(p) }
}

fn list(path: &std::path::Path, max: u32, error: Option<&mut *mut GError>) -> Listing {
    let p = cstr(path.to_str().unwrap());
    let e = error.map_or(null_mut(), |e| (e as *mut *mut GError).cast::<*mut c_void>());
    // SAFETY: a C string; NULL or an error location of ours
    Listing(unsafe { archive_list(p.as_ptr(), max, null_mut(), e) })
}

fn bytes_of<'a>(b: *mut c_void) -> &'a [u8] {
    let mut len = 0usize;
    // SAFETY: live GBytes, read while they live
    unsafe {
        let p = g_bytes_get_data(b as *mut GBytes, &mut len) as *const u8;
        if len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(p, len)
        }
    }
}

/// One tar header block (ustar)
fn tar_header(tar: &mut Vec<u8>, name: &str, kind: u8, size: u64, link: Option<&str>) {
    let mut h = [0u8; 512];
    let n = name.as_bytes();
    h[..n.len().min(100)].copy_from_slice(&n[..n.len().min(100)]);
    h[100..107].copy_from_slice(b"0000644");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[136..147].copy_from_slice(format!("{:011o}", 1761732000u32).as_bytes()); // 2025-10-29
    h[156] = kind;
    if let Some(link) = link {
        let l = link.as_bytes();
        h[157..157 + l.len().min(100)].copy_from_slice(&l[..l.len().min(100)]);
    }
    h[257..265].copy_from_slice(b"ustar\x0000");
    h[148..156].fill(b' ');
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    // g_snprintf(h + 148, 8, "%06o", sum): six digits and a NUL
    h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
    h[154] = 0;
    tar.extend_from_slice(&h);
}

fn tar_data(tar: &mut Vec<u8>, text: &[u8]) {
    tar.extend_from_slice(text);
    tar.resize(tar.len() + (512 - text.len() % 512) % 512, 0);
}

fn sample_tar() -> Vec<u8> {
    let mut tar = Vec::new();
    tar_header(&mut tar, "project/", b'5', 0, None);
    tar_header(&mut tar, "project/README", b'0', 6, None);
    tar_data(&mut tar, b"hello\n");
    tar_header(&mut tar, "project/link", b'2', 0, Some("README"));
    // GNU long name
    let long_name = "n".repeat(150);
    tar_header(&mut tar, "././@LongLink", b'L', 151, None);
    tar_data(&mut tar, long_name.as_bytes());
    tar_header(&mut tar, "short", b'0', 3, None);
    tar_data(&mut tar, b"abc");
    tar.extend_from_slice(&[0u8; 1024]);
    tar
}

/// gzip of data (named notes.txt): GBytes the caller unrefs
fn gzip(data: &[u8]) -> *mut GBytes {
    // SAFETY: GIO objects of ours, unreffed at the end; data outlives the
    // splice
    unsafe {
        let c = g_zlib_compressor_new(G_ZLIB_COMPRESSOR_FORMAT_GZIP, 6);
        let info = g_file_info_new();
        g_file_info_set_name(info, c"notes.txt".as_ptr());
        g_zlib_compressor_set_file_info(c, info);
        g_object_unref(info.cast());
        let raw = g_memory_input_stream_new_from_data(data.as_ptr().cast_mut().cast(), data.len() as isize, None);
        let input = g_converter_input_stream_new(raw, c as *mut GConverter);
        let out = g_memory_output_stream_new_resizable();
        g_output_stream_splice(out, input, G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET, null_mut(), null_mut());
        let bytes = g_memory_output_stream_steal_as_bytes(out as *mut GMemoryOutputStream);
        g_object_unref(out.cast());
        g_object_unref(input.cast());
        g_object_unref(raw.cast());
        g_object_unref(c.cast());
        bytes
    }
}

fn zip() {
    let mut zb = ZipBuilder::new(false);
    zb.add("src/", "", false);
    zb.add("src/main.c", "int main(void) { return 0; } /* padding padding padding */", true);
    zb.add("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMain-Class: demo.Main\r\n\r\nName: x\r\n", false);
    let bytes = zb.finish_vec();
    let path = write_file("a.jar", &bytes);
    let mut error: *mut GError = null_mut();
    let l = list(&path, 100, Some(&mut error));
    assert!(error.is_null());
    assert_eq!(l.format(), Some("ZIP archive"));
    assert_eq!(l.get().n_entries, 3);
    assert_eq!(l.get().n_dirs, 1);
    assert_eq!(l.get().n_files, 2);
    let e = l.entry(1);
    assert_eq!(s(e.path), Some("src/main.c"));
    assert!(e.packed < e.size as i64);
    assert_eq!(s(l.get().manifest), Some("Manifest-Version: 1.0\nMain-Class: demo.Main"));
    // Entry limit: all are counted, the first ones kept
    let few = list(&path, 1, None);
    assert_eq!(few.entries().len(), 1);
    assert_eq!(few.get().n_entries, 3);
    std::fs::remove_file(&path).unwrap();
}

fn check_tar_listing(l: &Listing) {
    assert_eq!(l.get().n_entries, 4);
    assert_eq!(l.get().n_dirs, 1);
    assert_eq!(l.entry(0).kind, ARCHIVE_ENTRY_DIR);
    let readme = l.entry(1);
    assert_eq!(s(readme.path), Some("project/README"));
    assert_eq!(readme.size, 6);
    assert_eq!(readme.mtime, 1761732000);
    let link = l.entry(2);
    assert_eq!(link.kind, ARCHIVE_ENTRY_SYMLINK);
    assert_eq!(s(link.link), Some("README"));
    assert_eq!(s(l.entry(3).path).unwrap().len(), 150);
    assert_eq!(l.get().total_size, 9);
}

fn tar() {
    let tar = sample_tar();
    let path = write_file("a.tar", &tar);
    let mut error: *mut GError = null_mut();
    let l = list(&path, 100, Some(&mut error));
    assert!(error.is_null());
    assert_eq!(l.format(), Some("tar archive"));
    check_tar_listing(&l);
    assert!(l.get().incomplete == 0);
    // SAFETY: len bytes; a static name
    assert_eq!(unsafe { borrowed(archive_listing_format_name(tar.as_ptr(), tar.len())) }, Some("tar archive"));

    let gz = gzip(&tar);
    let gz_path = write_file("a.tgz", bytes_of(gz.cast()));
    let lz = list(&gz_path, 100, Some(&mut error));
    assert!(error.is_null());
    assert_eq!(lz.format(), Some("gzip-compressed tar archive"));
    check_tar_listing(&lz);
    // SAFETY: the bytes of ours
    unsafe { g_bytes_unref(gz) };
    std::fs::remove_file(&gz_path).unwrap();
    std::fs::remove_file(&path).unwrap();
}

fn gzip_single() {
    let text = "line one\nline two\n";
    let gz = gzip(text.as_bytes());
    let path = write_file("notes.txt.gz", bytes_of(gz.cast()));
    let l = list(&path, 100, None);
    assert!(l.get().single != 0);
    assert_eq!(s(l.get().inner_name), Some("notes.txt"));
    assert_eq!(l.get().inner_size, text.len() as i64);
    assert_eq!(bytes_of(l.get().inner_head), text.as_bytes());
    // SAFETY: the bytes of ours
    unsafe { g_bytes_unref(gz) };
    std::fs::remove_file(&path).unwrap();
}

/// An ar member header: "%-16s%-12s%-6s%-6s%-8s%-10u`\n"
fn ar_header(ar: &mut Vec<u8>, name: &str, mtime: &str, mode: &str, size: u32) {
    ar.extend_from_slice(format!("{name:<16}{mtime:<12}{:<6}{:<6}{mode:<8}{size:<10}`\n", "0", "0").as_bytes());
}

fn ar() {
    let mut ar = b"!<arch>\n".to_vec();
    // symbol table, GNU long names table, two members
    ar_header(&mut ar, "/", "0", "0", 4);
    ar.extend_from_slice(b"\0\0\0\0");
    let names = "a_very_long_member_name.o/\n";
    ar_header(&mut ar, "//", "0", "0", names.len() as u32);
    ar.extend_from_slice(names.as_bytes());
    ar.push(b'\n'); // pad to even
    ar_header(&mut ar, "/0", "1700000000", "644", 3);
    ar.extend_from_slice(b"abc\n");
    ar_header(&mut ar, "b.o/", "1700000000", "644", 2);
    ar.extend_from_slice(b"xy");
    let path = write_file("libx.a", &ar);
    let l = list(&path, 100, None);
    assert!(!l.0.is_null());
    assert_eq!(l.format(), Some("ar archive"));
    assert_eq!(l.get().n_entries, 2);
    assert_eq!(s(l.entry(0).path), Some("a_very_long_member_name.o"));
    assert_eq!(l.entry(0).size, 3);
    assert_eq!(s(l.entry(1).path), Some("b.o"));
    std::fs::remove_file(&path).unwrap();
}

fn can_list(head: &[u8]) -> bool {
    // SAFETY: len bytes
    unsafe { archive_listing_can_list(head.as_ptr(), head.len()) != 0 }
}

fn other_compressions() {
    #[cfg(have_libarchive)]
    {
        let Some(xz) = glib::find_program_in_path("xz") else {
            crate::support::skip("xz not installed");
            return;
        };
        // A single xz-compressed file shows its content; a .tar.xz lists its entries
        let text = write_file("notes.txt", b"hello xz\n");
        // argv, not a command line: shell parsing would eat Windows backslashes
        assert!(std::process::Command::new(&xz).args(["-k", "-f"]).arg(&text).status().unwrap().success());
        let xz_path = PathBuf::from(format!("{}.xz", text.display()));
        let single = list(&xz_path, 100, None);
        assert!(!single.0.is_null());
        assert!(single.get().single != 0);
        assert_eq!(single.format(), Some("xz-compressed file"));
        assert_eq!(bytes_of(single.get().inner_head), b"hello xz\n");
        let tar = sample_tar();
        let tar_path = write_file("t.tar", &tar);
        assert!(std::process::Command::new(&xz).args(["-k", "-f"]).arg(&tar_path).status().unwrap().success());
        let txz = PathBuf::from(format!("{}.xz", tar_path.display()));
        let l = list(&txz, 100, None);
        assert!(!l.0.is_null());
        assert_eq!(l.format(), Some("xz-compressed tar archive"));
        assert_eq!(l.get().n_entries, 4);
        assert!(can_list(b"\xFD7zXZ\0"));
        for p in [&txz, &tar_path, &xz_path, &text] {
            std::fs::remove_file(p).unwrap();
        }
    }
    #[cfg(not(have_libarchive))]
    {
        let path = write_file("a.xz", b"\xFD7zXZ\0\0\0\0\0");
        let mut error: *mut GError = null_mut();
        assert!(list(&path, 100, Some(&mut error)).0.is_null());
        assert!(!error.is_null());
        // SAFETY: the error handed over, read then freed
        unsafe {
            assert_eq!((*error).domain, gio::ffi::g_io_error_quark());
            assert_eq!((*error).code, gio::ffi::G_IO_ERROR_NOT_SUPPORTED);
            assert_eq!(borrowed((*error).message), Some("xz-compressed file"));
            glib::ffi::g_error_free(error);
        }
        assert!(!can_list(b"\xFD7zXZ\0"));
        std::fs::remove_file(&path).unwrap();
    }
    assert!(can_list(b"\x1F\x8B\x08"));
}
