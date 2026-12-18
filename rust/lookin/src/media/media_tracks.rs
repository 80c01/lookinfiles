//! Helpers of the audio and subtitle track menus (media/media_tracks.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib::printf_u;

/// Names muxers give tracks that have none: "Audio", "Subtitle"...
fn is_generic_title(title: &[u8]) -> bool {
    [&b"audio"[..], b"video", b"subtitle", b"subtitles", b"text"].iter().any(|g| title.eq_ignore_ascii_case(g))
}

/// The label of a track in its menu: its language and title when they
/// say something, else "Track <index + 1>"
pub fn media_track_label(language: Option<&[u8]>, title: Option<&[u8]>, index: u32) -> Vec<u8> {
    let language = language.filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case(b"und"));
    let title = title.filter(|t| !t.is_empty() && !is_generic_title(t));
    match (language, title) {
        (Some(l), Some(t)) if !l.eq_ignore_ascii_case(t) => [l, b" - ", t].concat(),
        (Some(l), _) => l.to_vec(),
        (None, Some(t)) => t.to_vec(),
        (None, None) => printf_u(&tr("Track %u"), &[index.wrapping_add(1)]),
    }
}

fn is_subtitle_ext(ext: &[u8]) -> bool {
    [&b"srt"[..], b"ass", b"ssa", b"vtt"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// The subtitle files of video_name among names, "<base>.<ext>" first
pub fn subtitle_files<'a>(video_name: &[u8], names: &[&'a [u8]]) -> Vec<&'a [u8]> {
    let base_len = match video_name.iter().rposition(|&c| c == b'.') {
        Some(d) if d > 0 => d,
        _ => video_name.len(),
    };
    let (mut exact, mut others) = (Vec::new(), Vec::new());
    if base_len == 0 {
        return exact;
    }
    let base = &video_name[..base_len];
    for &n in names {
        let Some(rest) = n.strip_prefix(base).and_then(|r| r.strip_prefix(b".")) else { continue };
        let ext = rest.iter().rposition(|&c| c == b'.').map_or(rest, |d| &rest[d + 1..]);
        if !is_subtitle_ext(ext) {
            continue;
        }
        if ext.len() == rest.len() {
            exact.push(n);
        } else {
            others.push(n);
        }
    }
    exact.sort();
    others.sort();
    exact.extend(others);
    exact
}
