//! Notes view actions (notes/notes.rs): create, edit, convert, export,
//! move, reorder, sort, trash and restore notes and notebooks.

use crate::canvas::canvas_doc::{canvas_doc_create, canvas_doc_delete, canvas_doc_export_markdown};
use crate::canvas::canvas_view::{canvas_view_close_path, canvas_view_open, canvas_view_save};
use crate::editor::editor::editor_open_file;
use crate::explorer::explorer_tree::explorer_tree_toggle_expanded;
use crate::preview::preview_state::preview_state_path;
use crate::explorer::tree_nav::tree_nav_selected;
use crate::preview::viewer_text::load_file_content;
use crate::core::app_types::{AppData, app_static, App};
use crate::core::file_types::file_extension;
use crate::gettext::{ntr, tr_static_cstr};
use crate::glib::{cstring, Gboolean};
use crate::notes::note_types::{note_type_ext, note_type_from_filename, note_type_has_note_ext};
use crate::notes::notes::{mkdir_with_parents, notes_mgr_with, notes_refresh, notes_root_dir, notes_save, notes_select_path,
                          notes_selected, notes_trash_dir, notes_update_open_editors, Selected};
use crate::notes::notes_dialogs::{notes_confirm, notes_notice, notes_prompt_note, notes_prompt_notebook, NOTE_TYPE_CANVAS,
                                  NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG};
use crate::notes::notes_store::{notes_store_find_path, NoteItem, NotebookItem, NotesManager, TrashNoteItem};
use gtk4::ffi::GtkWidget;
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::ptr::null_mut;

pub(crate) use crate::notes::notebook_icons::NOTEBOOK_ICON_DEFAULT;

/// The index of the notebook at path
fn notebook_at(mgr: &NotesManager, path: &CStr) -> Option<usize> {
    mgr.notebooks.iter().position(|nb| nb.path.as_c_str() == path)
}

/// The notebook path and a copy of the note at path
fn note_copy(app: App, path: &CStr) -> Option<(CString, NoteItem)> {
    notes_mgr_with(app, |mgr| {
        let (i, j) = notes_store_find_path(mgr, path.to_bytes())?;
        Some((mgr.notebooks[i].path.clone(), (*mgr.notebooks[i].notes[j]).clone()))
    }).flatten()
}

/// Change the note at path in place
fn note_change(app: App, path: &CStr, change: impl FnOnce(&mut NoteItem)) {
    notes_mgr_with(app, |mgr| {
        if let Some((i, j)) = notes_store_find_path(mgr, path.to_bytes()) {
            change(&mut mgr.notebooks[i].notes[j]);
        }
    });
}

/// A copy of the notebook at path
fn notebook_copy(app: App, path: &CStr) -> Option<NotebookItem> {
    notes_mgr_with(app, |mgr| notebook_at(mgr, path).map(|i| (*mgr.notebooks[i]).clone())).flatten()
}

/// The path of the notebook the selection is in, else of the first one
fn selected_notebook(app: App, sel: &Selected) -> Option<CString> {
    match sel {
        Selected::Notebook(nb) | Selected::Note { nb, .. } => Some(nb.clone()),
        _ => notes_mgr_with(app, |mgr| first_notebook(mgr)).flatten(),
    }
}

/// nb added last to the notebooks of mgr; its path
fn push_notebook(mgr: &mut NotesManager, nb: Box<NotebookItem>) -> CString {
    let path = nb.path.clone();
    mgr.notebooks.push(nb);
    path
}

/// dir/name, as g_build_filename()
fn build2(dir: &[u8], name: &[u8]) -> Vec<u8> {
    crate::glib::build_filename(dir, name)
}

fn path_of(b: &[u8]) -> std::path::PathBuf {
    crate::glib::path_from_bytes(b)
}

fn exists(path: &[u8]) -> bool {
    path_of(path).exists()
}

/// g_rename(): true when done
fn rename(from: &[u8], to: &[u8]) -> bool {
    std::fs::rename(path_of(from), path_of(to)).is_ok()
}

fn now() -> i64 {
    gtk4::glib::real_time() / 1_000_000
}

/// The parts joined
fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// The file name of a note: title then the extension of its type
fn note_filename(title: &[u8], type_: c_int) -> Vec<u8> {
    concat(&[title, note_type_ext(type_).to_bytes()])
}

