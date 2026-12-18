//! note_types: note type extensions, names and the strings stored in
//! notes.xml. Headless.

use crate::support::{borrowed, cstr, Suite};
use lookin::notes::note_types::*;
use std::ffi::{c_char, c_int, CString};

pub const SUITE: Suite = Suite {
    name: "note_types",
    display: false,
    cases: &[("from_filename", from_filename), ("has_note_ext", has_note_ext), ("str", str), ("names", names)],
    ..Suite::BASE
};

// NoteType (src/notes/note_types.h)
use lookin::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_COUNT, NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG,
                                NOTE_TYPE_TEXT};

fn c(s: Option<&str>) -> Option<CString> {
    s.map(cstr)
}

fn p(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(std::ptr::null(), |s| s.as_ptr())
}

fn type_of(name: Option<&str>) -> c_int {
    let n = c(name);
    // SAFETY: NULL or a C string
    unsafe { note_type_from_filename(p(&n)) }
}

fn has_ext(name: Option<&str>) -> bool {
    let n = c(name);
    // SAFETY: NULL or a C string
    unsafe { note_type_has_note_ext(p(&n)) != 0 }
}

fn from_str(s: Option<&str>, name: Option<&str>) -> c_int {
    let (s, n) = (c(s), c(name));
    // SAFETY: NULL or C strings
    unsafe { note_type_from_str(p(&s), p(&n)) }
}

fn from_badge(s: Option<&str>) -> c_int {
    let s = c(s);
    // SAFETY: NULL or a C string
    unsafe { note_type_from_badge(p(&s)) }
}

fn text(s: *const c_char) -> Option<&'static str> {
    // SAFETY: the module's static strings
    unsafe { borrowed(s) }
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
        // SAFETY: the module's static strings passed back
        unsafe {
            assert_eq!(note_type_from_str(note_type_to_str(t), std::ptr::null()), t);
            assert_eq!(note_type_from_badge(note_type_badge(t)), t);
        }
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
