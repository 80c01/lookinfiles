//! media_tags: ID3, FLAC, MP4 tags and audio details.

use crate::support::Suite;
use lookin::media::media_tags::{
    media_tags_format_duration, media_tags_read_file, media_tags_technical_line, MediaTags,
};

pub const SUITE: Suite = Suite {
    name: "media_tags",
    display: false,
    cases: &[("mp3", mp3), ("flac", flac), ("m4a", m4a), ("video", video), ("durations", durations)],
    ..Suite::BASE
};

struct Tags(MediaTags);

impl std::ops::Deref for Tags {
    type Target = MediaTags;
    fn deref(&self) -> &MediaTags {
        &self.0
    }
}

impl Tags {
    fn technical_line(&self) -> Option<String> {
        Some(String::from_utf8(media_tags_technical_line(&self.0)).unwrap())
    }
}

fn s(p: &Option<Vec<u8>>) -> Option<&str> {
    p.as_deref().map(|b| std::str::from_utf8(b).unwrap())
}

fn read_fixture(name: &str) -> Tags {
    let path = format!("tests/fixtures/preview/{name}");
    Tags(media_tags_read_file(path.as_bytes()).expect("tags"))
}

fn mp3() {
    let t = read_fixture("song.mp3");
    assert_eq!(s(&t.title), Some("Northern Lights"));
    assert_eq!(s(&t.artist), Some("Ada & The Engines"));
    assert_eq!(s(&t.album), Some("Analytical"));
    assert_eq!(s(&t.year), Some("1843"));
    assert_eq!(s(&t.track), Some("3/12"));
    assert_eq!(s(&t.genre), Some("Ambient"));
    assert!(t.cover.is_some());
    assert_eq!(s(&t.codec), Some("MP3"));
    assert_eq!(t.bitrate, 128);
    assert_eq!(t.sample_rate, 44100);
    assert_eq!(t.channels, 2);
    assert!((t.duration - (100 * 417 * 8) as f64 / 128000.0).abs() <= 0.01);
    assert_eq!(t.technical_line().as_deref(), Some("MP3 · 128 kbit/s · 44.1 kHz · stereo · 0:03"));
}

fn flac() {
    let t = read_fixture("waltz.flac");
    assert_eq!(s(&t.title), Some("Analytical Waltz"));
    assert_eq!(s(&t.artist), Some("Ada Lovelace"));
    assert_eq!(s(&t.track), Some("1"));
    assert_eq!(t.sample_rate, 48000);
    assert_eq!(t.bits_per_sample, 24);
    assert!((t.duration - 125.0).abs() <= 1e-9);
    assert!(t.cover.is_some());
    assert_eq!(t.technical_line().as_deref(), Some("FLAC · 48 kHz · 24-bit · stereo · 2:05"));
}

fn m4a() {
    let t = read_fixture("tide.m4a");
    assert_eq!(s(&t.title), Some("Morning Tide"));
    assert_eq!(s(&t.artist), Some("Grace"));
    assert_eq!(s(&t.track), Some("7/9"));
    assert_eq!(s(&t.codec), Some("AAC"));
    assert_eq!(t.sample_rate, 44100);
    assert!((t.duration - 215.5).abs() <= 1e-9);
    assert!(t.cover.is_some());
}

fn video() {
    let t = read_fixture("clip.mp4");
    assert_eq!(t.width, 1920);
    assert_eq!(t.height, 1080);
    assert_eq!(s(&t.codec), Some("H.264 / AAC"));
    assert_eq!(t.technical_line().as_deref(), Some("H.264 / AAC · 1920 × 1080 · 48 kHz · stereo · 0:12"));
}

fn durations() {
    assert_eq!(media_tags_format_duration(65.4), "1:05");
    assert_eq!(media_tags_format_duration(3723.0), "1:02:03");
    assert!(media_tags_read_file(b"tests/fixtures/preview/sample.csv").is_none());
}
