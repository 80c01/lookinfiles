//! How Ctrl+Shift+F searches the notes (src/notes/notes_search.h,
//! project_search_show_notes()): the trash and notes.xml are skipped, a
//! Canvas note is searched in its text (not the XML of its page), each file
//! of the results shows as its note (title, notebook, type icon) and a result
//! opens as from the Notes page: a Canvas note in its Canvas view, the others
//! in an editor tab at the line.

use crate::canvas::canvas_view::canvas_view_open;
use crate::editor::editor::editor_open_at;
use crate::core::app_types::AppData;
use crate::glib::{self, Gboolean};
use crate::notes::notes_store::{notes_store_find_path, NoteItem, NotebookItem, NotesManager};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

/// NOTE_TYPE_CANVAS (note_types.h)
const NOTE_TYPE_CANVAS: c_int = 3;

type DescribeFunc =
    unsafe extern "C" fn(*mut AppData, *const c_char, *mut *mut c_char, *mut *mut c_char, *mut *mut c_char) -> Gboolean;
type OpenFunc = unsafe extern "C" fn(*mut AppData, *const c_char, c_int, c_int) -> Gboolean;

/// SearchArea (app_types.h)
#[repr(C)]
pub struct SearchArea {
    exclude: *const c_char,
    xml_name: *const c_char,
    describe: Option<DescribeFunc>,
    open: Option<OpenFunc>,
}

// SAFETY: a static table of constant strings and functions
unsafe impl Sync for SearchArea {}

unsafe extern "C" fn describe_note(app: *mut AppData, path: *const c_char, title: *mut *mut c_char,
                                   detail: *mut *mut c_char, icon_name: *mut *mut c_char) -> Gboolean {
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    if notes_store_find_path((*app).notes_mgr as *const NotesManager, path, &mut nb, &mut note) == 0 {
        return 0;
    }
    *title = glib::g_strdup((*note).title);
    *detail = glib::g_strdup((*nb).name);
    *icon_name = glib::g_strdup(if (*note).filename.is_null() { path } else { (*note).filename });
    1
}

unsafe extern "C" fn open_note(app: *mut AppData, path: *const c_char, line: c_int, column: c_int) -> Gboolean {
    let mut note: *mut NoteItem = null_mut();
    if notes_store_find_path((*app).notes_mgr as *const NotesManager, path, null_mut(), &mut note) == 0 {
        return 0;
    }
    if (*note).type_ == NOTE_TYPE_CANVAS {
        canvas_view_open(app, (*note).path, (*note).title);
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

#[no_mangle]
pub extern "C" fn notes_search_area() -> *const SearchArea {
    &NOTES_AREA
}
