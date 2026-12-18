//! note_types: note type extensions, names and the strings stored in
//! notes.xml. Headless.

use crate::support::Suite;
use lookin::notes::note_types::*;
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "note_types",
    display: false,
    cases: &[("from_filename", from_filename), ("has_note_ext", has_note_ext), ("str", str), ("names", names)],
    ..Suite::BASE
};

// NoteType (notes/note_types.rs)
use lookin::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_COUNT, NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG,
                                NOTE_TYPE_TEXT};

fn b(s: Option<&str>) -> &[u8] {
    s.unwrap_or_default().as_bytes()
}

fn type_of(name: Option<&str>) -> c_int {
    note_type_from_filename(b(name))
}

fn has_ext(name: Option<&str>) -> bool {
    note_type_has_note_ext(b(name))
}

fn from_str(s: Option<&str>, name: Option<&str>) -> c_int {
    note_type_from_str(s.map(str::as_bytes), b(name))
}

fn from_badge(s: Option<&str>) -> c_int {
    note_type_from_badge(b(s))
}

fn text(s: &'static CStr) -> Option<&'static str> {
    s.to_str().ok()
}

fn from_filename() {
    assert_eq!(type_of(Some("a.org")), NOTE_TYPE_ORG);
    assert_eq!(type_of(Some("a.org_archive")), NOTE_TYPE_ORG);
    assert_eq!(type_of(Some("a.MD")), NOTE_TYPE_MARKDOWN);
    assert_eq!(type_of(Some("a.markdown")), NOTE_TYPE_MARKDOWN);
    assert_eq!(type_of(Some("a.txt")), NOTE_TYPE_TEXT);
    assert_eq!(type_of(Some("/n/Work/Plan.canvas")), NOTE_TYPE_CANVAS);
    assert_eq!(type_of(Some("dir.md/a")), NOTE_TYPE_TEXT);
    assert_eq!(type_of(Some(".md")), NOTE_TYPE_TEXT);
    assert_eq!(type_of(None), NOTE_TYPE_TEXT);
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
    for t in 0..(NOTE_TYPE_COUNT as c_int) {
        assert_eq!(note_type_from_str(Some(note_type_to_str(t).to_bytes()), b""), t);
        assert_eq!(note_type_from_badge(note_type_badge(t).to_bytes()), t);
    }
    assert_eq!(text(note_type_to_str(NOTE_TYPE_MARKDOWN)), Some("markdown"));
    // Former name of Markdown notes in notes.xml
    assert_eq!(from_str(Some("rich"), Some("x.txt")), NOTE_TYPE_MARKDOWN);
    assert_eq!(from_str(Some("nope"), Some("x.org")), NOTE_TYPE_ORG);
    assert_eq!(from_str(None, Some("x.md")), NOTE_TYPE_MARKDOWN);
    assert_eq!(from_badge(Some("nope")), NOTE_TYPE_TEXT);
    assert_eq!(from_badge(None), NOTE_TYPE_TEXT);
}

fn names() {
    assert_eq!(text(note_type_ext(NOTE_TYPE_MARKDOWN)), Some(".md"));
    assert_eq!(text(note_type_ext(NOTE_TYPE_ORG)), Some(".org"));
    assert_eq!(text(note_type_ext(NOTE_TYPE_TEXT)), Some(".txt"));
    assert_eq!(text(note_type_ext(NOTE_TYPE_CANVAS)), Some(".canvas"));
    assert_eq!(text(note_type_name(NOTE_TYPE_CANVAS)), Some("Canvas"));
    assert_eq!(text(note_type_name(NOTE_TYPE_MARKDOWN)), Some("Markdown"));
    assert_eq!(text(note_type_name(NOTE_TYPE_COUNT as c_int)), Some("Plain Text"));
    assert_eq!(text(note_type_badge(NOTE_TYPE_TEXT)), Some(""));
}
