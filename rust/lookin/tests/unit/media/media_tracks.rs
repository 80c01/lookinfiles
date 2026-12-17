//! media_tracks: track labels, subtitle files.

use crate::support::{cstr, owned, strv, CStrv, Suite};
use lookin::media::media_tracks::{media_subtitle_files, media_track_label};
use std::ffi::CString;

pub const SUITE: Suite = Suite {
    name: "media_tracks",
    display: false,
    cases: &[("label", label), ("subtitle_files", subtitle_files)],
    ..Suite::BASE
};

fn opt(s: Option<&str>) -> Option<CString> {
    s.map(cstr)
}

fn check_label(language: Option<&str>, title: Option<&str>, index: u32, expected: &str) {
    let (l, t) = (opt(language), opt(title));
    let p = |c: &Option<CString>| c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
    // SAFETY: NULL or C strings; the label is g_malloc'd
    let label = unsafe { owned(media_track_label(p(&l), p(&t), index)) };
    assert_eq!(label.as_deref(), Some(expected));
}

fn label() {
    check_label(Some("English"), None, 0, "English");
    check_label(Some("English"), Some("Commentary"), 1, "English - Commentary");
    check_label(Some("English"), Some("english"), 1, "English");
    check_label(Some("und"), Some("Director"), 2, "Director");
    check_label(Some(""), Some(""), 2, "Track 3");
    check_label(None, None, 0, "Track 1");
    check_label(Some("French"), Some("Audio"), 1, "French");
    check_label(None, Some("Subtitle"), 0, "Track 1");
}

fn subtitles(video: &str, names: &[&str]) -> Vec<String> {
    let (v, n) = (cstr(video), CStrv::new(names));
    // SAFETY: a C string and a NULL-terminated array; the result is a strv
    unsafe { strv(media_subtitle_files(v.as_ptr(), n.as_ptr())) }
}

fn subtitle_files() {
    let names = [
        "Movie.mkv", "Movie.srt", "Movie.fr.srt", "Movie.en.ASS", "Movie.en.idx", "Movie 2.srt", "Moviesrt", "Other.srt",
        "Movie.vtt", "Movie.mkv.srt",
    ];
    let subs = subtitles("Movie.mkv", &names);
    let expected = ["Movie.srt", "Movie.vtt", "Movie.en.ASS", "Movie.fr.srt", "Movie.mkv.srt"];
    assert_eq!(subs.len(), expected.len());
    for (i, e) in expected.iter().enumerate() {
        assert_eq!(subs[i], *e);
    }

    let subs = subtitles("Movie.mkv", &["a.txt"]);
    assert_eq!(subs.len(), 0);

    let subs = subtitles("clip", &["clip.srt"]);
    assert_eq!(subs[0], "clip.srt");
}
