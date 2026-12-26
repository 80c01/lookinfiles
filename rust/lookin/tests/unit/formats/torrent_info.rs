//! torrent_info: BitTorrent metainfo preview.

use crate::support::Suite;
use lookin::formats::torrent_info::{torrent_info_append, torrent_info_parse};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "torrent_info",
    display: false,
    cases: &[
        ("multi_file", multi_file),
        ("negative_sizes", negative_sizes),
        ("single_file_and_doc", single_file_and_doc),
        ("invalid", invalid),
    ],
    ..Suite::BASE
};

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

    let i = torrent_info_parse(sample.as_bytes()).unwrap();
    assert_eq!(i.name, b"test_data");
    assert_eq!(i.total_size, 3145728);
    assert_eq!(i.piece_length, 262144);
    assert_eq!(i.n_pieces, 1);
    assert_eq!(i.creation_date, 1700000000);
    assert_eq!(i.created_by.as_deref(), Some(&b"TestTorrent/1"[..]));
    assert_eq!(i.comment.as_deref(), Some(&b"A test download"[..]));
    assert_eq!(i.trackers, [b"http://tracker.example.com/announce".to_vec(), b"udp://tracker2.example.com".to_vec()]);
    assert_eq!(i.files, [(b"docs/read.txt".to_vec(), 1048576), (b"bin/app.bin".to_vec(), 2097152)]);
}

/// Negative sizes, of a damaged file, are not huge ones
fn negative_sizes() {
    let i = torrent_info_parse(b"d4:infod6:lengthi-1e4:name1:a12:piece lengthi-1e6:pieces0:ee").unwrap();
    assert_eq!((i.total_size, i.piece_length), (0, 0));
}

fn single_file_and_doc() {
    let sample = concat!(
        "d8:announce26:http://tracker.example.com",
        "4:infod6:lengthi512e4:name8:file.iso12:piece lengthi256e6:pieces40:1234567890123456789012345678901234567890ee"
    );
    let mut doc = OwnedDoc::new();
    assert!(torrent_info_append(&mut doc.writer(), sample.as_bytes()).is_ok());

    let text = std::str::from_utf8(doc.text()).unwrap();
    assert!(text.contains("file.iso"));
    assert!(text.contains("512 bytes") || text.contains("512"));
    assert!(text.contains("http://tracker.example.com"));
    assert!(text.contains("2 pieces"));
}

fn invalid() {
    assert!(torrent_info_parse(b"").is_err());
    assert!(torrent_info_parse(b"not a bencoded dict").is_err());
    assert!(torrent_info_parse(b"d8:announce26:http://tracker.example.come").is_err());
}
