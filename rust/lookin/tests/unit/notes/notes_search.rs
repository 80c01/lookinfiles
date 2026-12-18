//! notes_search: the area's exclusions and the Canvas page's name, a note's
//! file described as its note (title, notebook, icon from the file name or
//! the path), a file that is no note left alone by describe() and open(), a
//! file of a Canvas note opened, no manager.

use crate::support::{borrowed, owned, Suite};
use glib::ffi::{g_free, g_malloc0};
use lookin::core::app_types::AppData;
use lookin::notes::notes_search::notes_search_area;
use lookin::notes::notes_store::{NoteItem, NotebookItem, NotesManager};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "notes_search",
    display: false,
    cases: &[("area", area), ("describe", describe)],
    ..Suite::BASE
};

// NOTE_TYPE_* (notes/note_types.rs)
use lookin::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_MARKDOWN};

type DescribeFunc =
    unsafe extern "C" fn(*mut AppData, *const c_char, *mut *mut c_char, *mut *mut c_char, *mut *mut c_char) -> c_int;
type OpenFunc = unsafe extern "C" fn(*mut AppData, *const c_char, c_int, c_int) -> c_int;

/// SearchArea (core/app_types.rs): its fields
#[repr(C)]
struct Area {
    exclude: *const c_char,
    xml_name: *const c_char,
    describe: Option<DescribeFunc>,
    open: Option<OpenFunc>,
}

fn the_area() -> &'static Area {
    // SAFETY: a static SearchArea, laid out as Area
    unsafe { &*(notes_search_area() as *const Area) }
}

fn area() {
    let a = the_area();
    assert!(std::ptr::eq(a, the_area()));
    // SAFETY: static strings
    unsafe {
        assert_eq!(borrowed(a.exclude), Some(".trash/, notes.xml"));
        assert_eq!(borrowed(a.xml_name), Some("page.xml"));
    }
    assert!(a.describe.is_some());
    assert!(a.open.is_some());
}

fn describe() {
    let a = the_area();
    let (desc, open) = (a.describe.unwrap(), a.open.unwrap());
    let mut nb = NotebookItem::new(b"Work", Some(b"book"), b"/n/Work");
    nb.notes.push(NoteItem::new(b"Plan.md", b"Plan <1>", b"/n/Work/Plan.md", NOTE_TYPE_MARKDOWN));
    nb.notes.push(NoteItem::new(b"", b"Board", b"/n/Work/Board.canvas", NOTE_TYPE_CANVAS));
    let mut mgr = Box::new(NotesManager { root: c"/n".to_owned(), ..NotesManager::default() });
    mgr.notebooks.push(nb);
    let m = Box::into_raw(mgr);
    // SAFETY: a manager and an AppData built as the C test did (g_new0),
    // freed at the end; the strings are C literals
    unsafe {
        let app = g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).notes_mgr = m.cast();
        let (mut title, mut detail, mut icon): (*mut c_char, *mut c_char, *mut c_char) = (null_mut(), null_mut(), null_mut());
        assert!(desc(app, c"/n/Work/Plan.md".as_ptr(), &mut title, &mut detail, &mut icon) != 0);
        assert_eq!(owned(title).as_deref(), Some("Plan <1>"));
        assert_eq!(owned(detail).as_deref(), Some("Work"));
        assert_eq!(owned(icon).as_deref(), Some("Plan.md"));
        assert!(desc(app, c"/n/Work/Board.canvas".as_ptr(), &mut title, &mut detail, &mut icon) != 0);
        assert_eq!(borrowed(icon), Some("/n/Work/Board.canvas")); // no file name: the path
        g_free(title.cast());
        g_free(detail.cast());
        g_free(icon.cast());
        let unset = c"unset";
        title = unset.as_ptr() as *mut c_char;
        assert!(desc(app, c"/n/Work".as_ptr(), &mut title, &mut detail, &mut icon) == 0);
        assert!(desc(app, c"/elsewhere.md".as_ptr(), &mut title, &mut detail, &mut icon) == 0);
        assert!(open(app, c"/elsewhere.md".as_ptr(), 3, 0) == 0);
        // a Canvas note opens in its view (none here: no editor notebook)
        assert!(open(app, c"/n/Work/Board.canvas/page.xml".as_ptr(), 3, 0) != 0);
        assert_eq!(borrowed(title), Some("unset"));
        (*app).notes_mgr = null_mut();
        assert!(desc(app, c"/n/Work/Plan.md".as_ptr(), &mut title, &mut detail, &mut icon) == 0);
        assert!(open(app, c"/n/Work/Plan.md".as_ptr(), 3, 0) == 0);
        g_free(app.cast());
        drop(Box::from_raw(m));
    }
}
