//! notes_search: the area's exclusions and the Canvas page's name, a note's
//! file described as its note (title, notebook, icon from the file name or
//! the path), a file that is no note left alone by describe() and open(), a
//! file of a Canvas note opened, no manager.

use crate::support::Suite;
use glib::ffi::{g_free, g_malloc0};
use lookin::core::app_types::AppData;
use lookin::notes::notes_search::notes_search_area;
use lookin::notes::notes_store::{NoteItem, NotebookItem, NotesManager};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "notes_search",
    display: false,
    cases: &[("area", area), ("describe", describe)],
    ..Suite::BASE
};

// NOTE_TYPE_* (notes/note_types.rs)
use lookin::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_MARKDOWN};

fn area() {
    let a = notes_search_area(null_mut());
    assert_eq!(a.exclude, b".trash/, notes.xml");
    assert_eq!(a.xml_name, Some(&b"page.xml"[..]));
    assert!(a.describe.is_some());
    assert!(a.open.is_some());
}

fn describe() {
    let a0 = notes_search_area(null_mut());
    assert!(a0.describe.is_some());
    let mut nb = NotebookItem::new(b"Work", Some(b"book"), b"/n/Work");
    nb.notes.push(NoteItem::new(b"Plan.md", b"Plan <1>", b"/n/Work/Plan.md", NOTE_TYPE_MARKDOWN));
    nb.notes.push(NoteItem::new(b"", b"Board", b"/n/Work/Board.canvas", NOTE_TYPE_CANVAS));
    let mut mgr = Box::new(NotesManager { root: c"/n".to_owned(), ..NotesManager::default() });
    mgr.notebooks.push(nb);
    let m = Box::into_raw(mgr);
    // SAFETY: a manager and an AppData built as the C test did (g_new0),
    // freed at the end
    unsafe {
        let app = g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).notes_mgr = m.cast();
        let a = notes_search_area(app);
        let (desc, open) = (a.describe.unwrap(), a.open.unwrap());
        let f = desc(c"/n/Work/Plan.md").expect("a note");
        assert_eq!(f.title, b"Plan <1>");
        assert_eq!(f.detail, b"Work");
        assert_eq!(f.icon, b"Plan.md");
        let f = desc(c"/n/Work/Board.canvas").expect("a note");
        assert_eq!(f.icon, b"/n/Work/Board.canvas"); // no file name: the path
        assert!(desc(c"/n/Work").is_none());
        assert!(desc(c"/elsewhere.md").is_none());
        assert!(!open(c"/elsewhere.md", 3, 0));
        // a Canvas note opens in its view (none here: no editor notebook)
        assert!(open(c"/n/Work/Board.canvas/page.xml", 3, 0));
        (*app).notes_mgr = null_mut();
        assert!(desc(c"/n/Work/Plan.md").is_none());
        assert!(!open(c"/n/Work/Plan.md", 3, 0));
        g_free(app.cast());
        drop(Box::from_raw(m));
    }
}