/// The file name of a note moved to the trash at time
fn trash_filename(filename: &[u8]) -> Vec<u8> {
    concat(&[now().to_string().as_bytes(), b"_", filename])
}

/// A free file name "title.ext", else "title (2).ext"... in dir; the
/// file name and the path
fn free_note_name(dir: &[u8], title: &[u8], type_: c_int) -> (Vec<u8>, Vec<u8>) {
    let ext = note_type_ext(type_).to_bytes();
    let mut filename = note_filename(title, type_);
    let mut path = build2(dir, &filename);
    let mut counter = 2;
    while exists(&path) {
        filename = concat(&[title, format!(" ({counter})").as_bytes(), ext]);
        path = build2(dir, &filename);
        counter += 1;
    }
    (filename, path)
}

/* ------------------------------------------------------------------------- */
/* User Actions                                                              */
/* ------------------------------------------------------------------------- */

/// Initial content of a new note
fn note_starter(type_: c_int, title: &[u8]) -> Vec<u8> {
    if type_ == NOTE_TYPE_MARKDOWN {
        concat(&[b"# ", title,
                 b"\n\nMarkdown note supporting **bold**, *italic*, lists, tables, and images.\n\n- [ ] Task 1\n- [ ] Task 2\n"])
    } else if type_ == NOTE_TYPE_ORG {
        let date = crate::glib::format_local_time(now(), c"%Y-%m-%d").unwrap_or_else(|| b"2026-10-28".to_vec());
        concat(&[b"#+TITLE: ", title, b"\n#+DATE: <", &date, b">\n\n* TODO Welcome to Org-mode!\n  SCHEDULED: <", &date,
                 b">\n  - [ ] First task\n  - [ ] Second task\n\n* Notes\n  Org-mode supports *bold*, /italic/, =code=, tables, and folding.\n"])
    } else {
        Vec::new()
    }
}

/// Write a new note: a file, or the directory of a Canvas
fn note_create_on_disk(type_: c_int, path: &[u8], title: &[u8]) -> bool {
    if type_ == NOTE_TYPE_CANVAS {
        return canvas_doc_create(&path_of(path), Some(&String::from_utf8_lossy(title))).is_ok();
    }
    gtk4::glib::file_set_contents(path_of(path), &note_starter(type_, title)).is_ok()
}

/// Delete a note for good (from the trash)
///
/// # Safety
/// `app` is the application's data.
unsafe fn note_delete_on_disk(app: App, type_: c_int, path: &CStr) {
    if type_ == NOTE_TYPE_CANVAS {
        canvas_view_close_path(app.as_raw(), path.as_ptr());
        canvas_doc_delete(&path_of(path.to_bytes()));
    } else {
        let _ = std::fs::remove_file(path_of(path.to_bytes()));
    }
}

/// Edit a note: an editor tab, or the Canvas page
///
/// # Safety
/// `app` is the application's data.
unsafe fn open_note(app: App, type_: c_int, name: &CStr, title: &CStr, path: &CStr) {
    if type_ == NOTE_TYPE_CANVAS {
        canvas_view_open(app.as_raw(), path.as_ptr(), title.as_ptr());
    } else {
        editor_open_file(app.as_raw(), name.as_ptr(), path.as_ptr());
    }
}

/// Write a note titled title of type in the notebook at nb_path (under a
/// free file name) and list it; returns its path
///
/// # Safety
/// `app` is the application's data.
unsafe fn create_note(app: App, nb_path: &CStr, title: &[u8], type_: c_int) -> CString {
    let (filename, file_path) = free_note_name(nb_path.to_bytes(), title, type_);
    note_create_on_disk(type_, &file_path, title);
    notes_mgr_with(app, |mgr| {
        if let Some(i) = notebook_at(mgr, nb_path) {
            let nb = &mut mgr.notebooks[i];
            nb.notes.push(NoteItem::new(&filename, title, &file_path, type_));
            nb.expanded = true;
        }
    });
    notes_save(app.as_raw());
    cstring(&file_path)
}

fn first_notebook(mgr: &NotesManager) -> Option<CString> {
    mgr.notebooks.first().map(|nb| nb.path.clone())
}

