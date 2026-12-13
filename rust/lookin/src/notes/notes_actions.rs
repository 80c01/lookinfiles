//! Notes view actions (src/notes/notes.h): create, edit, convert, export,
//! move, reorder, sort, trash and restore notes and notebooks.

use crate::canvas::canvas_doc::{canvas_doc_create, canvas_doc_delete, canvas_doc_export_markdown};
use crate::canvas::canvas_view::{canvas_view_close_path, canvas_view_open, canvas_view_save};
use crate::editor::editor::editor_open_file;
use crate::explorer::explorer_tree::explorer_tree_toggle_expanded;
use crate::preview::preview_state::preview_state_path;
use crate::explorer::tree_nav::tree_nav_selected;
use crate::preview::viewer_text::load_file_content;
use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::gettext::{ntr, tr_static};
use crate::glib::Gboolean;
use crate::notes::note_types::{note_type_ext, note_type_from_filename, note_type_has_note_ext};
use crate::notes::notes::{lst, notes_get_root_dir, notes_get_trash_dir, notes_mgr_of, notes_refresh, notes_save,
                          notes_select_path, notes_selected_info, notes_update_open_editors, SEL_NOTE,
                          SEL_NOTEBOOK, SEL_TRASH, SEL_TRASH_NOTE};
use crate::notes::notes_dialogs::{notes_confirm, notes_notice, notes_prompt_note, notes_prompt_notebook, NOTE_TYPE_CANVAS,
                                  NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG};
use crate::notes::notes_store::{note_item_free, note_item_new, notebook_item_free, notebook_item_new, trash_item_free,
                                trash_item_new, NoteItem, NotebookItem, NotesManager, TrashNoteItem};
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// NOTEBOOK_ICON_DEFAULT (notebook_icons.h)
pub(crate) const NOTEBOOK_ICON_DEFAULT: &std::ffi::CStr = c"notebook";

extern "C" {
    fn g_rename(oldfilename: *const c_char, newfilename: *const c_char) -> c_int;
    fn g_unlink(filename: *const c_char) -> c_int;
    fn g_rmdir(filename: *const c_char) -> c_int;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
}

unsafe fn build2(a: *const c_char, b: *const c_char) -> *mut c_char {
    gffi::g_build_filename(a, b, std::ptr::null::<c_char>())
}

unsafe fn exists(path: *const c_char) -> bool {
    gffi::g_file_test(path, gffi::G_FILE_TEST_EXISTS) != 0
}

unsafe fn now() -> i64 {
    libc::time(null_mut()) as i64
}

/* ------------------------------------------------------------------------- */
/* User Actions                                                              */
/* ------------------------------------------------------------------------- */

/// Initial content of a new note
unsafe fn note_starter(type_: c_int, title: *const c_char) -> *mut c_char {
    if type_ == NOTE_TYPE_MARKDOWN {
        gffi::g_strdup_printf(
            c"# %s\n\nMarkdown note supporting **bold**, *italic*, lists, tables, and images.\n\n- [ ] Task 1\n- [ ] Task 2\n"
                .as_ptr(),
            title,
        )
    } else if type_ == NOTE_TYPE_ORG {
        let dt = gffi::g_date_time_new_now_local();
        let cur_date = gffi::g_date_time_format(dt, c"%Y-%m-%d".as_ptr());
        gffi::g_date_time_unref(dt);
        let date = if cur_date.is_null() { c"2026-10-28".as_ptr() } else { cur_date as *const c_char };
        let starter = gffi::g_strdup_printf(
            c"#+TITLE: %s\n#+DATE: <%s>\n\n* TODO Welcome to Org-mode!\n  SCHEDULED: <%s>\n  - [ ] First task\n  - [ ] Second task\n\n* Notes\n  Org-mode supports *bold*, /italic/, =code=, tables, and folding.\n"
                .as_ptr(),
            title,
            date,
            date,
        );
        gffi::g_free(cur_date.cast());
        starter
    } else {
        gffi::g_strdup(c"".as_ptr())
    }
}

