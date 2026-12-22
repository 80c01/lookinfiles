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
use crate::notes::notes::{mkdir_with_parents, notes_mgr_of, notes_refresh, notes_root_dir, notes_save, notes_select_path,
                          notes_selected_info, notes_trash_dir, notes_update_open_editors, SEL_NOTE, SEL_NOTEBOOK,
                          SEL_TRASH, SEL_TRASH_NOTE};
use crate::notes::notes_dialogs::{notes_confirm, notes_notice, notes_prompt_note, notes_prompt_notebook, NOTE_TYPE_CANVAS,
                                  NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG};
use crate::notes::notes_store::{NoteItem, NotebookItem, NotesManager, TrashNoteItem};
use gtk4::ffi::GtkWidget;
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::ptr::null_mut;

pub(crate) use crate::notes::notebook_icons::NOTEBOOK_ICON_DEFAULT;

/// The box of item (by address) taken out of list
fn take_item<T>(list: &mut Vec<Box<T>>, item: *const T) -> Option<Box<T>> {
    let i = list.iter().position(|x| std::ptr::eq(&**x, item))?;
    Some(list.remove(i))
}

/// nb added last to the notebooks of mgr; the notebook
fn push_notebook(mgr: &mut NotesManager, nb: Box<NotebookItem>) -> *mut NotebookItem {
    mgr.notebooks.push(nb);
    mgr.notebooks.last_mut().map_or(null_mut(), |nb| std::ptr::from_mut(&mut **nb))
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

/// Write a note titled title of type in notebook nb (under a free file
/// name) and list it; returns its path
///
/// # Safety
/// `app` is the application's data, `nb` one of its notebooks.
unsafe fn create_note(app: App, nb: *mut NotebookItem, title: &[u8], type_: c_int) -> CString {
    let nb = &mut *nb;
    let (filename, file_path) = free_note_name(nb.path.to_bytes(), title, type_);
    note_create_on_disk(type_, &file_path, title);
    nb.notes.push(NoteItem::new(&filename, title, &file_path, type_));
    nb.expanded = true;
    notes_save(app.as_raw());
    cstring(&file_path)
}

fn first_notebook(mgr: &mut NotesManager) -> *mut NotebookItem {
    mgr.notebooks.first_mut().map_or(null_mut(), |nb| std::ptr::from_mut(&mut **nb))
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
    let app = app_static(app);
    let Some(mgr) = notes_mgr_of(app.as_raw()).as_mut() else { return };

    let mut target_nb: *mut NotebookItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut target_nb, null_mut(), null_mut());
    if sel == SEL_TRASH || sel == SEL_TRASH_NOTE || target_nb.is_null() {
        target_nb = first_notebook(mgr);
    }
    if target_nb.is_null() {
        return;
    }

    let default_title = cstring(&untitled(mgr));
    let Some((title, type_)) = notes_prompt_note(app.window.ptr(), tr_static_cstr("New Note"), tr_static_cstr("_Create"),
                                                 Some(&default_title), NOTE_TYPE_MARKDOWN, false, None, false)
    else {
        return;
    };

    let file_path = create_note(app, target_nb, title.to_bytes(), type_);
    // Open the new note to edit it
    open_note(app, type_, &title, &title, &file_path);
    notes_refresh(app.as_raw());
    notes_select_path(app.as_raw(), &file_path);
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_new_canvas(app: *mut AppData) -> *mut GtkWidget {
    let app = app_static(app);
    let Some(mgr) = notes_mgr_of(app.as_raw()).as_mut() else { return null_mut() };
    let mut target_nb: *mut NotebookItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut target_nb, null_mut(), null_mut());
    if sel == SEL_TRASH || sel == SEL_TRASH_NOTE || target_nb.is_null() {
        target_nb = if !mgr.notebooks.is_empty() { first_notebook(mgr) } else { notes_ensure_notebook(mgr, b"General") };
    }
    let title = cstring(&untitled(mgr));
    let file_path = create_note(app, target_nb, title.to_bytes(), NOTE_TYPE_CANVAS);
    let page = canvas_view_open(app.as_raw(), file_path.as_ptr(), title.as_ptr());
    notes_refresh(app.as_raw());
    page
}

