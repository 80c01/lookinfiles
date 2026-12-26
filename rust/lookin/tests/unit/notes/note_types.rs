//! note_types: note type extensions, names and the strings stored in
//! notes.xml. Headless.

use crate::support::Suite;
use lookin::notes::note_types::NoteType;
use lookin::notes::note_types::*;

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

fn text(s: &'static str) -> Option<&'static str> {
    Some(s)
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
        assert_eq!(note_type_from_str(Some(t.to_str().as_bytes()), b""), t);
        assert_eq!(note_type_from_badge(t.badge().as_bytes()), t);
    }
    assert_eq!(text(NoteType::Markdown.to_str()), Some("markdown"));
    // Former name of Markdown notes in notes.xml
    assert_eq!(from_str(Some("rich"), Some("x.txt")), NoteType::Markdown);
    assert_eq!(from_str(Some("nope"), Some("x.org")), NoteType::Org);
    assert_eq!(from_str(None, Some("x.md")), NoteType::Markdown);
    assert_eq!(from_badge(Some("nope")), NoteType::Text);
    assert_eq!(from_badge(None), NoteType::Text);
}

fn names() {
    assert_eq!(text(NoteType::Markdown.ext()), Some(".md"));
    assert_eq!(text(NoteType::Org.ext()), Some(".org"));
    assert_eq!(text(NoteType::Text.ext()), Some(".txt"));
    assert_eq!(text(NoteType::Canvas.ext()), Some(".canvas"));
    assert_eq!(text(NoteType::Canvas.name()), Some("Canvas"));
    assert_eq!(text(NoteType::Markdown.name()), Some("Markdown"));
    assert_eq!(text(NoteType::Text.name()), Some("Plain Text"));
    assert_eq!(text(NoteType::Text.badge()), Some(""));
}