/// Write a new note: a file, or the directory of a Canvas
unsafe fn note_create_on_disk(type_: c_int, path: *const c_char, title: *const c_char) -> bool {
    if type_ == NOTE_TYPE_CANVAS {
        return canvas_doc_create(path, title, null_mut()) != 0;
    }
    let starter = note_starter(type_, title);
    let ok = gffi::g_file_set_contents(path, starter.cast(), -1, null_mut()) != 0;
    gffi::g_free(starter.cast());
    ok
}

/// Delete a note for good (from the trash)
unsafe fn note_delete_on_disk(app: *mut AppData, type_: c_int, path: *const c_char) {
    if type_ == NOTE_TYPE_CANVAS {
        canvas_view_close_path(app, path);
        canvas_doc_delete(path);
    } else {
        g_unlink(path);
    }
}

/// Edit a note: an editor tab, or the Canvas page
unsafe fn open_note(app: *mut AppData, type_: c_int, name: *const c_char, title: *const c_char, path: *const c_char) {
    if type_ == NOTE_TYPE_CANVAS {
        canvas_view_open(app, path, title);
    } else {
        editor_open_file(app, name, path);
    }
}

/// Write a note titled title of type in notebook nb (under a free file
/// name) and list it; returns its path (free it)
unsafe fn create_note(app: *mut AppData, nb: *mut NotebookItem, title: *const c_char, type_: c_int) -> *mut c_char {
    let ext = note_type_ext(type_);
    let mut filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), title, ext);
    let mut file_path = build2((*nb).path, filename);
    // If file exists, find an available unique filename
    let mut counter: c_int = 2;
    while exists(file_path) {
        gffi::g_free(filename.cast());
        gffi::g_free(file_path.cast());
        filename = gffi::g_strdup_printf(c"%s (%d)%s".as_ptr(), title, counter, ext);
        file_path = build2((*nb).path, filename);
        counter += 1;
    }
    note_create_on_disk(type_, file_path, title);
    (*nb).notes = lst::append((*nb).notes, note_item_new(filename, title, file_path, type_).cast());
    (*nb).expanded = 1;
    notes_save(app);
    gffi::g_free(filename.cast());
    file_path
}

