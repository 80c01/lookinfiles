//! playlist_view: M3U and PLS playlists.

use crate::support::Suite;
use lookin::formats::playlist_view::{playlist_parse, playlist_view_append, PlaylistEntry};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "playlist_view",
    display: false,
    cases: &[("m3u", m3u), ("pls", pls), ("table", table), ("invalid", invalid)],
    ..Suite::BASE
};

fn entry(location: &str, title: &str, seconds: Option<u64>) -> PlaylistEntry {
    PlaylistEntry { location: location.into(), title: title.into(), seconds }
}

const M3U: &str = "\u{feff}#EXTM3U\r\n#EXTINF:215,Ann, Bob - Song\r\nmusic/a.mp3\r\n\r\nb.flac\r\n#EXTINF:-1 tvg-name=\"x, y\",Radio\r\nhttp://example.org/live\r\n#EXTINF:9.6,\r\nseg.ts\r\n";

fn m3u() {
    assert_eq!(
        playlist_parse(M3U),
        [
            entry("music/a.mp3", "Ann, Bob - Song", Some(215)),
            entry("b.flac", "", None),
            entry("http://example.org/live", "Radio", None),
            entry("seg.ts", "", Some(10)),
        ]
    );
}

fn pls() {
    let text =
        "[playlist]\nTitle2=Two\nFile2=/b.ogg\nFile1=/a.ogg\nLength1=61\nLength3=5\nNumberOfEntries=2\nVersion=2\n";
    assert_eq!(playlist_parse(text), [entry("/a.ogg", "", Some(61)), entry("/b.ogg", "Two", None)]);
}

fn table() {
    let mut doc = OwnedDoc::new();
    playlist_view_append(&mut doc.writer(), M3U.as_bytes(), Some(b"cut")).unwrap();
    let text = std::str::from_utf8(doc.text()).unwrap();
    for part in ["4 titles · 3:45", "cut", "a.mp3", "3:35", "b.flac", "Radio"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

fn invalid() {
    assert!(playlist_parse("").is_empty());
    assert!(playlist_parse("[playlist]\nFile=/x\nFile99999999999999=/y\n=\n").is_empty());
    assert_eq!(playlist_parse("#EXTINF:\nx"), [entry("x", "", None)]);
    assert!(playlist_view_append(&mut OwnedDoc::new().writer(), b"#EXTM3U\n", None).is_err());
}
