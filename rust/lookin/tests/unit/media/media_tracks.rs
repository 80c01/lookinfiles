//! media_tracks: track labels, subtitle files.

use crate::support::Suite;
use lookin::media::media_tracks::{media_track_label, subtitle_files as files};

pub const SUITE: Suite = Suite {
    name: "media_tracks",
    display: false,
    cases: &[("label", label), ("subtitle_files", subtitle_files)],
    ..Suite::BASE
};

fn check_label(language: Option<&str>, title: Option<&str>, index: u32, expected: &str) {
    let label = media_track_label(language.map(str::as_bytes), title.map(str::as_bytes), index);
    assert_eq!(String::from_utf8(label).unwrap(), expected);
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
    let names: Vec<&[u8]> = names.iter().map(|n| n.as_bytes()).collect();
    files(video.as_bytes(), &names).iter().map(|n| String::from_utf8(n.to_vec()).unwrap()).collect()
}

fn subtitle_files() {
    let names = [
        "Movie.mkv",
        "Movie.srt",
        "Movie.fr.srt",
        "Movie.en.ASS",
        "Movie.en.idx",
        "Movie 2.srt",
        "Moviesrt",
        "Other.srt",
        "Movie.vtt",
        "Movie.mkv.srt",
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