unsafe fn first_notebook(mgr: *mut NotesManager) -> *mut NotebookItem {
    if (*mgr).notebooks.is_null() {
        null_mut()
    } else {
        (*(*mgr).notebooks).data.cast()
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_new_note(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut target_nb: *mut NotebookItem = null_mut();
    let sel = notes_selected_info(app, &mut target_nb, null_mut(), null_mut());
    if sel == SEL_TRASH || sel == SEL_TRASH_NOTE || target_nb.is_null() {
        if !(*mgr).notebooks.is_null() {
            target_nb = first_notebook(mgr);
        }
    }
    if target_nb.is_null() {
        return;
    }

    let id = (*mgr).next_note_id;
    (*mgr).next_note_id += 1;
    let default_title = gffi::g_strdup_printf(tr_static("Untitled-%d"), id);
    let mut title: *mut c_char = null_mut();
    let mut type_ = NOTE_TYPE_MARKDOWN;
    if !notes_prompt_note((*app).window, tr_static("New Note"), tr_static("_Create"), default_title, NOTE_TYPE_MARKDOWN,
                          false, null_mut(), null_mut(), false, &mut title, &mut type_)
    {
        gffi::g_free(default_title.cast());
        return;
    }
    gffi::g_free(default_title.cast());
    if title.is_null() {
        return;
    }

    let file_path = create_note(app, target_nb, title, type_);
    // Open the new note to edit it
    open_note(app, type_, title, title, file_path);
    notes_refresh(app);
    notes_select_path(app, file_path);
    gffi::g_free(title.cast());
    gffi::g_free(file_path.cast());
}

#[no_mangle]
pub unsafe extern "C" fn notes_new_canvas(app: *mut AppData) -> *mut GtkWidget {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return null_mut();
    }
    let mut target_nb: *mut NotebookItem = null_mut();
    let sel = notes_selected_info(app, &mut target_nb, null_mut(), null_mut());
    if sel == SEL_TRASH || sel == SEL_TRASH_NOTE || target_nb.is_null() {
        target_nb = if !(*mgr).notebooks.is_null() {
            first_notebook(mgr)
        } else {
            notes_ensure_notebook(mgr, c"General".as_ptr())
        };
    }
    let id = (*mgr).next_note_id;
    (*mgr).next_note_id += 1;
    let title = gffi::g_strdup_printf(tr_static("Untitled-%d"), id);
    let file_path = create_note(app, target_nb, title, NOTE_TYPE_CANVAS);
    let page = canvas_view_open(app, file_path, title);
    notes_refresh(app);
    gffi::g_free(title.cast());
    gffi::g_free(file_path.cast());
    page
}

/// Notebook named `name`, created when missing
unsafe fn notes_ensure_notebook(mgr: *mut NotesManager, name: *const c_char) -> *mut NotebookItem {
    let mut l = (*mgr).notebooks;
    while !l.is_null() {
        let nb = (*l).data as *mut NotebookItem;
        if gffi::g_strcmp0((*nb).name, name) == 0 {
            return nb;
        }
        l = (*l).next;
    }
    let root = notes_get_root_dir();
    let dir_path = build2(root, name);
    gffi::g_free(root.cast());
    g_mkdir_with_parents(dir_path, 0o755);
    let nb = notebook_item_new(name, NOTEBOOK_ICON_DEFAULT.as_ptr(), dir_path);
    (*mgr).notebooks = lst::append((*mgr).notebooks, nb.cast());
    gffi::g_free(dir_path.cast());
    nb
}

/// A notebook or note name: not empty, no '/', not hidden
unsafe fn notes_valid_name(name: *const c_char) -> bool {
    !name.is_null() && *name != 0 && *name != b'.' as c_char && libc::strchr(name, b'/' as c_int).is_null()
}

#[no_mangle]
pub unsafe extern "C" fn notes_find_or_create(app: *mut AppData, spec: *const c_char) -> *mut c_char {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() || spec.is_null() {
        return null_mut();
    }

    let mut nb_name: *mut c_char = null_mut();
    let mut name = spec;
    let slash = libc::strchr(spec, b'/' as c_int);
    if !slash.is_null() {
        nb_name = gffi::g_strndup(spec, slash.offset_from(spec) as usize);
        name = slash.add(1);
    }
    if (!nb_name.is_null() && !notes_valid_name(nb_name)) || !notes_valid_name(name) {
        gffi::g_free(nb_name.cast());
        return null_mut();
    }

    // A note extension (.org, .md, .txt...) chooses the file; otherwise the title does
    let ext = file_extension(name);
    let by_filename = note_type_has_note_ext(name) != 0;

    let mut l = (*mgr).notebooks;
    while !l.is_null() {
        let nb = (*l).data as *mut NotebookItem;
        l = (*l).next;
        if !nb_name.is_null() && gffi::g_strcmp0((*nb).name, nb_name) != 0 {
            continue;
        }
        let mut n = (*nb).notes;
        while !n.is_null() {
            let note = (*n).data as *mut NoteItem;
            if gffi::g_strcmp0(if by_filename { (*note).filename } else { (*note).title }, name) == 0 {
                (*nb).expanded = 1;
                gffi::g_free(nb_name.cast());
                return gffi::g_strdup((*note).path);
            }
            n = (*n).next;
        }
    }

    // Not found: create it, in the named notebook or the first one
    let nb = if !nb_name.is_null() {
        notes_ensure_notebook(mgr, nb_name)
    } else if !(*mgr).notebooks.is_null() {
        first_notebook(mgr)
    } else {
        notes_ensure_notebook(mgr, c"General".as_ptr())
    };
    gffi::g_free(nb_name.cast());

    let title;
    let filename;
    let type_;
    if by_filename {
        title = gffi::g_strndup(name, libc::strlen(name) - libc::strlen(ext) - 1);
        filename = gffi::g_strdup(name);
        type_ = note_type_from_filename(name);
    } else {
        title = gffi::g_strdup(name);
        type_ = NOTE_TYPE_MARKDOWN;
        filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), title, note_type_ext(type_));
    }
    let file_path = build2((*nb).path, filename);
    if !exists(file_path) && !note_create_on_disk(type_, file_path, title) {
        gffi::g_free(title.cast());
        gffi::g_free(filename.cast());
        gffi::g_free(file_path.cast());
        return null_mut();
    }
    (*nb).notes = lst::append((*nb).notes, note_item_new(filename, title, file_path, type_).cast());
    (*nb).expanded = 1;
    notes_save(app);
    gffi::g_free(title.cast());
    gffi::g_free(filename.cast());
    file_path
}

