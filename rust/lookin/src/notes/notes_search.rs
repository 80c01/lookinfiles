//! How Ctrl+Shift+F searches the notes (notes/notes_search.rs,
//! project_search_show_notes()): the trash and notes.xml are skipped, a
//! Canvas note is searched in its text (not the XML of its page), each file
//! of the results shows as its note (title, notebook, type icon) and a result
//! opens as from the Notes page: a Canvas note in its Canvas view, the others
//! in an editor tab at the line.

use crate::canvas::canvas_view::canvas_view_open;
use crate::editor::editor::editor_open_at;
use crate::core::app_types::{AppData, app_static, App};
use crate::notes::notes::notes_mgr_of;
use crate::notes::notes_store::{notes_store_find_path, NoteItem};
use crate::core::app_types::{AreaFile, SearchArea};
use std::ffi::{c_int, CStr, CString};

use crate::notes::note_types::NOTE_TYPE_CANVAS;

/// The notebook name and the note of path (copied: the notes may change
/// while they are used); `app` the application's data
fn find(app: App, path: &CStr) -> Option<(CString, NoteItem)> {
    // SAFETY: the application's data; its notes manager NULL or alive
    let mgr = unsafe { notes_mgr_of(app.as_raw()).as_ref() }?;
    let (i, j) = notes_store_find_path(mgr, path.to_bytes())?;
    let nb = &mgr.notebooks[i];
    Some((nb.name.clone(), (*nb.notes[j]).clone()))
}

fn describe_note(app: App, path: &CStr) -> Option<AreaFile> {
    let (nb_name, note) = find(app, path)?;
    let icon = if note.filename.is_empty() { path } else { note.filename.as_c_str() };
    Some(AreaFile { title: note.title.as_bytes().to_vec(), detail: nb_name.into_bytes(), icon: icon.to_bytes().to_vec() })
}

fn open_note(app: App, path: &CStr, line: c_int, column: c_int) -> bool {
    let Some((_, note)) = find(app, path) else { return false };
    // SAFETY: the application's data; C strings
    unsafe {
        if note.type_ == NOTE_TYPE_CANVAS {
            canvas_view_open(app.as_raw(), note.path.as_ptr(), note.title.as_ptr());
        } else {
            editor_open_at(app.as_raw(), path.as_ptr(), line, column);
        }
    }
    true
}

/// How Ctrl+Shift+F searches the notes of app (the application's data,
/// outliving its search pages)
pub fn notes_search_area(app: *mut AppData) -> SearchArea {
    SearchArea {
        exclude: b".trash/, notes.xml",
        xml_name: Some(b"page.xml"),
        describe: Some(std::rc::Rc::new(move |path| describe_note(app_static(app), path))),
        open: Some(std::rc::Rc::new(move |path, line, column| open_note(app_static(app), path, line, column))),
    }
}
