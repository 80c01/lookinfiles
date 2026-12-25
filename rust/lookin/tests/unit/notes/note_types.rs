//! note_types: note type extensions, names and the strings stored in
//! notes.xml. Headless.

use crate::support::Suite;
use lookin::notes::note_types::NoteType;
use lookin::notes::note_types::*;
use std::ffi::CStr;

pub const SUITE: Suite = Suite {
    name: "note_types",
    display: false,
    cases: &[("from_filename", from_filename), ("has_note_ext", has_note_ext), ("str", str), ("names", names)],
    ..Suite::BASE
};

// NoteType (notes/note_types.rs)

fn b(s: Option<&str>) -> &[u8] {
    s.unwrap_or_default().as_bytes()
}

fn type_of(name: Option<&str>) -> NoteType {
    note_type_from_filename(b(name))
}

fn has_ext(name: Option<&str>) -> bool {
    note_type_has_note_ext(b(name))
}

fn from_str(s: Option<&str>, name: Option<&str>) -> NoteType {
    note_type_from_str(s.map(str::as_bytes), b(name))
}

fn from_badge(s: Option<&str>) -> NoteType {
    note_type_from_badge(b(s))
}

fn text(s: &'static CStr) -> Option<&'static str> {
    s.to_str().ok()
}

fn from_filename() {
    assert_eq!(type_of(Some("a.org")), NoteType::Org);
    assert_eq!(type_of(Some("a.org_archive")), NoteType::Org);
    assert_eq!(type_of(Some("a.MD")), NoteType::Markdown);
    assert_eq!(type_of(Some("a.markdown")), NoteType::Markdown);
    assert_eq!(type_of(Some("a.txt")), NoteType::Text);
    assert_eq!(type_of(Some("/n/Work/Plan.canvas")), NoteType::Canvas);
    assert_eq!(type_of(Some("dir.md/a")), NoteType::Text);
    assert_eq!(type_of(Some(".md")), NoteType::Text);
    assert_eq!(type_of(None), NoteType::Text);
}

fn has_note_ext() {
    assert!(has_ext(Some("a.txt")));
    assert!(has_ext(Some("a.mkd")));
    assert!(has_ext(Some("a.org")));
    assert!(has_ext(Some("a.canvas")));
    assert!(!has_ext(Some("a.c")));
    assert!(!has_ext(Some("Notes")));
    assert!(!has_ext(None));
}

fn str() {
    for t in NoteType::ALL {
        assert_eq!(note_type_from_str(Some(note_type_to_str(t).to_bytes()), b""), t);
        assert_eq!(note_type_from_badge(note_type_badge(t).to_bytes()), t);
    }
    assert_eq!(text(note_type_to_str(NoteType::Markdown)), Some("markdown"));
    // Former name of Markdown notes in notes.xml
    assert_eq!(from_str(Some("rich"), Some("x.txt")), NoteType::Markdown);
    assert_eq!(from_str(Some("nope"), Some("x.org")), NoteType::Org);
    assert_eq!(from_str(None, Some("x.md")), NoteType::Markdown);
    assert_eq!(from_badge(Some("nope")), NoteType::Text);
    assert_eq!(from_badge(None), NoteType::Text);
}

fn names() {
    assert_eq!(text(note_type_ext(NoteType::Markdown)), Some(".md"));
    assert_eq!(text(note_type_ext(NoteType::Org)), Some(".org"));
    assert_eq!(text(note_type_ext(NoteType::Text)), Some(".txt"));
    assert_eq!(text(note_type_ext(NoteType::Canvas)), Some(".canvas"));
    assert_eq!(text(note_type_name(NoteType::Canvas)), Some("Canvas"));
    assert_eq!(text(note_type_name(NoteType::Markdown)), Some("Markdown"));
    assert_eq!(text(note_type_name(NoteType::Text)), Some("Plain Text"));
    assert_eq!(text(note_type_badge(NoteType::Text)), Some(""));
}