#[no_mangle]
pub unsafe extern "C" fn notes_new_notebook(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut name: *mut c_char = null_mut();
    let mut icon: *mut c_char = null_mut();
    if !notes_prompt_notebook((*app).window, tr_static("New Notebook"), tr_static("_Create"), tr_static("Notebook"),
                              NOTEBOOK_ICON_DEFAULT.as_ptr(), &mut name, &mut icon)
    {
        return;
    }

    let root = notes_get_root_dir();
    let dir_path = build2(root, name);
    gffi::g_free(root.cast());

    if exists(dir_path) {
        notes_notice(app, tr_static("Notebook Exists"),
                     tr_static("A notebook with that name already exists. Please choose a different name."));
        gffi::g_free(name.cast());
        gffi::g_free(icon.cast());
        gffi::g_free(dir_path.cast());
        return;
    }

    g_mkdir_with_parents(dir_path, 0o755);

    let nb = notebook_item_new(name, icon, dir_path);
    (*mgr).notebooks = lst::append((*mgr).notebooks, nb.cast());

    notes_save(app);
    notes_refresh(app);

    notes_select_path(app, dir_path);

    gffi::g_free(name.cast());
    gffi::g_free(icon.cast());
    gffi::g_free(dir_path.cast());
}

/// Show the note again in the preview when one is shown
unsafe fn reload_preview(app: *mut AppData, note: *mut NoteItem) {
    if !preview_state_path(app).is_null() {
        load_file_content(app, (*note).filename, (*note).path);
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_convert_selected_type(app: *mut AppData, target_type: c_int) {
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, null_mut());
    if sel != SEL_NOTE || note.is_null() || nb.is_null() {
        return;
    }
    if (*note).type_ == target_type {
        return;
    }
    // A Canvas has its own contents: exported to Markdown, never renamed to it
    if (*note).type_ == NOTE_TYPE_CANVAS || target_type == NOTE_TYPE_CANVAS {
        return;
    }

    let ext = note_type_ext(target_type);
    let new_filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), (*note).title, ext);
    let new_path = build2((*nb).path, new_filename);

    if exists(new_path) && gffi::g_strcmp0(new_path, (*note).path) != 0 {
        notes_notice(app, tr_static("Note Exists"),
                     tr_static("A note with this name and format already exists in this notebook."));
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
        return;
    }

    if g_rename((*note).path, new_path) == 0 {
        notes_update_open_editors(app, (*note).path, new_path, (*note).title);
        gffi::g_free((*note).filename.cast());
        gffi::g_free((*note).path.cast());
        (*note).filename = new_filename;
        (*note).path = new_path;
        (*note).type_ = target_type;

        notes_save(app);
        notes_refresh(app);

        reload_preview(app, note);
    } else {
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_export_selected_markdown(app: *mut AppData) {
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    if notes_selected_info(app, &mut nb, &mut note, null_mut()) != SEL_NOTE
        || note.is_null()
        || (*note).type_ != NOTE_TYPE_CANVAS
    {
        return;
    }
    canvas_view_save(app); // the last changes too
    let mut error: *mut gffi::GError = null_mut();
    let path = canvas_doc_export_markdown((*note).path, (&mut error as *mut *mut gffi::GError).cast());
    if path.is_null() {
        notes_notice(app, tr_static("Export Failed"),
                     if error.is_null() { tr_static("The canvas cannot be read.") } else { (*error).message });
        if !error.is_null() {
            gffi::g_error_free(error);
        }
        return;
    }
    let filename = gffi::g_path_get_basename(path);
    let title = gffi::g_strndup(filename, libc::strlen(filename) - ".md".len());
    let md = note_item_new(filename, title, path, NOTE_TYPE_MARKDOWN);
    (*nb).notes = lst::insert((*nb).notes, md.cast(), lst::index((*nb).notes, note.cast()) + 1);
    notes_save(app);
    notes_refresh(app);
    notes_select_path(app, path);
    gffi::g_free(title.cast());
    gffi::g_free(filename.cast());
    gffi::g_free(path.cast());
    if !error.is_null() {
        gffi::g_error_free(error);
    }
}

/// Edit dialog of a note: title, format and notebook (a new notebook moves it)
unsafe fn notes_edit_note(app: *mut AppData, nb: *mut NotebookItem, note: *mut NoteItem, focus_notebook: bool) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut new_title: *mut c_char = null_mut();
    let mut new_type = (*note).type_;
    let mut dest_nb = nb;
    if !notes_prompt_note((*app).window, tr_static("Edit Note"), tr_static("_Save"), (*note).title, (*note).type_, true,
                          (*mgr).notebooks, &mut dest_nb, focus_notebook, &mut new_title, &mut new_type)
    {
        return;
    }

    let title_changed = gffi::g_strcmp0(new_title, (*note).title) != 0;
    let type_changed = new_type != (*note).type_;
    let nb_changed = dest_nb != nb;

    if !title_changed && !type_changed && !nb_changed {
        gffi::g_free(new_title.cast());
        return;
    }

    let ext = note_type_ext(new_type);
    let new_filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), new_title, ext);
    let new_path = build2((*dest_nb).path, new_filename);

    if exists(new_path) && gffi::g_strcmp0(new_path, (*note).path) != 0 {
        notes_notice(app, tr_static("Note Exists"),
                     if nb_changed {
                         tr_static("A note with that title and format already exists in the target notebook.")
                     } else {
                         tr_static("A note with that title and format already exists in this notebook.")
                     });
        gffi::g_free(new_title.cast());
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
        return;
    }

    if g_rename((*note).path, new_path) != 0 {
        gffi::g_free(new_title.cast());
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
        return;
    }

    notes_update_open_editors(app, (*note).path, new_path, new_title);
    gffi::g_free((*note).filename.cast());
    gffi::g_free((*note).title.cast());
    gffi::g_free((*note).path.cast());
    (*note).filename = new_filename;
    (*note).title = new_title;
    (*note).path = new_path;
    (*note).type_ = new_type;

    if nb_changed {
        (*nb).notes = lst::remove((*nb).notes, note.cast());
        (*dest_nb).notes = lst::append((*dest_nb).notes, note.cast());
        (*dest_nb).expanded = 1;
    }

    notes_save(app);
    notes_refresh(app);
    if nb_changed {
        notes_select_path(app, (*note).path);
    }

    reload_preview(app, note);
}

