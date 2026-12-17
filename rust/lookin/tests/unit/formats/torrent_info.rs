//! torrent_info: BitTorrent metainfo preview.

use crate::support::garray::{items, ptr_len, ptr_str};
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::{g_clear_error, GError};
use lookin::formats::torrent_info::{torrent_info_append, torrent_info_free, torrent_info_parse, TorrentFile, TorrentInfo};
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "torrent_info",
    display: false,
    cases: &[("multi_file", multi_file), ("single_file_and_doc", single_file_and_doc), ("invalid", invalid)],
    ..Suite::BASE
};

fn err_ptr(e: &mut *mut GError) -> *mut *mut c_void {
    e as *mut *mut GError as *mut *mut c_void
}

fn parse(data: &[u8], error: &mut *mut GError) -> *mut TorrentInfo {
    let p = if data.is_empty() { std::ptr::null() } else { data.as_ptr() };
    // SAFETY: p is NULL (len 0) or holds len bytes
    unsafe { torrent_info_parse(p, data.len(), err_ptr(error)) }
}

fn multi_file() {
    let sample = concat!(
        "d8:announce35:http://tracker.example.com/announce",
        "13:announce-listll35:http://tracker.example.com/announceel26:udp://tracker2.example.comee",
        "7:comment15:A test download",
        "10:created by13:TestTorrent/1",
        "13:creation datei1700000000e",
        "4:infod",
        "5:filesl",
        "d6:lengthi1048576e4:pathl4:docs8:read.txtee",
        "d6:lengthi2097152e4:pathl3:bin7:app.binee",
        "e",
        "4:name9:test_data",
        "12:piece lengthi262144e",
        "6:pieces20:12345678901234567890",
        "ee"
    );

    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(sample.as_bytes(), &mut error);
    assert!(error.is_null());
    assert!(!info.is_null());
    // SAFETY: a live info, freed once at the end
    unsafe {
        let i = &*info;
        assert_eq!(borrowed(i.name), Some("test_data"));
        assert_eq!(i.total_size, 3145728);
        assert_eq!(i.piece_length, 262144);
        assert_eq!(i.n_pieces, 1);
        assert_eq!(i.creation_date, 1700000000);
        assert_eq!(borrowed(i.created_by), Some("TestTorrent/1"));
        assert_eq!(borrowed(i.comment), Some("A test download"));

        assert_eq!(ptr_len(i.trackers.cast()), 2);
        assert_eq!(ptr_str(i.trackers.cast(), 0), "http://tracker.example.com/announce");
        assert_eq!(ptr_str(i.trackers.cast(), 1), "udp://tracker2.example.com");

        let files: &[TorrentFile] = items(i.files.cast());
        assert_eq!(files.len(), 2);
        assert_eq!(borrowed(files[0].path), Some("docs/read.txt"));
        assert_eq!(files[0].size, 1048576);
        assert_eq!(borrowed(files[1].path), Some("bin/app.bin"));
        assert_eq!(files[1].size, 2097152);

        torrent_info_free(info);
    }
}

fn single_file_and_doc() {
    let sample = concat!(
        "d8:announce26:http://tracker.example.com",
        "4:infod6:lengthi512e4:name8:file.iso12:piece lengthi256e6:pieces40:1234567890123456789012345678901234567890ee"
    );
    let doc = Doc::new();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: a live document, sample holds len bytes
    let ok = unsafe { torrent_info_append(doc.ptr(), sample.as_ptr(), sample.len(), err_ptr(&mut error)) };
    assert!(error.is_null());
    assert!(ok != 0);

    let text = doc.text();
    assert!(text.contains("file.iso"));
    assert!(text.contains("512 bytes") || text.contains("512"));
    assert!(text.contains("http://tracker.example.com"));
    assert!(text.contains("2 pieces"));
}

fn invalid() {
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(parse(b"", &mut error).is_null());
    // SAFETY: NULL or an error to free
    unsafe { g_clear_error(&mut error) };

    assert!(parse(b"not a bencoded dict", &mut error).is_null());
    // SAFETY: as above
    unsafe { g_clear_error(&mut error) };

    assert!(parse(b"d8:announce26:http://tracker.example.come", &mut error).is_null());
    // SAFETY: as above
    unsafe { g_clear_error(&mut error) };
}