/// Notebook named `name`, created when missing
fn notes_ensure_notebook(mgr: &mut NotesManager, name: &[u8]) -> *mut NotebookItem {
    if let Some(nb) = mgr.notebooks.iter_mut().find(|nb| nb.name.to_bytes() == name) {
        return std::ptr::from_mut(&mut **nb);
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
    let (Some(mgr), Some(spec)) = (notes_mgr_of(app).as_mut(), crate::glib::cstr(spec)) else { return null_mut() };

    let (nb_name, name) = match spec.iter().position(|&c| c == b'/') {
        Some(i) => (Some(&spec[..i]), &spec[i + 1..]),
        None => (None, spec),
    };
    if nb_name.is_some_and(|n| !notes_valid_name(n)) || !notes_valid_name(name) {
        return null_mut();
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
            let path = crate::glib::strdup(note.path.to_bytes());
            nb.expanded = true;
            return path;
        }
    }

    // Not found: create it, in the named notebook or the first one
    let nb = match nb_name {
        Some(n) => notes_ensure_notebook(mgr, n),
        None if !mgr.notebooks.is_empty() => first_notebook(mgr),
        None => notes_ensure_notebook(mgr, b"General"),
    };

    let (title, filename, type_) = if by_filename {
        (&name[..name.len() - ext_len - 1], name.to_vec(), note_type_from_filename(name))
    } else {
        (name, note_filename(name, NOTE_TYPE_MARKDOWN), NOTE_TYPE_MARKDOWN)
    };
    let nb = &mut *nb;
    let file_path = build2(nb.path.to_bytes(), &filename);
    if !exists(&file_path) && !note_create_on_disk(type_, &file_path, title) {
        return null_mut();
    }
    nb.notes.push(NoteItem::new(&filename, title, &file_path, type_));
    nb.expanded = true;
    notes_save(app);
    crate::glib::strdup(&file_path)
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_new_notebook(app: *mut AppData) {
    let app = app_static(app);
    let Some(mgr) = notes_mgr_of(app.as_raw()).as_mut() else { return };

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
    push_notebook(mgr, NotebookItem::new(name.to_bytes(), Some(icon.to_bytes()), &dir_path));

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
    let app = app_static(app);
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut nb, &mut note, null_mut());
    if sel != SEL_NOTE {
        return;
    }
    let (Some(nb), Some(note)) = (nb.as_mut(), note.as_mut()) else { return };
    if note.type_ == target_type {
        return;
    }
    // A Canvas has its own contents: exported to Markdown, never renamed to it
    if note.type_ == NOTE_TYPE_CANVAS || target_type == NOTE_TYPE_CANVAS {
        return;
    }

    let new_filename = note_filename(note.title.to_bytes(), target_type);
    let new_path = build2(nb.path.to_bytes(), &new_filename);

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

        notes_save(app.as_raw());
        notes_refresh(app.as_raw());

        reload_preview(app, note);
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_export_selected_markdown(app: *mut AppData) {
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    if notes_selected_info(app, &mut nb, &mut note, null_mut()) != SEL_NOTE {
        return;
    }
    let (Some(nb), Some(note_ref)) = (nb.as_mut(), note.as_ref()) else { return };
    if note_ref.type_ != NOTE_TYPE_CANVAS {
        return;
    }
    canvas_view_save(app); // the last changes too
    let path = match canvas_doc_export_markdown(&path_of(note_ref.path.as_bytes())) {
        Ok(path) => crate::glib::path_bytes(&path).into_owned(),
        Err(error) => {
            notes_notice(app, tr_static_cstr("Export Failed"), error.message().as_bytes());
            return;
        }
    };
    let filename = crate::glib::basename(&path).to_vec();
    let title = &filename[..filename.len().saturating_sub(".md".len())];
    let md = NoteItem::new(&filename, title, &path, NOTE_TYPE_MARKDOWN);
    // after the note (first when not found, as g_list_insert() at 0)
    let at = nb.notes.iter().position(|n| std::ptr::eq(&**n, note)).map_or(0, |i| i + 1);
    nb.notes.insert(at, md);
    notes_save(app);
    notes_refresh(app);
    notes_select_path(app, &cstring(&path));
}

/// Edit dialog of a note: title, format and notebook (a new notebook moves it)
///
/// # Safety
/// `app` is the application's data, `nb` one of its notebooks and `note`
/// one of its notes.
unsafe fn notes_edit_note(app: App, nb: *mut NotebookItem, note: *mut NoteItem, focus_notebook: bool) {
    let Some(mgr) = notes_mgr_of(app.as_raw()).as_mut() else { return };

    let mut dest_nb = nb;
    let notebooks: Vec<*mut NotebookItem> = mgr.notebooks.iter_mut().map(|nb| std::ptr::from_mut(&mut **nb)).collect();
    let Some((new_title, new_type)) = notes_prompt_note(app.window.ptr(), tr_static_cstr("Edit Note"), tr_static_cstr("_Save"),
                                                        Some(&(*note).title), (*note).type_, true,
                                                        Some((&notebooks, &mut dest_nb)), focus_notebook)
    else {
        return;
    };
    let note = &mut *note;

    let title_changed = new_title != note.title;
    let type_changed = new_type != note.type_;
    let nb_changed = dest_nb != nb;

    if !title_changed && !type_changed && !nb_changed {
        return;
    }

    let new_filename = note_filename(new_title.to_bytes(), new_type);
    let new_path = build2((*dest_nb).path.to_bytes(), &new_filename);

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
    let note: *mut NoteItem = note;

    if nb_changed {
        if let Some(moved) = take_item(&mut (*nb).notes, note) {
            (*dest_nb).notes.push(moved);
        }
        (*dest_nb).expanded = true;
    }

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
    if nb_changed {
        notes_select_path(app.as_raw(), &(*note).path);
    }

    reload_preview(app, &*note);
}

/// The edit dialog of a notebook: name and icon
///
/// # Safety
/// `app` is the application's data, `nb` one of its notebooks.
unsafe fn notes_edit_notebook(app: App, nb: &mut NotebookItem) {
    let Some((new_name, new_icon)) = notes_prompt_notebook(app.window.ptr(), tr_static_cstr("Edit Notebook"),
                                                           tr_static_cstr("_Save"), Some(&nb.name), Some(&nb.icon))
    else {
        return;
    };

    let name_changed = new_name != nb.name;
    let icon_changed = new_icon != nb.icon;
    if !name_changed && !icon_changed {
        return;
    }

    if name_changed {
        let new_dir = build2(&notes_root_dir(), new_name.to_bytes());
        if exists(&new_dir) {
            notes_notice(app.as_raw(), tr_static_cstr("Notebook Exists"),
                         tr_static_cstr("A notebook with that name already exists.").to_bytes());
            return;
        }
        if !rename(nb.path.to_bytes(), &new_dir) {
            return;
        }

        let new_dir = cstring(&new_dir);
        notes_update_open_editors(app.as_raw(), &nb.path, &new_dir, None);
        nb.name = new_name;
        nb.path = new_dir;

        // Update paths of all notes inside
        for n in nb.notes.iter_mut() {
            n.path = cstring(&build2(nb.path.to_bytes(), n.filename.to_bytes()));
        }
    }
    if icon_changed {
        nb.icon = new_icon;
    }

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_edit_selected(app: *mut AppData) {
    let app = app_static(app);
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() && !nb.is_null() {
        notes_edit_note(app, nb, note, false);
    } else if sel == SEL_NOTEBOOK {
        if let Some(nb) = nb.as_mut() {
            notes_edit_notebook(app, nb);
        }
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_move_selected(app: *mut AppData) {
    let app = app_static(app);
    let Some(mgr) = notes_mgr_of(app.as_raw()).as_ref() else { return };

    let mut src_nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut src_nb, &mut note, null_mut());

    if sel != SEL_NOTE || note.is_null() || src_nb.is_null() {
        return;
    }
    if mgr.notebooks.len() < 2 {
        notes_notice(app.as_raw(), tr_static_cstr("Move Note"),
                     tr_static_cstr("There are no other notebooks to move this note to. Create another notebook first.").to_bytes());
        return;
    }

    // Moving is part of the edit dialog: open it on the notebook choice
    notes_edit_note(app, src_nb, note, true);
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_delete_selected(app: *mut AppData) {
    let app = app_static(app);
    let mgr = notes_mgr_of(app.as_raw());
    if mgr.is_null() {
        return;
    }

    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() && !nb.is_null() {
        // Move note to Trash
        let n = &*note;
        let t_filename = trash_filename(n.filename.to_bytes());
        let t_path = build2(&notes_trash_dir(), &t_filename);

        canvas_view_close_path(app.as_raw(), n.path.as_ptr());
        if rename(n.path.to_bytes(), &t_path) {
            let item = TrashNoteItem::new(&t_filename, n.title.to_bytes(), &t_path, (*nb).name.to_bytes(), now(), n.type_);
            (*mgr).trash.push(item);

            drop(take_item(&mut (*nb).notes, note));

            notes_save(app.as_raw());
            notes_refresh(app.as_raw());
        }
    } else if sel == SEL_NOTEBOOK && !nb.is_null() {
        let count = (*nb).notes.len() as c_uint;
        let format = ntr("Move notebook '%s' and its %u note to Trash?", "Move notebook '%s' and its %u notes to Trash?",
                         count as u64);
        let msg = crate::glib::printf_su(&format, (*nb).name.to_bytes(), &[count]);
        if !notes_confirm(app.as_raw(), tr_static_cstr("Delete Notebook"), &msg, tr_static_cstr("_Move to Trash"), true) {
            return;
        }

        canvas_view_close_path(app.as_raw(), (*nb).path.as_ptr());
        let trash_dir = notes_trash_dir();
        for n in (*nb).notes.iter() {
            let t_filename = trash_filename(n.filename.to_bytes());
            let t_path = build2(&trash_dir, &t_filename);
            if rename(n.path.to_bytes(), &t_path) {
                let titem = TrashNoteItem::new(&t_filename, n.title.to_bytes(), &t_path, (*nb).name.to_bytes(), now(), n.type_);
                (*mgr).trash.push(titem);
            }
        }

        let _ = std::fs::remove_dir(path_of((*nb).path.to_bytes()));
        drop(take_item(&mut (*mgr).notebooks, nb));

        notes_save(app.as_raw());
        notes_refresh(app.as_raw());
    } else if sel == SEL_TRASH_NOTE && !tnote.is_null() {
        // Permanently delete from trash
        let msg = crate::glib::printf_strs(tr_static_cstr("Permanently delete '%s'? This action cannot be undone."),
                                           &[(*tnote).title.to_bytes()]);
        if notes_confirm(app.as_raw(), tr_static_cstr("Delete Permanently"), &msg, tr_static_cstr("_Delete"), true) {
            note_delete_on_disk(app, (*tnote).type_, &(*tnote).path);
            drop(take_item(&mut (*mgr).trash, tnote));

            notes_save(app.as_raw());
            notes_refresh(app.as_raw());
        }
    } else if sel == SEL_TRASH {
        notes_empty_trash(app.as_raw());
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_restore_selected(app: *mut AppData) {
    let Some(mgr) = notes_mgr_of(app).as_mut() else { return };

    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, null_mut(), null_mut(), &mut tnote);
    if sel != SEL_TRASH_NOTE {
        return;
    }
    let Some(t) = tnote.as_ref() else { return };

    // Find target notebook to restore into
    let mut dest_nb: *mut NotebookItem = null_mut();
    if let Some(nb) = mgr.notebooks.iter_mut().find(|nb| nb.name == t.original_nb) {
        dest_nb = std::ptr::from_mut(&mut **nb);
    }
    if dest_nb.is_null() {
        dest_nb = first_notebook(mgr);
    }
    if dest_nb.is_null() {
        // Recreate original notebook if none exist
        let nb_name = t.original_nb.to_bytes();
        let nb_path = build2(&notes_root_dir(), nb_name);
        mkdir_with_parents(&nb_path);
        dest_nb = push_notebook(mgr, NotebookItem::new(nb_name, Some(NOTEBOOK_ICON_DEFAULT.to_bytes()), &nb_path));
    }
    let dest_nb = &mut *dest_nb;

    let (note_filename, target_path) = free_note_name(dest_nb.path.to_bytes(), t.title.to_bytes(), t.type_);
    if rename(t.path.to_bytes(), &target_path) {
        dest_nb.notes.push(NoteItem::new(&note_filename, t.title.to_bytes(), &target_path, t.type_));
        dest_nb.expanded = true;

        drop(take_item(&mut mgr.trash, tnote));

        notes_save(app);
        notes_refresh(app);

        notes_select_path(app, &cstring(&target_path));
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn notes_empty_trash(app: *mut AppData) {
    let app = app_static(app);
    let Some(mgr) = notes_mgr_of(app.as_raw()).as_mut() else { return };

    let count = mgr.trash.len() as c_uint;
    if count == 0 {
        notes_notice(app.as_raw(), tr_static_cstr("Empty Trash"), tr_static_cstr("The Trash bin is already empty.").to_bytes());
        return;
    }

    let format = ntr("Permanently delete the %u item in the Trash? This cannot be undone.",
                     "Permanently delete all %u items in the Trash? This cannot be undone.", count as u64);
    let msg = crate::glib::printf_u(&format, &[count]);
    if !notes_confirm(app.as_raw(), tr_static_cstr("Empty Trash"), &msg, tr_static_cstr("_Empty Trash"), true) {
        return;
    }

    for t in mgr.trash.iter() {
        note_delete_on_disk(app, t.type_, &t.path);
    }
    mgr.trash.clear();

    notes_save(app.as_raw());
    notes_refresh(app.as_raw());
}

/// Swap item (by address) in list with the one before (delta < 0) or
/// after; false when there is none
fn swap_item<T>(list: &mut [Box<T>], item: *const T, delta: c_int) -> bool {
    let Some(i) = list.iter().position(|x| std::ptr::eq(&**x, item)) else { return false };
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
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, null_mut());

    let swapped = if sel == SEL_NOTE && !note.is_null() && !nb.is_null() {
        swap_item(&mut (*nb).notes, note, delta)
    } else if sel == SEL_NOTEBOOK && !nb.is_null() {
        swap_item(&mut (*mgr).notebooks, nb, delta)
    } else {
        return;
    };
    if !swapped {
        return;
    }
    (*mgr).sort_mode = 0;
    notes_save(app);
    notes_refresh(app);
}

pub unsafe extern "C" fn notes_toggle_sort(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    // Cycle: 0 (Manual) -> 1 (A-Z) -> 2 (Z-A) -> 0 (Manual)
    (*mgr).sort_mode = ((*mgr).sort_mode + 1) % 3;

    // stable, as g_list_sort(), by g_utf8_collate() (negated: Z-A)
    let sign: c_int = match (*mgr).sort_mode {
        1 => 1,
        2 => -1,
        _ => 0,
    };
    if sign != 0 {
        let order = |a: &CString, b: &CString| (sign * crate::glib::utf8_collate(a.to_bytes(), b.to_bytes())).cmp(&0);
        let mgr = &mut *mgr;
        mgr.notebooks.sort_by(|a, b| order(&a.name, &b.name));
        for nb in mgr.notebooks.iter_mut() {
            nb.notes.sort_by(|a, b| order(&a.title, &b.title));
        }
    }

    notes_save(app);
    notes_refresh(app);
}

/// TRUE when a notebook is expanded: the collapse / expand toggle collapses
pub unsafe extern "C" fn notes_any_expanded(app: *mut AppData) -> Gboolean {
    let mgr = notes_mgr_of(app);
    (!mgr.is_null() && (*mgr).notebooks.iter().any(|nb| nb.expanded)) as Gboolean
}

pub unsafe extern "C" fn notes_toggle_collapse_expand(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let target = notes_any_expanded(app) == 0;
    for nb in (*mgr).notebooks.iter_mut() {
        nb.expanded = target;
    }
    (*mgr).trash_expanded = target;

    notes_save(app);
    notes_refresh(app);
}

pub unsafe extern "C" fn notes_activate_selected(app: *mut AppData) {
    let app = app_static(app);
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app.as_raw(), &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() {
        let note = &*note;
        let name = if note.filename.is_empty() { &note.title } else { &note.filename };
        open_note(app, note.type_, name, &note.title, &note.path);
    } else if sel == SEL_TRASH_NOTE && !tnote.is_null() {
        let msg = crate::glib::printf_strs(
            tr_static_cstr("Note '%s' is in the Trash bin.\nDo you want to restore it so you can edit it?"),
            &[(*tnote).title.to_bytes()]);
        if notes_confirm(app.as_raw(), tr_static_cstr("Restore Note"), &msg, tr_static_cstr("_Restore"), false) {
            notes_restore_selected(app.as_raw());
        }
    } else if sel == SEL_NOTEBOOK || sel == SEL_TRASH {
        // Toggle expand / collapse
        explorer_tree_toggle_expanded(app.tree.ptr().cast(), tree_nav_selected(app.as_raw()));
    }
}