#[no_mangle]
pub unsafe extern "C" fn notes_edit_selected(app: *mut AppData) {
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() && !nb.is_null() {
        notes_edit_note(app, nb, note, false);
    } else if sel == SEL_NOTEBOOK && !nb.is_null() {
        let mut new_name: *mut c_char = null_mut();
        let mut new_icon: *mut c_char = null_mut();
        if !notes_prompt_notebook((*app).window, tr_static("Edit Notebook"), tr_static("_Save"), (*nb).name, (*nb).icon,
                                  &mut new_name, &mut new_icon)
        {
            return;
        }

        let name_changed = gffi::g_strcmp0(new_name, (*nb).name) != 0;
        let icon_changed = gffi::g_strcmp0(new_icon, (*nb).icon) != 0;

        if !name_changed && !icon_changed {
            gffi::g_free(new_name.cast());
            gffi::g_free(new_icon.cast());
            return;
        }

        if name_changed {
            let root = notes_get_root_dir();
            let new_dir = build2(root, new_name);
            gffi::g_free(root.cast());

            if exists(new_dir) {
                notes_notice(app, tr_static("Notebook Exists"), tr_static("A notebook with that name already exists."));
                gffi::g_free(new_name.cast());
                gffi::g_free(new_icon.cast());
                gffi::g_free(new_dir.cast());
                return;
            }

            if g_rename((*nb).path, new_dir) != 0 {
                gffi::g_free(new_name.cast());
                gffi::g_free(new_icon.cast());
                gffi::g_free(new_dir.cast());
                return;
            }

            notes_update_open_editors(app, (*nb).path, new_dir, std::ptr::null());
            gffi::g_free((*nb).name.cast());
            gffi::g_free((*nb).path.cast());
            (*nb).name = new_name;
            (*nb).path = new_dir;

            // Update paths of all notes inside
            let mut nl = (*nb).notes;
            while !nl.is_null() {
                let n = (*nl).data as *mut NoteItem;
                gffi::g_free((*n).path.cast());
                (*n).path = build2((*nb).path, (*n).filename);
                nl = (*nl).next;
            }
        } else {
            gffi::g_free(new_name.cast());
        }

        if icon_changed {
            gffi::g_free((*nb).icon.cast());
            (*nb).icon = new_icon;
        } else {
            gffi::g_free(new_icon.cast());
        }

        notes_save(app);
        notes_refresh(app);
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_move_selected(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut src_nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let sel = notes_selected_info(app, &mut src_nb, &mut note, null_mut());

    if sel != SEL_NOTE || note.is_null() || src_nb.is_null() {
        return;
    }
    if lst::length((*mgr).notebooks) < 2 {
        notes_notice(app, tr_static("Move Note"),
                     tr_static("There are no other notebooks to move this note to. Create another notebook first."));
        return;
    }

    // Moving is part of the edit dialog: open it on the notebook choice
    notes_edit_note(app, src_nb, note, true);
}

#[no_mangle]
pub unsafe extern "C" fn notes_delete_selected(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() && !nb.is_null() {
        // Move note to Trash
        let trash_dir = notes_get_trash_dir();
        let trash_filename = gffi::g_strdup_printf(c"%ld_%s".as_ptr(), now() as libc::c_long, (*note).filename);
        let trash_path = build2(trash_dir, trash_filename);
        gffi::g_free(trash_dir.cast());

        canvas_view_close_path(app, (*note).path);
        if g_rename((*note).path, trash_path) == 0 {
            let item = trash_item_new(trash_filename, (*note).title, trash_path, (*nb).name, now(), (*note).type_);
            (*mgr).trash = lst::append((*mgr).trash, item.cast());

            (*nb).notes = lst::remove((*nb).notes, note.cast());
            note_item_free(note);

            notes_save(app);
            notes_refresh(app);
        }
        gffi::g_free(trash_filename.cast());
        gffi::g_free(trash_path.cast());
    } else if sel == SEL_NOTEBOOK && !nb.is_null() {
        let count = lst::length((*nb).notes);
        let format = ntr("Move notebook '%s' and its %u note to Trash?", "Move notebook '%s' and its %u notes to Trash?",
                         count as u64);
        let msg = gffi::g_strdup_printf(format.as_ptr(), (*nb).name, count as c_uint);
        if !notes_confirm(app, tr_static("Delete Notebook"), msg, tr_static("_Move to Trash"), true) {
            gffi::g_free(msg.cast());
            return;
        }
        gffi::g_free(msg.cast());

        canvas_view_close_path(app, (*nb).path);
        let trash_dir = notes_get_trash_dir();
        let mut nl = (*nb).notes;
        while !nl.is_null() {
            let n = (*nl).data as *mut NoteItem;
            let t_filename = gffi::g_strdup_printf(c"%ld_%s".as_ptr(), now() as libc::c_long, (*n).filename);
            let t_path = build2(trash_dir, t_filename);
            if g_rename((*n).path, t_path) == 0 {
                let titem = trash_item_new(t_filename, (*n).title, t_path, (*nb).name, now(), (*n).type_);
                (*mgr).trash = lst::append((*mgr).trash, titem.cast());
            }
            gffi::g_free(t_filename.cast());
            gffi::g_free(t_path.cast());
            nl = (*nl).next;
        }
        gffi::g_free(trash_dir.cast());

        g_rmdir((*nb).path);
        (*mgr).notebooks = lst::remove((*mgr).notebooks, nb.cast());
        notebook_item_free(nb);

        notes_save(app);
        notes_refresh(app);
    } else if sel == SEL_TRASH_NOTE && !tnote.is_null() {
        // Permanently delete from trash
        let msg = gffi::g_strdup_printf(tr_static("Permanently delete '%s'? This action cannot be undone."), (*tnote).title);
        if notes_confirm(app, tr_static("Delete Permanently"), msg, tr_static("_Delete"), true) {
            note_delete_on_disk(app, (*tnote).type_, (*tnote).path);
            (*mgr).trash = lst::remove((*mgr).trash, tnote.cast());
            trash_item_free(tnote);

            notes_save(app);
            notes_refresh(app);
        }
        gffi::g_free(msg.cast());
    } else if sel == SEL_TRASH {
        notes_empty_trash(app);
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_restore_selected(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, null_mut(), null_mut(), &mut tnote);
    if sel != SEL_TRASH_NOTE || tnote.is_null() {
        return;
    }

    // Find target notebook to restore into
    let mut dest_nb: *mut NotebookItem = null_mut();
    if !(*tnote).original_nb.is_null() {
        let mut l = (*mgr).notebooks;
        while !l.is_null() {
            let nb = (*l).data as *mut NotebookItem;
            if gffi::g_strcmp0((*nb).name, (*tnote).original_nb) == 0 {
                dest_nb = nb;
                break;
            }
            l = (*l).next;
        }
    }
    if dest_nb.is_null() && !(*mgr).notebooks.is_null() {
        dest_nb = first_notebook(mgr);
    }
    if dest_nb.is_null() {
        // Recreate original notebook if none exist
        let root = notes_get_root_dir();
        let nb_name = if (*tnote).original_nb.is_null() { c"General".as_ptr() } else { (*tnote).original_nb as *const c_char };
        let nb_path = build2(root, nb_name);
        gffi::g_free(root.cast());
        g_mkdir_with_parents(nb_path, 0o755);
        dest_nb = notebook_item_new(nb_name, NOTEBOOK_ICON_DEFAULT.as_ptr(), nb_path);
        (*mgr).notebooks = lst::append((*mgr).notebooks, dest_nb.cast());
        gffi::g_free(nb_path.cast());
    }

    let ext = note_type_ext((*tnote).type_);
    let mut note_filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), (*tnote).title, ext);
    let mut target_path = build2((*dest_nb).path, note_filename);

    if exists(target_path) {
        let mut counter: c_int = 2;
        loop {
            gffi::g_free(note_filename.cast());
            gffi::g_free(target_path.cast());
            note_filename = gffi::g_strdup_printf(c"%s (%d)%s".as_ptr(), (*tnote).title, counter, ext);
            counter += 1;
            target_path = build2((*dest_nb).path, note_filename);
            if !exists(target_path) {
                break;
            }
        }
    }

    if g_rename((*tnote).path, target_path) == 0 {
        let item = note_item_new(note_filename, (*tnote).title, target_path, (*tnote).type_);
        (*dest_nb).notes = lst::append((*dest_nb).notes, item.cast());
        (*dest_nb).expanded = 1;

        (*mgr).trash = lst::remove((*mgr).trash, tnote.cast());
        trash_item_free(tnote);

        notes_save(app);
        notes_refresh(app);

        notes_select_path(app, target_path);
    }

    gffi::g_free(note_filename.cast());
    gffi::g_free(target_path.cast());
}

unsafe extern "C" fn free_trash_item(item: *mut c_void) {
    trash_item_free(item.cast());
}

#[no_mangle]
pub unsafe extern "C" fn notes_empty_trash(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let count = lst::length((*mgr).trash);
    if count == 0 {
        notes_notice(app, tr_static("Empty Trash"), tr_static("The Trash bin is already empty."));
        return;
    }

    let format = ntr("Permanently delete the %u item in the Trash? This cannot be undone.",
                     "Permanently delete all %u items in the Trash? This cannot be undone.", count as u64);
    let msg = gffi::g_strdup_printf(format.as_ptr(), count as c_uint);
    if !notes_confirm(app, tr_static("Empty Trash"), msg, tr_static("_Empty Trash"), true) {
        gffi::g_free(msg.cast());
        return;
    }
    gffi::g_free(msg.cast());

    let mut l = (*mgr).trash;
    while !l.is_null() {
        let t = (*l).data as *mut TrashNoteItem;
        note_delete_on_disk(app, (*t).type_, (*t).path);
        l = (*l).next;
    }
    lst::free_full((*mgr).trash, Some(free_trash_item));
    (*mgr).trash = null_mut();

    notes_save(app);
    notes_refresh(app);
}

/// Swap the item of link with the one before (delta < 0) or after; false
/// when there is none
unsafe fn swap_link(link: *mut crate::notes::notes_store::GList, delta: c_int) -> bool {
    let other = if delta < 0 {
        (*link).prev
    } else if delta > 0 {
        (*link).next
    } else {
        null_mut()
    };
    if other.is_null() {
        return false;
    }
    std::mem::swap(&mut (*link).data, &mut (*other).data);
    true
}

#[no_mangle]
pub unsafe extern "C" fn notes_move_reorder(app: *mut AppData, delta: c_int) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, null_mut());

    let link = if sel == SEL_NOTE && !note.is_null() && !nb.is_null() {
        lst::find((*nb).notes, note.cast())
    } else if sel == SEL_NOTEBOOK && !nb.is_null() {
        lst::find((*mgr).notebooks, nb.cast())
    } else {
        return;
    };
    if link.is_null() || !swap_link(link, delta) {
        return;
    }
    (*mgr).sort_mode = 0;
    notes_save(app);
    notes_refresh(app);
}

