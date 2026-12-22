//! notes_search: the area's exclusions and the Canvas page's name, a note's
//! file described as its note (title, notebook, icon from the file name or
//! the path), a file that is no note left alone by describe() and open(), a
//! file of a Canvas note opened, no manager.

use lookin::core::app_types::app_static;
use crate::support::Suite;
use lookin::notes::notes::notes_mgr_replace;
use lookin::notes::notes_search::notes_search_area;
use lookin::notes::notes_store::{NoteItem, NotebookItem, NotesManager};

pub const SUITE: Suite = Suite {
    name: "notes_search",
    display: false,
    cases: &[("area", area), ("describe", describe)],
    ..Suite::BASE
};

// NOTE_TYPE_* (notes/note_types.rs)
use lookin::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_MARKDOWN};

fn area() {
    let a = notes_search_area(app_static(crate::support::app::app_new()));
    assert_eq!(a.exclude, b".trash/, notes.xml");
    assert_eq!(a.xml_name, Some(&b"page.xml"[..]));
    assert!(a.describe.is_some());
    assert!(a.open.is_some());
}

fn describe() {
    let a0 = notes_search_area(app_static(crate::support::app::app_new()));
    assert!(a0.describe.is_some());
    let mut nb = NotebookItem::new(b"Work", Some(b"book"), b"/n/Work");
    nb.notes.push(NoteItem::new(b"Plan.md", b"Plan <1>", b"/n/Work/Plan.md", NOTE_TYPE_MARKDOWN));
    nb.notes.push(NoteItem::new(b"", b"Board", b"/n/Work/Board.canvas", NOTE_TYPE_CANVAS));
    let mut mgr = Box::new(NotesManager { root: c"/n".to_owned(), ..NotesManager::default() });
    mgr.notebooks.push(nb);
    {
        let app = crate::support::app::app_new();
        assert!(notes_mgr_replace(app_static(app), Some(mgr)).is_none());
        let a = notes_search_area(app_static(app));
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
        let m = notes_mgr_replace(app_static(app), None).expect("the manager");
        assert!(desc(c"/n/Work/Plan.md").is_none());
        assert!(!open(c"/n/Work/Plan.md", 3, 0));
        drop(m);
    }
}
