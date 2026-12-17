//! media_tags: ID3, FLAC, MP4 tags and audio details.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::media::media_tags::{media_tags_format_duration, media_tags_free, media_tags_read_file, media_tags_technical_line};
use std::ffi::{c_char, c_uint, c_void};

pub const SUITE: Suite = Suite {
    name: "media_tags",
    display: false,
    cases: &[("mp3", mp3), ("flac", flac), ("m4a", m4a), ("video", video), ("durations", durations)],
    ..Suite::BASE
};

/// MediaTags as src/media/media_tags.h declares it (the Rust keeps some
/// fields private)
#[repr(C)]
struct MediaTags {
    title: *mut c_char,
    artist: *mut c_char,
    album: *mut c_char,
    album_artist: *mut c_char,
    year: *mut c_char,
    track: *mut c_char,
    genre: *mut c_char,
    comment: *mut c_char,
    cover: *mut c_void,
    codec: *mut c_char,
    sample_rate: c_uint,
    channels: c_uint,
    bits_per_sample: c_uint,
    bitrate: c_uint,
    duration: f64,
    width: c_uint,
    height: c_uint,
}

/// The tags of a fixture, freed when dropped (g_autoptr)
struct Tags(*mut MediaTags);

impl Drop for Tags {
    fn drop(&mut self) {
        // SAFETY: tags read by media_tags_read_file()
        unsafe { media_tags_free(self.0.cast()) };
    }
}

impl std::ops::Deref for Tags {
    type Target = MediaTags;
    fn deref(&self) -> &MediaTags {
        // SAFETY: non-NULL tags of the header's layout
        unsafe { &*self.0 }
    }
}

impl Tags {
    fn technical_line(&self) -> Option<String> {
        // SAFETY: live tags; the line is g_malloc'd
        unsafe { owned(media_tags_technical_line(self.0.cast())) }
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of tags alive while compared
    unsafe { borrowed(p) }
}

fn read_fixture(name: &str) -> Tags {
    let path = cstr(&format!("tests/fixtures/preview/{name}"));
    // SAFETY: a C string; the result is NULL or new tags
    let t = unsafe { media_tags_read_file(path.as_ptr()) } as *mut MediaTags;
    assert!(!t.is_null());
    Tags(t)
}

fn mp3() {
    let t = read_fixture("song.mp3");
    assert_eq!(s(t.title), Some("Northern Lights"));
    assert_eq!(s(t.artist), Some("Ada & The Engines"));
    assert_eq!(s(t.album), Some("Analytical"));
    assert_eq!(s(t.year), Some("1843"));
    assert_eq!(s(t.track), Some("3/12"));
    assert_eq!(s(t.genre), Some("Ambient"));
    assert!(!t.cover.is_null());
    assert_eq!(s(t.codec), Some("MP3"));
    assert_eq!(t.bitrate, 128);
    assert_eq!(t.sample_rate, 44100);
    assert_eq!(t.channels, 2);
    assert!((t.duration - (100 * 417 * 8) as f64 / 128000.0).abs() <= 0.01);
    assert_eq!(t.technical_line().as_deref(), Some("MP3 · 128 kbit/s · 44.1 kHz · stereo · 0:03"));
}

fn flac() {
    let t = read_fixture("waltz.flac");
    assert_eq!(s(t.title), Some("Analytical Waltz"));
    assert_eq!(s(t.artist), Some("Ada Lovelace"));
    assert_eq!(s(t.track), Some("1"));
    assert_eq!(t.sample_rate, 48000);
    assert_eq!(t.bits_per_sample, 24);
    assert!((t.duration - 125.0).abs() <= 1e-9);
    assert!(!t.cover.is_null());
    assert_eq!(t.technical_line().as_deref(), Some("FLAC · 48 kHz · 24-bit · stereo · 2:05"));
}

fn m4a() {
    let t = read_fixture("tide.m4a");
    assert_eq!(s(t.title), Some("Morning Tide"));
    assert_eq!(s(t.artist), Some("Grace"));
    assert_eq!(s(t.track), Some("7/9"));
    assert_eq!(s(t.codec), Some("AAC"));
    assert_eq!(t.sample_rate, 44100);
    assert!((t.duration - 215.5).abs() <= 1e-9);
    assert!(!t.cover.is_null());
}

fn video() {
    let t = read_fixture("clip.mp4");
    assert_eq!(t.width, 1920);
    assert_eq!(t.height, 1080);
    assert_eq!(s(t.codec), Some("H.264 / AAC"));
    assert_eq!(t.technical_line().as_deref(), Some("H.264 / AAC · 1920 × 1080 · 48 kHz · stereo · 0:12"));
}

fn durations() {
    // SAFETY: g_malloc'd strings
    let (a, b) = unsafe { (owned(media_tags_format_duration(65.4)), owned(media_tags_format_duration(3723.0))) };
    assert_eq!(a.as_deref(), Some("1:05"));
    assert_eq!(b.as_deref(), Some("1:02:03"));
    // SAFETY: a C string
    assert!(unsafe { media_tags_read_file(c"tests/fixtures/preview/sample.csv".as_ptr()) }.is_null());
}