/// "Untitled-<n>" with the next note number
fn untitled(mgr: &mut NotesManager) -> Vec<u8> {
    let id = mgr.next_note_id;
    mgr.next_note_id += 1;
    crate::glib::printf_u(tr_static_cstr("Untitled-%d"), &[id as u32])
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_new_note(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if notes_mgr_with(app, |_| ()).is_none() {
        return;
    }

    let Some(target_nb) = selected_notebook(app, &notes_selected(app)) else { return };
    let Some(default_title) = notes_mgr_with(app, |mgr| cstring(&untitled(mgr))) else { return };
    let Some((title, type_)) = notes_prompt_note(app.window.ptr(), tr_static_cstr("New Note"), tr_static_cstr("_Create"),
                                                 Some(&default_title), NOTE_TYPE_MARKDOWN, false, None, false)
    else {
        return;
    };
    // (the notebook may be gone while the dialog was open)
    if notebook_copy(app, &target_nb).is_none() {
        return;
    }

    let file_path = create_note(app, &target_nb, title.to_bytes(), type_);
    // Open the new note to edit it
    open_note(app, type_, &title, &title, &file_path);
    notes_refresh(app.as_raw());
    notes_select_path(app.as_raw(), &file_path);
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_new_canvas(app: *mut AppData) -> *mut GtkWidget {
    if app.is_null() {
        return null_mut();
    }
    let app = app_static(app);
    if notes_mgr_with(app, |_| ()).is_none() {
        return null_mut();
    }
    let selected = selected_notebook(app, &notes_selected(app));
    let Some((nb_path, title)) = notes_mgr_with(app, |mgr| {
        let nb_path = selected.unwrap_or_else(|| notes_ensure_notebook(mgr, b"General"));
        (nb_path, cstring(&untitled(mgr)))
    }) else {
        return null_mut();
    };
    let file_path = create_note(app, &nb_path, title.to_bytes(), NOTE_TYPE_CANVAS);
    let page = canvas_view_open(app.as_raw(), file_path.as_ptr(), title.as_ptr());
    notes_refresh(app.as_raw());
    page
}

/// Path of the notebook named `name`, created when missing
fn notes_ensure_notebook(mgr: &mut NotesManager, name: &[u8]) -> CString {
    if let Some(nb) = mgr.notebooks.iter().find(|nb| nb.name.to_bytes() == name) {
        return nb.path.clone();
    }
    let dir_path = build2(&notes_root_dir(), name);
    mkdir_with_parents(&dir_path);
    push_notebook(mgr, NotebookItem::new(name, Some(NOTEBOOK_ICON_DEFAULT.to_bytes()), &dir_path))
}

/// A notebook or note name: not empty, no '/', not hidden
fn notes_valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name[0] != b'.' && !name.contains(&b'/')
}

/// The path of the note spec ("[notebook/]name"), created when missing;
/// NULL when invalid (caller frees)
///
/// # Safety
/// `app` is NULL or the application's data; `spec` NULL or a C string.
pub unsafe extern "C" fn notes_find_or_create(app: *mut AppData, spec: *const c_char) -> *mut c_char {
    if app.is_null() {
        return null_mut();
    }
    let app = app_static(app);
    let Some(spec) = crate::glib::cstr(spec) else { return null_mut() };
    let Some((path, created)) = notes_mgr_with(app, |mgr| find_or_create(mgr, spec)).flatten() else {
        return null_mut();
    };
    if created {
        notes_save(app.as_raw());
    }
    crate::glib::strdup(&path)
}

/// notes_find_or_create() on the manager: the note's path and whether it
/// was made; None when spec is invalid or the file cannot be made
fn find_or_create(mgr: &mut NotesManager, spec: &[u8]) -> Option<(Vec<u8>, bool)> {
    let (nb_name, name) = match spec.iter().position(|&c| c == b'/') {
        Some(i) => (Some(&spec[..i]), &spec[i + 1..]),
        None => (None, spec),
    };
    if nb_name.is_some_and(|n| !notes_valid_name(n)) || !notes_valid_name(name) {
        return None;
    }

    // A note extension (.org, .md, .txt...) chooses the file; otherwise the title does
    let ext_len = file_extension(name).len();
    let by_filename = note_type_has_note_ext(name);

    for nb in mgr.notebooks.iter_mut() {
        if nb_name.is_some_and(|n| nb.name.to_bytes() != n) {
            continue;
        }
        let found = nb.notes.iter().find(|note| if by_filename { &note.filename } else { &note.title }.to_bytes() == name);
        if let Some(note) = found {
            let path = note.path.to_bytes().to_vec();
            nb.expanded = true;
            return Some((path, false));
        }
    }

    // Not found: create it, in the named notebook or the first one
    let nb_path = match nb_name {
        Some(n) => notes_ensure_notebook(mgr, n),
        None => first_notebook(mgr).unwrap_or_else(|| notes_ensure_notebook(mgr, b"General")),
    };

    let (title, filename, type_) = if by_filename {
        (&name[..name.len() - ext_len - 1], name.to_vec(), note_type_from_filename(name))
    } else {
        (name, note_filename(name, NOTE_TYPE_MARKDOWN), NOTE_TYPE_MARKDOWN)
    };
    let i = notebook_at(mgr, &nb_path)?;
    let nb = &mut mgr.notebooks[i];
    let file_path = build2(nb.path.to_bytes(), &filename);
    if !exists(&file_path) && !note_create_on_disk(type_, &file_path, title) {
        return None;
    }
    nb.notes.push(NoteItem::new(&filename, title, &file_path, type_));
    nb.expanded = true;
    Some((file_path, true))
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_new_notebook(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if notes_mgr_with(app, |_| ()).is_none() {
        return;
    }

    let Some((name, icon)) = notes_prompt_notebook(app.window.ptr(), tr_static_cstr("New Notebook"), tr_static_cstr("_Create"),
                                                   Some(tr_static_cstr("Notebook")), Some(NOTEBOOK_ICON_DEFAULT))
    else {
        return;
    };

    let dir_path = build2(&notes_root_dir(), name.to_bytes());
    if exists(&dir_path) {
        notes_notice(app.as_raw(), tr_static_cstr("Notebook Exists"),
                     tr_static_cstr("A notebook with that name already exists. Please choose a different name.").to_bytes());
        return;
    }
    mkdir_with_parents(&dir_path);
    notes_mgr_with(app, |mgr| {
        push_notebook(mgr, NotebookItem::new(name.to_bytes(), Some(icon.to_bytes()), &dir_path));
    });

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
    notes_select_path(app.as_raw(), &cstring(&dir_path));
}

/// Show the note again in the preview when one is shown
///
/// # Safety
/// `app` is the application's data.
unsafe fn reload_preview(app: App, note: &NoteItem) {
    if !preview_state_path(app).is_null() {
        load_file_content(app.as_raw(), note.filename.as_ptr(), note.path.as_ptr());
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_convert_selected_type(app: *mut AppData, target_type: c_int) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Selected::Note { path, .. } = notes_selected(app) else { return };
    let Some((nb_path, mut note)) = note_copy(app, &path) else { return };
    if note.type_ == target_type {
        return;
    }
    // A Canvas has its own contents: exported to Markdown, never renamed to it
    if note.type_ == NOTE_TYPE_CANVAS || target_type == NOTE_TYPE_CANVAS {
        return;
    }

    let new_filename = note_filename(note.title.to_bytes(), target_type);
    let new_path = build2(nb_path.to_bytes(), &new_filename);

    if exists(&new_path) && new_path != note.path.to_bytes() {
        notes_notice(app.as_raw(), tr_static_cstr("Note Exists"),
                     tr_static_cstr("A note with this name and format already exists in this notebook.").to_bytes());
        return;
    }

    if rename(note.path.to_bytes(), &new_path) {
        let new_path = cstring(&new_path);
        notes_update_open_editors(app.as_raw(), &note.path, &new_path, Some(&note.title));
        note.filename = cstring(&new_filename);
        note.path = new_path;
        note.type_ = target_type;
        note_change(app, &path, |n| *n = note.clone());

        notes_save(app.as_raw());
        notes_refresh(app.as_raw());

        reload_preview(app, &note);
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_export_selected_markdown(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Selected::Note { path: note_path, .. } = notes_selected(app) else { return };
    let Some((_, note)) = note_copy(app, &note_path) else { return };
    if note.type_ != NOTE_TYPE_CANVAS {
        return;
    }
    canvas_view_save(app.as_raw()); // the last changes too
    let path = match canvas_doc_export_markdown(&path_of(note.path.as_bytes())) {
        Ok(path) => crate::glib::path_bytes(&path).into_owned(),
        Err(error) => {
            notes_notice(app.as_raw(), tr_static_cstr("Export Failed"), error.message().as_bytes());
            return;
        }
    };
    let filename = crate::glib::basename(&path).to_vec();
    let title = &filename[..filename.len().saturating_sub(".md".len())];
    let md = NoteItem::new(&filename, title, &path, NOTE_TYPE_MARKDOWN);
    notes_mgr_with(app, |mgr| {
        if let Some((i, j)) = notes_store_find_path(mgr, note_path.to_bytes()) {
            mgr.notebooks[i].notes.insert(j + 1, md); // after the note
        }
    });
    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
    notes_select_path(app.as_raw(), &cstring(&path));
}

/// Edit dialog of a note: title, format and notebook (a new notebook moves it)
///
/// # Safety
/// `app` is the application's data.
unsafe fn notes_edit_note(app: App, note_path: &CStr, focus_notebook: bool) {
    let Some((nb_path, note)) = note_copy(app, note_path) else { return };
    let Some((names, paths)) = notes_mgr_with(app, |mgr| {
        mgr.notebooks.iter().map(|nb| (nb.name.clone(), nb.path.clone())).unzip::<_, _, Vec<_>, Vec<_>>()
    }) else {
        return;
    };

    let current = paths.iter().position(|p| *p == nb_path).unwrap_or(0);
    let mut dest = current;
    let Some((new_title, new_type)) = notes_prompt_note(app.window.ptr(), tr_static_cstr("Edit Note"), tr_static_cstr("_Save"),
                                                        Some(&note.title), note.type_, true,
                                                        Some((&names, &mut dest)), focus_notebook)
    else {
        return;
    };
    // (the note may be gone while the dialog was open)
    let Some((_, mut note)) = note_copy(app, note_path) else { return };
    let Some(dest_path) = paths.get(dest).filter(|p| notebook_copy(app, p).is_some()) else { return };

    let title_changed = new_title != note.title;
    let type_changed = new_type != note.type_;
    let nb_changed = dest != current;

    if !title_changed && !type_changed && !nb_changed {
        return;
    }

    let new_filename = note_filename(new_title.to_bytes(), new_type);
    let new_path = build2(dest_path.to_bytes(), &new_filename);

    if exists(&new_path) && new_path != note.path.to_bytes() {
        let message = if nb_changed {
            tr_static_cstr("A note with that title and format already exists in the target notebook.")
        } else {
            tr_static_cstr("A note with that title and format already exists in this notebook.")
        };
        notes_notice(app.as_raw(), tr_static_cstr("Note Exists"), message.to_bytes());
        return;
    }

    if !rename(note.path.to_bytes(), &new_path) {
        return;
    }

    let new_path = cstring(&new_path);
    notes_update_open_editors(app.as_raw(), &note.path, &new_path, Some(&new_title));
    note.filename = cstring(&new_filename);
    note.title = new_title;
    note.path = new_path;
    note.type_ = new_type;

    notes_mgr_with(app, |mgr| {
        let Some((i, j)) = notes_store_find_path(mgr, note_path.to_bytes()) else { return };
        *mgr.notebooks[i].notes[j] = note.clone();
        if nb_changed {
            let Some(d) = notebook_at(mgr, dest_path) else { return };
            let moved = mgr.notebooks[i].notes.remove(j);
            mgr.notebooks[d].notes.push(moved);
            mgr.notebooks[d].expanded = true;
        }
    });

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
    if nb_changed {
        notes_select_path(app.as_raw(), &note.path);
    }

    reload_preview(app, &note);
}

/// The edit dialog of a notebook: name and icon
///
/// # Safety
/// `app` is the application's data.
unsafe fn notes_edit_notebook(app: App, nb_path: &CStr) {
    let Some(nb) = notebook_copy(app, nb_path) else { return };
    let Some((new_name, new_icon)) = notes_prompt_notebook(app.window.ptr(), tr_static_cstr("Edit Notebook"),
                                                           tr_static_cstr("_Save"), Some(&nb.name), Some(&nb.icon))
    else {
        return;
    };

    let name_changed = new_name != nb.name;
    let icon_changed = new_icon != nb.icon;
    if (!name_changed && !icon_changed) || notebook_copy(app, nb_path).is_none() {
        return;
    }

    let mut new_dir = None;
    if name_changed {
        let dir = build2(&notes_root_dir(), new_name.to_bytes());
        if exists(&dir) {
            notes_notice(app.as_raw(), tr_static_cstr("Notebook Exists"),
                         tr_static_cstr("A notebook with that name already exists.").to_bytes());
            return;
        }
        if !rename(nb_path.to_bytes(), &dir) {
            return;
        }

        let dir = cstring(&dir);
        notes_update_open_editors(app.as_raw(), nb_path, &dir, None);
        new_dir = Some(dir);
    }
    notes_mgr_with(app, |mgr| {
        let Some(i) = notebook_at(mgr, nb_path) else { return };
        let nb = &mut mgr.notebooks[i];
        if let Some(dir) = new_dir {
            nb.name = new_name;
            nb.path = dir;
            // Update paths of all notes inside
            for n in nb.notes.iter_mut() {
                n.path = cstring(&build2(nb.path.to_bytes(), n.filename.to_bytes()));
            }
        }
        if icon_changed {
            nb.icon = new_icon;
        }
    });

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_edit_selected(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    match notes_selected(app) {
        Selected::Note { path, .. } => notes_edit_note(app, &path, false),
        Selected::Notebook(path) => notes_edit_notebook(app, &path),
        _ => {}
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_move_selected(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Selected::Note { path, .. } = notes_selected(app) else { return };
    let Some(count) = notes_mgr_with(app, |mgr| mgr.notebooks.len()) else { return };
    if count < 2 {
        notes_notice(app.as_raw(), tr_static_cstr("Move Note"),
                     tr_static_cstr("There are no other notebooks to move this note to. Create another notebook first.").to_bytes());
        return;
    }

    // Moving is part of the edit dialog: open it on the notebook choice
    notes_edit_note(app, &path, true);
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_delete_selected(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    match notes_selected(app) {
        Selected::Note { path, .. } => trash_note(app, &path),
        Selected::Notebook(path) => trash_notebook(app, &path),
        Selected::TrashNote(path) => delete_trashed(app, &path),
        Selected::Trash => notes_empty_trash(app.as_raw()),
        Selected::None => {}
    }
}

/// Move the note at path to the Trash
///
/// # Safety
/// `app` is the application's data.
unsafe fn trash_note(app: App, path: &CStr) {
    let Some((nb_path, n)) = note_copy(app, path) else { return };
    let Some(nb) = notebook_copy(app, &nb_path) else { return };
    let t_filename = trash_filename(n.filename.to_bytes());
    let t_path = build2(&notes_trash_dir(), &t_filename);

    canvas_view_close_path(app.as_raw(), n.path.as_ptr());
    if rename(n.path.to_bytes(), &t_path) {
        let item = TrashNoteItem::new(&t_filename, n.title.to_bytes(), &t_path, nb.name.to_bytes(), now(), n.type_);
        notes_mgr_with(app, |mgr| {
            mgr.trash.push(item);
            if let Some((i, j)) = notes_store_find_path(mgr, path.to_bytes()) {
                mgr.notebooks[i].notes.remove(j);
            }
        });

        notes_save(app.as_raw());
        notes_refresh(app.as_raw());
    }
}

/// Move the notes of the notebook at path to the Trash, once confirmed
///
/// # Safety
/// `app` is the application's data.
unsafe fn trash_notebook(app: App, path: &CStr) {
    let Some(nb) = notebook_copy(app, path) else { return };
    let count = nb.notes.len() as c_uint;
    let format = ntr("Move notebook '%s' and its %u note to Trash?", "Move notebook '%s' and its %u notes to Trash?",
                     count as u64);
    let msg = crate::glib::printf_su(&format, nb.name.to_bytes(), &[count]);
    if !notes_confirm(app.as_raw(), tr_static_cstr("Delete Notebook"), &msg, tr_static_cstr("_Move to Trash"), true) {
        return;
    }

    canvas_view_close_path(app.as_raw(), path.as_ptr());
    // (again: the notes may have changed while the dialog was open)
    let Some(nb) = notebook_copy(app, path) else { return };
    let trash_dir = notes_trash_dir();
    let mut trashed = Vec::new();
    for n in nb.notes.iter() {
        let t_filename = trash_filename(n.filename.to_bytes());
        let t_path = build2(&trash_dir, &t_filename);
        if rename(n.path.to_bytes(), &t_path) {
            trashed.push(TrashNoteItem::new(&t_filename, n.title.to_bytes(), &t_path, nb.name.to_bytes(), now(), n.type_));
        }
    }

    let _ = std::fs::remove_dir(path_of(path.to_bytes()));
    notes_mgr_with(app, |mgr| {
        mgr.trash.append(&mut trashed);
        if let Some(i) = notebook_at(mgr, path) {
            mgr.notebooks.remove(i);
        }
    });

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

/// Delete the note of the Trash at path for good, once confirmed
///
/// # Safety
/// `app` is the application's data.
unsafe fn delete_trashed(app: App, path: &CStr) {
    let find = |mgr: &mut NotesManager| mgr.trash.iter().position(|t| t.path.as_c_str() == path);
    let Some(t) = notes_mgr_with(app, |mgr| find(mgr).map(|i| (*mgr.trash[i]).clone())).flatten() else { return };
    let msg = crate::glib::printf_strs(tr_static_cstr("Permanently delete '%s'? This action cannot be undone."),
                                       &[t.title.to_bytes()]);
    if notes_confirm(app.as_raw(), tr_static_cstr("Delete Permanently"), &msg, tr_static_cstr("_Delete"), true) {
        note_delete_on_disk(app, t.type_, &t.path);
        notes_mgr_with(app, |mgr| {
            if let Some(i) = find(mgr) {
                mgr.trash.remove(i);
            }
        });

        notes_save(app.as_raw());
        notes_refresh(app.as_raw());
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_restore_selected(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Selected::TrashNote(path) = notes_selected(app) else { return };
    let Some(Some(target_path)) = notes_mgr_with(app, |mgr| restore(mgr, &path)) else { return };

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());

    notes_select_path(app.as_raw(), &cstring(&target_path));
}

/// Put the note of the Trash at path back in a notebook; its new path
fn restore(mgr: &mut NotesManager, path: &CStr) -> Option<Vec<u8>> {
    let at = mgr.trash.iter().position(|t| t.path.as_c_str() == path)?;
    let t = (*mgr.trash[at]).clone();

    // Find target notebook to restore into
    let dest = mgr.notebooks.iter().find(|nb| nb.name == t.original_nb).map(|nb| nb.path.clone())
        .or_else(|| first_notebook(mgr));
    let dest = dest.unwrap_or_else(|| {
        // Recreate original notebook if none exist
        let nb_name = t.original_nb.to_bytes();
        let nb_path = build2(&notes_root_dir(), nb_name);
        mkdir_with_parents(&nb_path);
        push_notebook(mgr, NotebookItem::new(nb_name, Some(NOTEBOOK_ICON_DEFAULT.to_bytes()), &nb_path))
    });
    let i = notebook_at(mgr, &dest)?;

    let (note_filename, target_path) = free_note_name(dest.to_bytes(), t.title.to_bytes(), t.type_);
    if !rename(t.path.to_bytes(), &target_path) {
        return None;
    }
    let nb = &mut mgr.notebooks[i];
    nb.notes.push(NoteItem::new(&note_filename, t.title.to_bytes(), &target_path, t.type_));
    nb.expanded = true;
    mgr.trash.remove(at);
    Some(target_path)
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_empty_trash(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(count) = notes_mgr_with(app, |mgr| mgr.trash.len() as c_uint) else { return };
    if count == 0 {
        notes_notice(app.as_raw(), tr_static_cstr("Empty Trash"),
                     tr_static_cstr("The Trash bin is already empty.").to_bytes());
        return;
    }

    let format = ntr("Permanently delete the %u item in the Trash? This cannot be undone.",
                     "Permanently delete all %u items in the Trash? This cannot be undone.", count as u64);
    let msg = crate::glib::printf_u(&format, &[count]);
    if !notes_confirm(app.as_raw(), tr_static_cstr("Empty Trash"), &msg, tr_static_cstr("_Empty Trash"), true) {
        return;
    }

    for t in notes_mgr_with(app, |mgr| std::mem::take(&mut mgr.trash)).unwrap_or_default() {
        note_delete_on_disk(app, t.type_, &t.path);
    }

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

/// Swap the item at i in list with the one before (delta < 0) or after;
/// false when there is none
fn swap_item<T>(list: &mut [T], i: usize, delta: c_int) -> bool {
    let other = match delta {
        d if d < 0 => i.checked_sub(1),
        d if d > 0 => Some(i + 1).filter(|&j| j < list.len()),
        _ => None,
    };
    let Some(j) = other else { return false };
    list.swap(i, j);
    true
}

pub unsafe extern "C" fn notes_move_reorder(app: *mut AppData, delta: c_int) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let sel = notes_selected(app);
    let swapped = notes_mgr_with(app, |mgr| {
        let swapped = match &sel {
            Selected::Note { path, .. } => notes_store_find_path(mgr, path.to_bytes())
                .is_some_and(|(i, j)| swap_item(&mut mgr.notebooks[i].notes, j, delta)),
            Selected::Notebook(path) => notebook_at(mgr, path)
                .is_some_and(|i| swap_item(&mut mgr.notebooks, i, delta)),
            _ => false,
        };
        if swapped {
            mgr.sort_mode = 0;
        }
        swapped
    });
    if swapped != Some(true) {
        return;
    }
    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

pub unsafe extern "C" fn notes_toggle_sort(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let sorted = notes_mgr_with(app, |mgr| {
        // Cycle: 0 (Manual) -> 1 (A-Z) -> 2 (Z-A) -> 0 (Manual)
        mgr.sort_mode = (mgr.sort_mode + 1) % 3;

        // stable, as g_list_sort(), by g_utf8_collate() (negated: Z-A)
        let sign: c_int = match mgr.sort_mode {
            1 => 1,
            2 => -1,
            _ => 0,
        };
        if sign != 0 {
            let order = |a: &CString, b: &CString| (sign * crate::glib::utf8_collate(a.to_bytes(), b.to_bytes())).cmp(&0);
            mgr.notebooks.sort_by(|a, b| order(&a.name, &b.name));
            for nb in mgr.notebooks.iter_mut() {
                nb.notes.sort_by(|a, b| order(&a.title, &b.title));
            }
        }
    });
    if sorted.is_none() {
        return;
    }

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

/// TRUE when a notebook is expanded: the collapse / expand toggle collapses
pub unsafe extern "C" fn notes_any_expanded(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    notes_mgr_with(app_static(app), |mgr| mgr.notebooks.iter().any(|nb| nb.expanded)).unwrap_or(false) as Gboolean
}

pub unsafe extern "C" fn notes_toggle_collapse_expand(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let target = notes_any_expanded(app) == 0;
    let app = app_static(app);
    let done = notes_mgr_with(app, |mgr| {
        for nb in mgr.notebooks.iter_mut() {
            nb.expanded = target;
        }
        mgr.trash_expanded = target;
    });
    if done.is_none() {
        return;
    }

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

pub unsafe extern "C" fn notes_activate_selected(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    match notes_selected(app) {
        Selected::Note { path, .. } => {
            let Some((_, note)) = note_copy(app, &path) else { return };
            let name = if note.filename.is_empty() { &note.title } else { &note.filename };
            open_note(app, note.type_, name, &note.title, &note.path);
        }
        Selected::TrashNote(path) => {
            let title = notes_mgr_with(app, |mgr| {
                mgr.trash.iter().find(|t| t.path == path).map(|t| t.title.clone())
            }).flatten();
            let Some(title) = title else { return };
            let msg = crate::glib::printf_strs(
                tr_static_cstr("Note '%s' is in the Trash bin.\nDo you want to restore it so you can edit it?"),
                &[title.to_bytes()]);
            if notes_confirm(app.as_raw(), tr_static_cstr("Restore Note"), &msg, tr_static_cstr("_Restore"), false) {
                notes_restore_selected(app.as_raw());
            }
        }
        Selected::Notebook(_) | Selected::Trash => {
            // Toggle expand / collapse
            explorer_tree_toggle_expanded(app.tree.ptr().cast(), tree_nav_selected(app.as_raw()));
        }
        Selected::None => {}
    }
}