unsafe extern "C" fn compare_notes_asc(a: *const c_void, b: *const c_void) -> c_int {
    gffi::g_utf8_collate((*(a as *const NoteItem)).title, (*(b as *const NoteItem)).title)
}

unsafe extern "C" fn compare_notes_desc(a: *const c_void, b: *const c_void) -> c_int {
    -compare_notes_asc(a, b)
}

unsafe extern "C" fn compare_notebooks_asc(a: *const c_void, b: *const c_void) -> c_int {
    gffi::g_utf8_collate((*(a as *const NotebookItem)).name, (*(b as *const NotebookItem)).name)
}

unsafe extern "C" fn compare_notebooks_desc(a: *const c_void, b: *const c_void) -> c_int {
    -compare_notebooks_asc(a, b)
}

#[no_mangle]
pub unsafe extern "C" fn notes_toggle_sort(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    // Cycle: 0 (Manual) -> 1 (A-Z) -> 2 (Z-A) -> 0 (Manual)
    (*mgr).sort_mode = ((*mgr).sort_mode + 1) % 3;

    let funcs: Option<(gffi::GCompareFunc, gffi::GCompareFunc)> = match (*mgr).sort_mode {
        1 => Some((Some(compare_notebooks_asc), Some(compare_notes_asc))),
        2 => Some((Some(compare_notebooks_desc), Some(compare_notes_desc))),
        _ => None,
    };
    if let Some((notebooks, notes)) = funcs {
        (*mgr).notebooks = lst::sort((*mgr).notebooks, notebooks);
        let mut l = (*mgr).notebooks;
        while !l.is_null() {
            let nb = (*l).data as *mut NotebookItem;
            (*nb).notes = lst::sort((*nb).notes, notes);
            l = (*l).next;
        }
    }

    notes_save(app);
    notes_refresh(app);
}

