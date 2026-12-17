//! notes_search: the area's exclusions and the Canvas page's name, a note's
//! file described as its note (title, notebook, icon from the file name or
//! the path), a file that is no note left alone by describe() and open(), a
//! file of a Canvas note opened, no manager.

use crate::support::{borrowed, owned, Suite};
use glib::ffi::{g_free, g_list_append, g_malloc0, g_strdup};
use lookin::core::app_types::AppData;
use lookin::notes::notes_search::notes_search_area;
use lookin::notes::notes_store::{note_item_new, notebook_item_new, notes_store_free, NotesManager};
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "notes_search",
    display: false,
    cases: &[("area", area), ("describe", describe)],
    ..Suite::BASE
};

// NOTE_TYPE_* (src/notes/note_types.h)
const NOTE_TYPE_MARKDOWN: c_int = 1;
const NOTE_TYPE_CANVAS: c_int = 3;

type DescribeFunc =
    unsafe extern "C" fn(*mut AppData, *const c_char, *mut *mut c_char, *mut *mut c_char, *mut *mut c_char) -> c_int;
type OpenFunc = unsafe extern "C" fn(*mut AppData, *const c_char, c_int, c_int) -> c_int;

/// SearchArea (src/core/app_types.h): its fields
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
    // SAFETY: a manager and an AppData built as the C test did (g_new0),
    // freed at the end; the strings are C literals
    unsafe {
        let m = g_malloc0(std::mem::size_of::<NotesManager>()) as *mut NotesManager;
        (*m).root = g_strdup(c"/n".as_ptr());
        let nb = notebook_item_new(c"Work".as_ptr(), c"book".as_ptr(), c"/n/Work".as_ptr());
        (*nb).notes = g_list_append(
            (*nb).notes.cast(),
            note_item_new(c"Plan.md".as_ptr(), c"Plan <1>".as_ptr(), c"/n/Work/Plan.md".as_ptr(), NOTE_TYPE_MARKDOWN).cast(),
        )
        .cast();
        (*nb).notes = g_list_append(
            (*nb).notes.cast(),
            note_item_new(null(), c"Board".as_ptr(), c"/n/Work/Board.canvas".as_ptr(), NOTE_TYPE_CANVAS).cast(),
        )
        .cast();
        (*m).notebooks = g_list_append((*m).notebooks.cast(), nb.cast()).cast();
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
        notes_store_free(m);
    }
}
