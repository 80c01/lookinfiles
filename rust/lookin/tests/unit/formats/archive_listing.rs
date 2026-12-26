//! archive_listing: ZIP, tar, gzip and ar listings.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{tmp_dir, Suite};
use gio::prelude::*;
use lookin::formats::archive_listing::{
    archive_list, archive_listing_can_list, archive_listing_format_name, ArchiveEntry, ArchiveListing,
};
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "archive",
    display: false,
    cases: &[
        ("zip", zip),
        ("tar", tar),
        ("tar_huge_size", tar_huge_size),
        ("gzip_single", gzip_single),
        ("ar", ar),
        ("other_compressions", other_compressions),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// ArchiveEntryType of formats/archive_listing.rs
use lookin::formats::archive_listing::EntryKind;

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

/// A listing, or the error of archive_list()
struct Listing(Result<ArchiveListing, glib::Error>);

impl Listing {
    fn get(&self) -> &ArchiveListing {
        self.0.as_ref().expect("a listing")
    }
    fn entries(&self) -> &[ArchiveEntry] {
        &self.get().entries
    }
    fn entry(&self, i: usize) -> &ArchiveEntry {
        &self.entries()[i]
    }
    fn format(&self) -> Option<&str> {
        Some(&self.get().format)
    }
}

fn s(b: Option<&[u8]>) -> Option<&str> {
    b.map(|b| std::str::from_utf8(b).unwrap())
}

fn list(path: &std::path::Path, max: u32) -> Listing {
    Listing(archive_list(path.to_str().unwrap().as_bytes(), max, gio::Cancellable::NONE))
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

/// gzip of data (named notes.txt)
fn gzip(data: &[u8]) -> Vec<u8> {
    let c = gio::ZlibCompressor::new(gio::ZlibCompressorFormat::Gzip, 6);
    let info = gio::FileInfo::new();
    info.set_name("notes.txt");
    c.set_file_info(Some(&info));
    let raw = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(data));
    let input = gio::ConverterInputStream::new(&raw, &c);
    let out = gio::MemoryOutputStream::new_resizable();
    out.splice(&input, gio::OutputStreamSpliceFlags::CLOSE_TARGET, gio::Cancellable::NONE).unwrap();
    out.steal_as_bytes().to_vec()
}

fn zip() {
    let mut zb = ZipBuilder::new(false);
    zb.add("src/", "", false);
    zb.add("src/main.c", "int main(void) { return 0; } /* padding padding padding */", true);
    zb.add("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMain-Class: demo.Main\r\n\r\nName: x\r\n", false);
    let bytes = zb.finish_vec();
    let path = write_file("a.jar", &bytes);
    let l = list(&path, 100);
    assert!(l.0.is_ok());
    assert_eq!(l.format(), Some("ZIP archive"));
    assert_eq!(l.get().n_entries, 3);
    assert_eq!(l.get().n_dirs, 1);
    assert_eq!(l.get().n_files, 2);
    let e = l.entry(1);
    assert_eq!(s(Some(&e.path)), Some("src/main.c"));
    assert!(e.packed < e.size as i64);
    assert_eq!(s(l.get().manifest.as_deref()), Some("Manifest-Version: 1.0\nMain-Class: demo.Main"));
    // Entry limit: all are counted, the first ones kept
    let few = list(&path, 1);
    assert_eq!(few.entries().len(), 1);
    assert_eq!(few.get().n_entries, 3);
    std::fs::remove_file(&path).unwrap();
}

/// A size past 2^63 (its binary form) ends the listing: added to the
/// position as a signed number, it went back to the first header for ever
fn tar_huge_size() {
    let mut tar = Vec::new();
    tar_header(&mut tar, "first", b'0', 0, None);
    tar_header(&mut tar, "huge", b'0', 0, None);
    let h = &mut tar[512..];
    h[124..128].copy_from_slice(&[0x80, 0, 0, 0]);
    h[128..136].copy_from_slice(&(-1024i64).to_be_bytes());
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let l = list(&write_file("huge.tar", &tar), 10);
    assert_eq!(l.get().n_entries, 2);
}

fn check_tar_listing(l: &Listing) {
    assert_eq!(l.get().n_entries, 4);
    assert_eq!(l.get().n_dirs, 1);
    assert_eq!(l.entry(0).kind, EntryKind::Dir);
    let readme = l.entry(1);
    assert_eq!(s(Some(&readme.path)), Some("project/README"));
    assert_eq!(readme.size, 6);
    assert_eq!(readme.mtime, 1761732000);
    let link = l.entry(2);
    assert_eq!(link.kind, EntryKind::Symlink);
    assert_eq!(s(link.link.as_deref()), Some("README"));
    assert_eq!(s(Some(&l.entry(3).path)).unwrap().len(), 150);
    assert_eq!(l.get().total_size, 9);
}

fn tar() {
    let tar = sample_tar();
    let path = write_file("a.tar", &tar);
    let l = list(&path, 100);
    assert!(l.0.is_ok());
    assert_eq!(l.format(), Some("tar archive"));
    check_tar_listing(&l);
    assert!(!l.get().incomplete);
    assert_eq!(archive_listing_format_name(&tar), Some("tar archive"));

    let gz = gzip(&tar);
    let gz_path = write_file("a.tgz", &gz);
    let lz = list(&gz_path, 100);
    assert!(lz.0.is_ok());
    assert_eq!(lz.format(), Some("gzip-compressed tar archive"));
    check_tar_listing(&lz);
    std::fs::remove_file(&gz_path).unwrap();
    std::fs::remove_file(&path).unwrap();
}

fn gzip_single() {
    let text = "line one\nline two\n";
    let gz = gzip(text.as_bytes());
    let path = write_file("notes.txt.gz", &gz);
    let l = list(&path, 100);
    assert!(l.get().single);
    assert_eq!(s(l.get().inner_name.as_deref()), Some("notes.txt"));
    assert_eq!(l.get().inner_size, Some(text.len() as i64));
    assert_eq!(l.get().inner_head, text.as_bytes());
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
    let l = list(&path, 100);
    assert!(l.0.is_ok());
    assert_eq!(l.format(), Some("ar archive"));
    assert_eq!(l.get().n_entries, 2);
    assert_eq!(s(Some(&l.entry(0).path)), Some("a_very_long_member_name.o"));
    assert_eq!(l.entry(0).size, 3);
    assert_eq!(s(Some(&l.entry(1).path)), Some("b.o"));
    std::fs::remove_file(&path).unwrap();
}

fn can_list(head: &[u8]) -> bool {
    archive_listing_can_list(head)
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
        let single = list(&xz_path, 100);
        assert!(single.0.is_ok());
        assert!(single.get().single);
        assert_eq!(single.format(), Some("xz-compressed file"));
        assert_eq!(single.get().inner_head, b"hello xz\n");
        let tar = sample_tar();
        let tar_path = write_file("t.tar", &tar);
        assert!(std::process::Command::new(&xz).args(["-k", "-f"]).arg(&tar_path).status().unwrap().success());
        let txz = PathBuf::from(format!("{}.xz", tar_path.display()));
        let l = list(&txz, 100);
        assert!(l.0.is_ok());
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
        let error = list(&path, 100).0.err().expect("an error");
        assert!(error.matches(gio::IOErrorEnum::NotSupported));
        assert_eq!(error.message(), "xz-compressed file");
        assert!(!can_list(b"\xFD7zXZ\0"));
        std::fs::remove_file(&path).unwrap();
    }
    assert!(can_list(b"\x1F\x8B\x08"));
}
