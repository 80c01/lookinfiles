//! Note types of the notes view (notes/note_types.rs)

#![forbid(unsafe_code)]

use std::ffi::{c_int, CStr};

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

/// The type of a note file from its extension (plain text by default)
pub fn note_type_from_filename(filename: &[u8]) -> c_int {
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

/// Whether filename has the extension of a note type
pub fn note_type_has_note_ext(filename: &[u8]) -> bool {
    let ext = extension(filename);
    ext.eq_ignore_ascii_case(b"txt")
        || ext.eq_ignore_ascii_case(b"canvas")
        || ext_is(ext, &ORG_EXTS)
        || ext_is(ext, &MARKDOWN_EXTS)
}

/// The name of a type in notes.xml
pub fn note_type_to_str(t: c_int) -> &'static CStr {
    info(t).str
}

/// The type named str in notes.xml ("rich": Markdown), else the type of
/// filename
pub fn note_type_from_str(str: Option<&[u8]>, filename: &[u8]) -> c_int {
    if let Some(s) = str {
        if let Some(t) = TYPES.iter().position(|i| s.eq_ignore_ascii_case(i.str.to_bytes())) {
            return t as c_int;
        }
        if s.eq_ignore_ascii_case(b"rich") {
            return MARKDOWN;
        }
    }
    note_type_from_filename(filename)
}

/// The file extension of a type (with its dot)
pub fn note_type_ext(t: c_int) -> &'static CStr {
    info(t).ext
}

/// The name of a type shown to the user
pub fn note_type_name(t: c_int) -> &'static CStr {
    info(t).name
}

/// The badge of a type in the notes view ("" for plain text)
pub fn note_type_badge(t: c_int) -> &'static CStr {
    info(t).badge
}

/// The type of a badge (plain text for none or an unknown one)
pub fn note_type_from_badge(badge: &[u8]) -> c_int {
    if badge.is_empty() {
        return TEXT;
    }
    TYPES.iter().position(|i| i.badge.to_bytes() == badge).map_or(TEXT, |t| t as c_int)
}
