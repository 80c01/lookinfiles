//! Helpers of the audio and subtitle track menus (src/media/media_tracks.h)

use crate::gettext::tr;
use crate::glib::{self, cstr, strdup};
use std::ffi::{c_char, c_uint};

extern "C" {
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
}

/// Names muxers give tracks that have none: "Audio", "Subtitle"...
fn is_generic_title(title: &[u8]) -> bool {
    [&b"audio"[..], b"video", b"subtitle", b"subtitles", b"text"].iter().any(|g| title.eq_ignore_ascii_case(g))
}

/// # Safety
/// `language` and `title` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn media_track_label(language: *const c_char, title: *const c_char, index: c_uint) -> *mut c_char {
    let language = cstr(language).filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case(b"und"));
    let title = cstr(title).filter(|t| !t.is_empty() && !is_generic_title(t));
    match (language, title) {
        (Some(l), Some(t)) if !l.eq_ignore_ascii_case(t) => strdup(&[l, b" - ", t].concat()),
        (Some(l), _) => strdup(l),
        (None, Some(t)) => strdup(t),
        (None, None) => g_strdup_printf(tr("Track %u").as_ptr(), index.wrapping_add(1)),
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

/// # Safety
/// `video_name` is NULL or a C string; `names` is NULL or a NULL-terminated
/// array of C strings.
#[no_mangle]
pub unsafe extern "C" fn media_subtitle_files(video_name: *const c_char, names: *const *const c_char) -> *mut *mut c_char {
    let mut list = Vec::new();
    if !names.is_null() {
        let mut i = 0;
        while let Some(n) = cstr(*names.add(i)) {
            list.push(n);
            i += 1;
        }
    }
    glib::strv(&subtitle_files(cstr(video_name).unwrap_or_default(), &list))
}
