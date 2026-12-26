//! Note types of the notes view (notes/note_types.rs)

#![forbid(unsafe_code)]

/// The format of a note
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NoteType {
    #[default]
    Text,
    Markdown,
    Org,
    Canvas,
}

pub const NOTE_TYPE_COUNT: usize = NoteType::ALL.len();

impl NoteType {
    pub const ALL: [NoteType; 4] = [NoteType::Text, NoteType::Markdown, NoteType::Org, NoteType::Canvas];
}

struct Info {
    str: &'static str,
    ext: &'static str,
    name: &'static str,
    badge: &'static str,
}

/// By NoteType
const TYPES: [Info; NOTE_TYPE_COUNT] = [
    Info { str: "text", ext: ".txt", name: "Plain Text", badge: "" },
    Info { str: "markdown", ext: ".md", name: "Markdown", badge: "md" },
    Info { str: "org", ext: ".org", name: "Org-mode", badge: "org" },
    Info { str: "canvas", ext: ".canvas", name: "Canvas", badge: "canvas" },
];

const ORG_EXTS: [&[u8]; 2] = [b"org", b"org_archive"];
const MARKDOWN_EXTS: [&[u8]; 4] = [b"md", b"markdown", b"mdown", b"mkd"];

impl NoteType {
    fn info(self) -> &'static Info {
        &TYPES[self as usize]
    }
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
pub fn note_type_from_filename(filename: &[u8]) -> NoteType {
    let ext = extension(filename);
    if ext_is(ext, &ORG_EXTS) {
        NoteType::Org
    } else if ext_is(ext, &MARKDOWN_EXTS) {
        NoteType::Markdown
    } else if ext.eq_ignore_ascii_case(b"canvas") {
        NoteType::Canvas
    } else {
        NoteType::Text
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

impl NoteType {
    /// The name of a type in notes.xml
    pub fn to_str(self) -> &'static str {
        self.info().str
    }
}

/// The type named str in notes.xml ("rich": Markdown), else the type of
/// filename
pub fn note_type_from_str(str: Option<&[u8]>, filename: &[u8]) -> NoteType {
    if let Some(s) = str {
        if let Some(t) = NoteType::ALL.into_iter().find(|&t| s.eq_ignore_ascii_case(t.info().str.as_bytes())) {
            return t;
        }
        if s.eq_ignore_ascii_case(b"rich") {
            return NoteType::Markdown;
        }
    }
    note_type_from_filename(filename)
}

impl NoteType {
    /// The file extension of a type (with its dot)
    pub fn ext(self) -> &'static str {
        self.info().ext
    }

    /// The name of a type shown to the user
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// The badge of a type in the notes view ("" for plain text)
    pub fn badge(self) -> &'static str {
        self.info().badge
    }
}

/// The type of a badge (plain text for none or an unknown one)
pub fn note_type_from_badge(badge: &[u8]) -> NoteType {
    if badge.is_empty() {
        return NoteType::Text;
    }
    NoteType::ALL.into_iter().find(|&t| t.info().badge.as_bytes() == badge).unwrap_or(NoteType::Text)
}
