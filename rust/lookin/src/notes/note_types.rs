//! Note types of the notes view (src/notes/note_types.h)

use crate::glib::{cstr, Gboolean};
use std::ffi::{c_char, c_int, CStr};

/// NoteType
pub const NOTE_TYPE_TEXT: c_int = 0;
pub const NOTE_TYPE_MARKDOWN: c_int = 1;
pub const NOTE_TYPE_ORG: c_int = 2;
pub const NOTE_TYPE_CANVAS: c_int = 3;
pub const NOTE_TYPE_COUNT: usize = 4;

const TEXT: c_int = 0;
const MARKDOWN: c_int = 1;
const ORG: c_int = 2;
const CANVAS: c_int = 3;

struct Info {
    str: &'static CStr,
    ext: &'static CStr,
    name: &'static CStr,
    badge: &'static CStr,
}

const TYPES: [Info; 4] = [
    Info { str: c"text", ext: c".txt", name: c"Plain Text", badge: c"" },
    Info { str: c"markdown", ext: c".md", name: c"Markdown", badge: c"md" },
    Info { str: c"org", ext: c".org", name: c"Org-mode", badge: c"org" },
    Info { str: c"canvas", ext: c".canvas", name: c"Canvas", badge: c"canvas" },
];

const ORG_EXTS: [&[u8]; 2] = [b"org", b"org_archive"];
const MARKDOWN_EXTS: [&[u8]; 4] = [b"md", b"markdown", b"mdown", b"mkd"];

fn info(t: c_int) -> &'static Info {
    &TYPES[if (0..4).contains(&t) { t as usize } else { 0 }]
}

/// Extension after the last dot of the base name, "" if none
fn extension(filename: &[u8]) -> &[u8] {
    let base = filename.iter().rposition(|&c| c == b'/').map_or(filename, |s| &filename[s + 1..]);
    match base.iter().rposition(|&c| c == b'.') {
        Some(d) if d > 0 => &base[d + 1..],
        _ => b"",
    }
}

fn ext_is(ext: &[u8], list: &[&[u8]]) -> bool {
    list.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

pub fn from_filename(filename: &[u8]) -> c_int {
    let ext = extension(filename);
    if ext_is(ext, &ORG_EXTS) {
        ORG
    } else if ext_is(ext, &MARKDOWN_EXTS) {
        MARKDOWN
    } else if ext.eq_ignore_ascii_case(b"canvas") {
        CANVAS
    } else {
        TEXT
    }
}

/// # Safety
/// `filename` is NULL or a C string.
pub unsafe extern "C" fn note_type_from_filename(filename: *const c_char) -> c_int {
    from_filename(cstr(filename).unwrap_or_default())
}

/// # Safety
/// `filename` is NULL or a C string.
pub unsafe extern "C" fn note_type_has_note_ext(filename: *const c_char) -> Gboolean {
    let ext = extension(cstr(filename).unwrap_or_default());
    (ext.eq_ignore_ascii_case(b"txt") || ext.eq_ignore_ascii_case(b"canvas") || ext_is(ext, &ORG_EXTS) || ext_is(ext, &MARKDOWN_EXTS)) as Gboolean
}

pub extern "C" fn note_type_to_str(t: c_int) -> *const c_char {
    info(t).str.as_ptr()
}

/// # Safety
/// `str` and `filename` are NULL or C strings.
pub unsafe extern "C" fn note_type_from_str(str: *const c_char, filename: *const c_char) -> c_int {
    if let Some(s) = cstr(str) {
        if let Some(t) = TYPES.iter().position(|i| s.eq_ignore_ascii_case(i.str.to_bytes())) {
            return t as c_int;
        }
        if s.eq_ignore_ascii_case(b"rich") {
            return MARKDOWN;
        }
    }
    note_type_from_filename(filename)
}

pub extern "C" fn note_type_ext(t: c_int) -> *const c_char {
    info(t).ext.as_ptr()
}

pub extern "C" fn note_type_name(t: c_int) -> *const c_char {
    info(t).name.as_ptr()
}

pub extern "C" fn note_type_badge(t: c_int) -> *const c_char {
    info(t).badge.as_ptr()
}

/// # Safety
/// `badge` is NULL or a C string.
pub unsafe extern "C" fn note_type_from_badge(badge: *const c_char) -> c_int {
    match cstr(badge) {
        Some(b) if !b.is_empty() => TYPES.iter().position(|i| i.badge.to_bytes() == b).map_or(TEXT, |t| t as c_int),
        _ => TEXT,
    }
}
