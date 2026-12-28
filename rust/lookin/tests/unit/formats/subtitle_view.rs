//! subtitle_view: SubRip, WebVTT and SubStation files.

use crate::support::Suite;
use lookin::formats::subtitle_view::{subtitle_parse, subtitle_view_append, SubtitleCue, SUBTITLE_MAX_ROWS};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "subtitle_view",
    display: false,
    cases: &[("srt", srt), ("vtt", vtt), ("ass", ass), ("table", table), ("invalid", invalid)],
    ..Suite::BASE
};

fn cue(start: u64, end: u64, text: &str) -> SubtitleCue {
    SubtitleCue { start, end, text: text.into() }
}

fn srt() {
    let text = "1\r\n00:00:01,500 --> 00:00:04,000\r\n<i>Hello</i>\r\nthere\r\n\r\n2\r\n01:00:00,000 --> 01:00:02,050 X1:40\r\n{\\an8}Up {here} & 1 < 2\r\n";
    assert_eq!(subtitle_parse(text), [cue(1500, 4000, "Hello\nthere"), cue(3_600_000, 3_602_050, "Up {here} & 1 < 2")]);
}

fn vtt() {
    let text = "WEBVTT - title\n\nNOTE a comment\n\nintro\n00:01.000 --> 00:02.500 align:start\n<v Ann>Fish &amp; chips\n\nbad --> 00:03.000\nno\n";
    assert_eq!(subtitle_parse(text), [cue(1000, 2500, "Fish & chips")]);
}

fn ass() {
    let text = "[Script Info]\nTitle: x\n[V4+ Styles]\nFormat: Name, Start\n[Events]\nFormat: Layer, Start, End, Style, Text\nComment: 0,0:00:00.00,0:00:01.00,D,no\nDialogue: 0,0:00:01.25,0:00:03.00,D,{\\b1}One, two\\Nthree\n";
    assert_eq!(subtitle_parse(text), [cue(1250, 3000, "One, two\nthree")]);
}

fn table() {
    let one = "00:00:01,000 --> 00:00:03,250\nCafé\nnoir\n\n";
    let mut doc = OwnedDoc::new();
    subtitle_view_append(&mut doc.writer(), one.as_bytes(), Some(b"cut")).unwrap();
    let text = std::str::from_utf8(doc.text()).unwrap().to_owned();
    for part in ["1 subtitle", "up to 0:00:03.250", "cut", "0:00:01.000", "2.2 s", "Café / noir"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let mut doc = OwnedDoc::new();
    subtitle_view_append(&mut doc.writer(), one.repeat(SUBTITLE_MAX_ROWS + 1).as_bytes(), None).unwrap();
    assert!(std::str::from_utf8(doc.text()).unwrap().contains("Showing the first"));
}

fn invalid() {
    assert!(subtitle_parse("").is_empty());
    assert!(subtitle_parse("99999999999999999999:00 --> 00:01\nx").is_empty());
    assert!(subtitle_parse("18446744073709551:00 --> 00:01\nx").is_empty());
    let mut doc = OwnedDoc::new();
    assert!(subtitle_view_append(&mut doc.writer(), b"some text", None).is_err());
}