/// TRUE when a notebook is expanded: the collapse / expand toggle collapses
#[no_mangle]
pub unsafe extern "C" fn notes_any_expanded(app: *mut AppData) -> Gboolean {
    let mgr = notes_mgr_of(app);
    let mut l = if mgr.is_null() { null_mut() } else { (*mgr).notebooks };
    while !l.is_null() {
        if (*((*l).data as *mut NotebookItem)).expanded != 0 {
            return 1;
        }
        l = (*l).next;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn notes_toggle_collapse_expand(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let target = (notes_any_expanded(app) == 0) as Gboolean;
    let mut l = (*mgr).notebooks;
    while !l.is_null() {
        (*((*l).data as *mut NotebookItem)).expanded = target;
        l = (*l).next;
    }
    (*mgr).trash_expanded = target;

    notes_save(app);
    notes_refresh(app);
}

#[no_mangle]
pub unsafe extern "C" fn notes_activate_selected(app: *mut AppData) {
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() {
        let name = if (*note).filename.is_null() { (*note).title } else { (*note).filename };
        open_note(app, (*note).type_, name, (*note).title, (*note).path);
    } else if sel == SEL_TRASH_NOTE && !tnote.is_null() {
        let msg = gffi::g_strdup_printf(
            tr_static("Note '%s' is in the Trash bin.\nDo you want to restore it so you can edit it?"), (*tnote).title);
        if notes_confirm(app, tr_static("Restore Note"), msg, tr_static("_Restore"), false) {
            notes_restore_selected(app);
        }
        gffi::g_free(msg.cast());
    } else if sel == SEL_NOTEBOOK || sel == SEL_TRASH {
        // Toggle expand / collapse
        explorer_tree_toggle_expanded((*app).tree, tree_nav_selected(app));
    }
}
