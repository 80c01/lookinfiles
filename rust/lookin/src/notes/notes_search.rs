//! How Ctrl+Shift+F searches the notes (notes/notes_search.rs,
//! project_search_show_notes()): the trash and notes.xml are skipped, a
//! Canvas note is searched in its text (not the XML of its page), each file
//! of the results shows as its note (title, notebook, type icon) and a result
//! opens as from the Notes page: a Canvas note in its Canvas view, the others
//! in an editor tab at the line.

use crate::canvas::canvas_view::canvas_view_open;
use crate::editor::editor::editor_open_at;
use crate::core::app_types::AppData;
use crate::glib::{self, Gboolean};
use crate::notes::notes_store::{notes_store_find_path, NoteItem, NotesManager};
use std::ffi::{c_char, c_int, CString};

use crate::notes::note_types::NOTE_TYPE_CANVAS;

type DescribeFunc =
    unsafe extern "C" fn(*mut AppData, *const c_char, *mut *mut c_char, *mut *mut c_char, *mut *mut c_char) -> Gboolean;
type OpenFunc = unsafe extern "C" fn(*mut AppData, *const c_char, c_int, c_int) -> Gboolean;

/// SearchArea (app_types.rs)
#[repr(C)]
pub struct SearchArea {
    exclude: *const c_char,
    xml_name: *const c_char,
    describe: Option<DescribeFunc>,
    open: Option<OpenFunc>,
}

// SAFETY: a static table of constant strings and functions
unsafe impl Sync for SearchArea {}

/// The notebook name and the note of path (copied: the notes may change
/// while they are used)
unsafe fn find(app: *mut AppData, path: *const c_char) -> Option<(CString, NoteItem)> {
    let mgr = ((*app).notes_mgr as *const NotesManager).as_ref()?;
    let (i, j) = notes_store_find_path(mgr, glib::cstr(path)?)?;
    let nb = &mgr.notebooks[i];
    Some((nb.name.clone(), (*nb.notes[j]).clone()))
}

unsafe extern "C" fn describe_note(app: *mut AppData, path: *const c_char, title: *mut *mut c_char,
                                   detail: *mut *mut c_char, icon_name: *mut *mut c_char) -> Gboolean {
    let Some((nb_name, note)) = find(app, path) else { return 0 };
    *title = glib::g_strdup(note.title.as_ptr());
    *detail = glib::g_strdup(nb_name.as_ptr());
    *icon_name = glib::g_strdup(if note.filename.is_empty() { path } else { note.filename.as_ptr() });
    1
}

unsafe extern "C" fn open_note(app: *mut AppData, path: *const c_char, line: c_int, column: c_int) -> Gboolean {
    let Some((_, note)) = find(app, path) else { return 0 };
    if note.type_ == NOTE_TYPE_CANVAS {
        canvas_view_open(app, note.path.as_ptr(), note.title.as_ptr());
    } else {
        editor_open_at(app, path, line, column);
    }
    1
}

static NOTES_AREA: SearchArea = SearchArea {
    exclude: c".trash/, notes.xml".as_ptr(),
    xml_name: c"page.xml".as_ptr(),
    describe: Some(describe_note),
    open: Some(open_note),
};

pub extern "C" fn notes_search_area() -> *const SearchArea {
    &NOTES_AREA
}
