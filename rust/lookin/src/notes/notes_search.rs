//! How Ctrl+Shift+F searches the notes (notes/notes_search.rs,
//! project_search_show_notes()): the trash and notes.xml are skipped, a
//! Canvas note is searched in its text (not the XML of its page), each file
//! of the results shows as its note (title, notebook, type icon) and a result
//! opens as from the Notes page: a Canvas note in its Canvas view, the others
//! in an editor tab at the line.

#![forbid(unsafe_code)]

use crate::canvas::canvas_view::canvas_view_open_dir;
use crate::core::app_types::App;
use crate::core::app_types::{AreaFile, SearchArea};
use crate::editor::editor::editor_goto;
use crate::notes::note_types::NoteType;
use crate::notes::notes::notes_mgr_with;
use crate::notes::notes_store::{notes_store_find_path, NoteItem};

/// The notebook name and the note of path (copied: the notes may change
/// while they are used)
fn find(app: App, path: &[u8]) -> Option<(Vec<u8>, NoteItem)> {
    notes_mgr_with(app, |mgr| {
        let (i, j) = notes_store_find_path(mgr, path)?;
        let nb = &mgr.notebooks[i];
        Some((nb.name.clone(), (*nb.notes[j]).clone()))
    })
    .flatten()
}

fn describe_note(app: App, path: &[u8]) -> Option<AreaFile> {
    let (nb_name, note) = find(app, path)?;
    let icon = if note.filename.is_empty() { path } else { &note.filename };
    Some(AreaFile { title: note.title.to_vec(), detail: nb_name, icon: icon.to_vec() })
}

fn open_note(app: App, path: &[u8], line: i32, column: i32) -> bool {
    let Some((_, note)) = find(app, path) else { return false };
    if note.type_ == NoteType::Canvas {
        canvas_view_open_dir(
            app,
            &crate::glib::path_from_bytes(&note.path),
            Some(&String::from_utf8_lossy(&note.title)),
        );
    } else {
        editor_goto(app, path, line, column);
    }
    true
}

/// How Ctrl+Shift+F searches the notes of app (the application's data,
/// outliving its search pages)
pub fn notes_search_area(app: App) -> SearchArea {
    SearchArea {
        exclude: b".trash/, notes.xml",
        xml_name: Some(b"page.xml"),
        describe: Some(std::rc::Rc::new(move |path| describe_note(app, path))),
        open: Some(std::rc::Rc::new(move |path, line, column| open_note(app, path, line, column))),
    }
}
