//! Notes view actions (notes/notes.rs): create, edit, convert, export,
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
use crate::notes::notes::{notes_get_root_dir, notes_get_trash_dir, notes_mgr_of, notes_refresh, notes_save,
                          notes_select_path, notes_selected_info, notes_update_open_editors, SEL_NOTE,
                          SEL_NOTEBOOK, SEL_TRASH, SEL_TRASH_NOTE};
use crate::notes::notes_dialogs::{notes_confirm, notes_notice, notes_prompt_note, notes_prompt_notebook, NOTE_TYPE_CANVAS,
                                  NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG};
use crate::notes::notes_store::{NoteItem, NotebookItem, NotesManager, TrashNoteItem};
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::null_mut;

pub(crate) use crate::notes::notebook_icons::NOTEBOOK_ICON_DEFAULT;

extern "C" {
    fn g_rename(oldfilename: *const c_char, newfilename: *const c_char) -> c_int;
    fn g_unlink(filename: *const c_char) -> c_int;
    fn g_rmdir(filename: *const c_char) -> c_int;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
}

/// The bytes of NULL or a C string ("" for NULL)
unsafe fn b<'a>(p: *const c_char) -> &'a [u8] {
    crate::glib::cstr(p).unwrap_or_default()
}

/// A g_malloc'd string as a CString (the string freed)
unsafe fn own(p: *mut c_char) -> CString {
    crate::glib::cstring(&crate::glib::take(p).unwrap_or_default())
}

/// The box of item (by address) taken out of list
fn take_item<T>(list: &mut Vec<Box<T>>, item: *const T) -> Option<Box<T>> {
    let i = list.iter().position(|x| std::ptr::eq(&**x, item))?;
    Some(list.remove(i))
}

/// nb added last to the notebooks of mgr; the notebook
fn push_notebook(mgr: &mut NotesManager, nb: Box<NotebookItem>) -> *mut NotebookItem {
    mgr.notebooks.push(nb);
    mgr.notebooks.last_mut().map_or(null_mut(), |nb| &mut **nb as *mut NotebookItem)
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
        let title = crate::glib::cstr(title).map(String::from_utf8_lossy);
        return canvas_doc_create(&crate::glib::path_from_bytes(crate::glib::cstr(path).unwrap_or_default()), title.as_deref()).is_ok();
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
        canvas_doc_delete(&crate::glib::path_from_bytes(crate::glib::cstr(path).unwrap_or_default()));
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
    let ext = note_type_ext(type_).as_ptr();
    let mut filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), title, ext);
    let mut file_path = build2((*nb).path.as_ptr(), filename);
    // If file exists, find an available unique filename
    let mut counter: c_int = 2;
    while exists(file_path) {
        gffi::g_free(filename.cast());
        gffi::g_free(file_path.cast());
        filename = gffi::g_strdup_printf(c"%s (%d)%s".as_ptr(), title, counter, ext);
        file_path = build2((*nb).path.as_ptr(), filename);
        counter += 1;
    }
    note_create_on_disk(type_, file_path, title);
    (*nb).notes.push(NoteItem::new(b(filename), b(title), b(file_path), type_));
    (*nb).expanded = true;
    notes_save(app);
    gffi::g_free(filename.cast());
    file_path
}

unsafe fn first_notebook(mgr: *mut NotesManager) -> *mut NotebookItem {
    (*mgr).notebooks.first_mut().map_or(null_mut(), |nb| &mut **nb as *mut NotebookItem)
}

pub unsafe extern "C" fn notes_new_note(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let mut target_nb: *mut NotebookItem = null_mut();
    let sel = notes_selected_info(app, &mut target_nb, null_mut(), null_mut());
    if sel == SEL_TRASH || sel == SEL_TRASH_NOTE || target_nb.is_null() {
        if !(*mgr).notebooks.is_empty() {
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
                          false, None, null_mut(), false, &mut title, &mut type_)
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

pub unsafe extern "C" fn notes_new_canvas(app: *mut AppData) -> *mut GtkWidget {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return null_mut();
    }
    let mut target_nb: *mut NotebookItem = null_mut();
    let sel = notes_selected_info(app, &mut target_nb, null_mut(), null_mut());
    if sel == SEL_TRASH || sel == SEL_TRASH_NOTE || target_nb.is_null() {
        target_nb = if !(*mgr).notebooks.is_empty() {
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
    if let Some(nb) = (*mgr).notebooks.iter_mut().find(|nb| nb.name.to_bytes() == b(name)) {
        return &mut **nb;
    }
    let root = notes_get_root_dir();
    let dir_path = build2(root, name);
    gffi::g_free(root.cast());
    g_mkdir_with_parents(dir_path, 0o755);
    let nb = push_notebook(&mut *mgr, NotebookItem::new(b(name), Some(NOTEBOOK_ICON_DEFAULT.to_bytes()), b(dir_path)));
    gffi::g_free(dir_path.cast());
    nb
}

/// A notebook or note name: not empty, no '/', not hidden
unsafe fn notes_valid_name(name: *const c_char) -> bool {
    !name.is_null() && *name != 0 && *name != b'.' as c_char && libc::strchr(name, b'/' as c_int).is_null()
}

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
    let ext_len = file_extension(crate::glib::cstr(name).unwrap_or_default()).len();
    let by_filename = note_type_has_note_ext(crate::glib::cstr(name).unwrap_or_default());

    for nb in (*mgr).notebooks.iter_mut() {
        if !nb_name.is_null() && nb.name.to_bytes() != b(nb_name) {
            continue;
        }
        let found = nb.notes.iter().find(|note| if by_filename { &note.filename } else { &note.title }.to_bytes() == b(name));
        if let Some(note) = found {
            let path = gffi::g_strdup(note.path.as_ptr());
            nb.expanded = true;
            gffi::g_free(nb_name.cast());
            return path;
        }
    }

    // Not found: create it, in the named notebook or the first one
    let nb = if !nb_name.is_null() {
        notes_ensure_notebook(mgr, nb_name)
    } else if !(*mgr).notebooks.is_empty() {
        first_notebook(mgr)
    } else {
        notes_ensure_notebook(mgr, c"General".as_ptr())
    };
    gffi::g_free(nb_name.cast());

    let title;
    let filename;
    let type_;
    if by_filename {
        title = gffi::g_strndup(name, libc::strlen(name) - ext_len - 1);
        filename = gffi::g_strdup(name);
        type_ = note_type_from_filename(crate::glib::cstr(name).unwrap_or_default());
    } else {
        title = gffi::g_strdup(name);
        type_ = NOTE_TYPE_MARKDOWN;
        filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), title, note_type_ext(type_).as_ptr());
    }
    let file_path = build2((*nb).path.as_ptr(), filename);
    if !exists(file_path) && !note_create_on_disk(type_, file_path, title) {
        gffi::g_free(title.cast());
        gffi::g_free(filename.cast());
        gffi::g_free(file_path.cast());
        return null_mut();
    }
    (*nb).notes.push(NoteItem::new(b(filename), b(title), b(file_path), type_));
    (*nb).expanded = true;
    notes_save(app);
    gffi::g_free(title.cast());
    gffi::g_free(filename.cast());
    file_path
}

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

    push_notebook(&mut *mgr, NotebookItem::new(b(name), crate::glib::cstr(icon), b(dir_path)));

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
        load_file_content(app, (*note).filename.as_ptr(), (*note).path.as_ptr());
    }
}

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

    let ext = note_type_ext(target_type).as_ptr();
    let new_filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), (*note).title.as_ptr(), ext);
    let new_path = build2((*nb).path.as_ptr(), new_filename);

    if exists(new_path) && gffi::g_strcmp0(new_path, (*note).path.as_ptr()) != 0 {
        notes_notice(app, tr_static("Note Exists"),
                     tr_static("A note with this name and format already exists in this notebook."));
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
        return;
    }

    if g_rename((*note).path.as_ptr(), new_path) == 0 {
        notes_update_open_editors(app, (*note).path.as_ptr(), new_path, (*note).title.as_ptr());
        (*note).filename = own(new_filename);
        (*note).path = own(new_path);
        (*note).type_ = target_type;

        notes_save(app);
        notes_refresh(app);

        reload_preview(app, note);
    } else {
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
    }
}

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
    let path = match canvas_doc_export_markdown(&crate::glib::path_from_bytes((*note).path.as_bytes())) {
        Ok(path) => crate::glib::cstring(&crate::glib::path_bytes(&path)),
        Err(error) => {
            let message = crate::glib::cstring(error.message().as_bytes());
            notes_notice(app, tr_static("Export Failed"), message.as_ptr());
            return;
        }
    };
    let path = path.as_ptr();
    let filename = gffi::g_path_get_basename(path);
    let title = gffi::g_strndup(filename, libc::strlen(filename) - ".md".len());
    let md = NoteItem::new(b(filename), b(title), b(path), NOTE_TYPE_MARKDOWN);
    // after the note (first when not found, as g_list_insert() at 0)
    let at = (*nb).notes.iter().position(|n| std::ptr::eq(&**n, note)).map_or(0, |i| i + 1);
    (*nb).notes.insert(at, md);
    notes_save(app);
    notes_refresh(app);
    notes_select_path(app, path);
    gffi::g_free(title.cast());
    gffi::g_free(filename.cast());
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
    let notebooks: Vec<*mut NotebookItem> = (*mgr).notebooks.iter_mut().map(|nb| &mut **nb as *mut NotebookItem).collect();
    if !notes_prompt_note((*app).window, tr_static("Edit Note"), tr_static("_Save"), (*note).title.as_ptr(), (*note).type_, true,
                          Some(&notebooks), &mut dest_nb, focus_notebook, &mut new_title, &mut new_type)
    {
        return;
    }

    let title_changed = gffi::g_strcmp0(new_title, (*note).title.as_ptr()) != 0;
    let type_changed = new_type != (*note).type_;
    let nb_changed = dest_nb != nb;

    if !title_changed && !type_changed && !nb_changed {
        gffi::g_free(new_title.cast());
        return;
    }

    let ext = note_type_ext(new_type).as_ptr();
    let new_filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), new_title, ext);
    let new_path = build2((*dest_nb).path.as_ptr(), new_filename);

    if exists(new_path) && gffi::g_strcmp0(new_path, (*note).path.as_ptr()) != 0 {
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

    if g_rename((*note).path.as_ptr(), new_path) != 0 {
        gffi::g_free(new_title.cast());
        gffi::g_free(new_filename.cast());
        gffi::g_free(new_path.cast());
        return;
    }

    notes_update_open_editors(app, (*note).path.as_ptr(), new_path, new_title);
    (*note).filename = own(new_filename);
    (*note).title = own(new_title);
    (*note).path = own(new_path);
    (*note).type_ = new_type;

    if nb_changed {
        if let Some(moved) = take_item(&mut (*nb).notes, note) {
            (*dest_nb).notes.push(moved);
        }
        (*dest_nb).expanded = true;
    }

    notes_save(app);
    notes_refresh(app);
    if nb_changed {
        notes_select_path(app, (*note).path.as_ptr());
    }

    reload_preview(app, note);
}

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
        if !notes_prompt_notebook((*app).window, tr_static("Edit Notebook"), tr_static("_Save"), (*nb).name.as_ptr(),
                                  (*nb).icon.as_ptr(), &mut new_name, &mut new_icon)
        {
            return;
        }

        let name_changed = gffi::g_strcmp0(new_name, (*nb).name.as_ptr()) != 0;
        let icon_changed = gffi::g_strcmp0(new_icon, (*nb).icon.as_ptr()) != 0;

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

            if g_rename((*nb).path.as_ptr(), new_dir) != 0 {
                gffi::g_free(new_name.cast());
                gffi::g_free(new_icon.cast());
                gffi::g_free(new_dir.cast());
                return;
            }

            notes_update_open_editors(app, (*nb).path.as_ptr(), new_dir, std::ptr::null());
            (*nb).name = own(new_name);
            (*nb).path = own(new_dir);

            // Update paths of all notes inside
            let nb = &mut *nb;
            for n in nb.notes.iter_mut() {
                n.path = crate::glib::cstring(&crate::glib::build_filename(nb.path.to_bytes(), n.filename.to_bytes()));
            }
        } else {
            gffi::g_free(new_name.cast());
        }

        if icon_changed {
            (*nb).icon = own(new_icon);
        } else {
            gffi::g_free(new_icon.cast());
        }

        notes_save(app);
        notes_refresh(app);
    }
}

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
    if (*mgr).notebooks.len() < 2 {
        notes_notice(app, tr_static("Move Note"),
                     tr_static("There are no other notebooks to move this note to. Create another notebook first."));
        return;
    }

    // Moving is part of the edit dialog: open it on the notebook choice
    notes_edit_note(app, src_nb, note, true);
}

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
        let trash_filename = gffi::g_strdup_printf(c"%ld_%s".as_ptr(), now() as libc::c_long, (*note).filename.as_ptr());
        let trash_path = build2(trash_dir, trash_filename);
        gffi::g_free(trash_dir.cast());

        canvas_view_close_path(app, (*note).path.as_ptr());
        if g_rename((*note).path.as_ptr(), trash_path) == 0 {
            let item = TrashNoteItem::new(b(trash_filename), (*note).title.to_bytes(), b(trash_path), (*nb).name.to_bytes(), now(), (*note).type_);
            (*mgr).trash.push(item);

            drop(take_item(&mut (*nb).notes, note));

            notes_save(app);
            notes_refresh(app);
        }
        gffi::g_free(trash_filename.cast());
        gffi::g_free(trash_path.cast());
    } else if sel == SEL_NOTEBOOK && !nb.is_null() {
        let count = (*nb).notes.len() as c_uint;
        let format = ntr("Move notebook '%s' and its %u note to Trash?", "Move notebook '%s' and its %u notes to Trash?",
                         count as u64);
        let msg = gffi::g_strdup_printf(format.as_ptr(), (*nb).name.as_ptr(), count as c_uint);
        if !notes_confirm(app, tr_static("Delete Notebook"), msg, tr_static("_Move to Trash"), true) {
            gffi::g_free(msg.cast());
            return;
        }
        gffi::g_free(msg.cast());

        canvas_view_close_path(app, (*nb).path.as_ptr());
        let trash_dir = notes_get_trash_dir();
        for n in (*nb).notes.iter() {
            let t_filename = gffi::g_strdup_printf(c"%ld_%s".as_ptr(), now() as libc::c_long, n.filename.as_ptr());
            let t_path = build2(trash_dir, t_filename);
            if g_rename(n.path.as_ptr(), t_path) == 0 {
                let titem = TrashNoteItem::new(b(t_filename), n.title.to_bytes(), b(t_path), (*nb).name.to_bytes(), now(), n.type_);
                (*mgr).trash.push(titem);
            }
            gffi::g_free(t_filename.cast());
            gffi::g_free(t_path.cast());
        }
        gffi::g_free(trash_dir.cast());

        g_rmdir((*nb).path.as_ptr());
        drop(take_item(&mut (*mgr).notebooks, nb));

        notes_save(app);
        notes_refresh(app);
    } else if sel == SEL_TRASH_NOTE && !tnote.is_null() {
        // Permanently delete from trash
        let msg = gffi::g_strdup_printf(tr_static("Permanently delete '%s'? This action cannot be undone."), (*tnote).title.as_ptr());
        if notes_confirm(app, tr_static("Delete Permanently"), msg, tr_static("_Delete"), true) {
            note_delete_on_disk(app, (*tnote).type_, (*tnote).path.as_ptr());
            drop(take_item(&mut (*mgr).trash, tnote));

            notes_save(app);
            notes_refresh(app);
        }
        gffi::g_free(msg.cast());
    } else if sel == SEL_TRASH {
        notes_empty_trash(app);
    }
}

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
    if let Some(nb) = (*mgr).notebooks.iter_mut().find(|nb| nb.name == (*tnote).original_nb) {
        dest_nb = &mut **nb;
    }
    if dest_nb.is_null() && !(*mgr).notebooks.is_empty() {
        dest_nb = first_notebook(mgr);
    }
    if dest_nb.is_null() {
        // Recreate original notebook if none exist
        let root = notes_get_root_dir();
        let nb_name = (*tnote).original_nb.as_ptr();
        let nb_path = build2(root, nb_name);
        gffi::g_free(root.cast());
        g_mkdir_with_parents(nb_path, 0o755);
        dest_nb = push_notebook(&mut *mgr, NotebookItem::new(b(nb_name), Some(NOTEBOOK_ICON_DEFAULT.to_bytes()), b(nb_path)));
        gffi::g_free(nb_path.cast());
    }

    let ext = note_type_ext((*tnote).type_).as_ptr();
    let mut note_filename = gffi::g_strdup_printf(c"%s%s".as_ptr(), (*tnote).title.as_ptr(), ext);
    let mut target_path = build2((*dest_nb).path.as_ptr(), note_filename);

    if exists(target_path) {
        let mut counter: c_int = 2;
        loop {
            gffi::g_free(note_filename.cast());
            gffi::g_free(target_path.cast());
            note_filename = gffi::g_strdup_printf(c"%s (%d)%s".as_ptr(), (*tnote).title.as_ptr(), counter, ext);
            counter += 1;
            target_path = build2((*dest_nb).path.as_ptr(), note_filename);
            if !exists(target_path) {
                break;
            }
        }
    }

    if g_rename((*tnote).path.as_ptr(), target_path) == 0 {
        let item = NoteItem::new(b(note_filename), (*tnote).title.to_bytes(), b(target_path), (*tnote).type_);
        (*dest_nb).notes.push(item);
        (*dest_nb).expanded = true;

        drop(take_item(&mut (*mgr).trash, tnote));

        notes_save(app);
        notes_refresh(app);

        notes_select_path(app, target_path);
    }

    gffi::g_free(note_filename.cast());
    gffi::g_free(target_path.cast());
}

pub unsafe extern "C" fn notes_empty_trash(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let count = (*mgr).trash.len() as c_uint;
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

    for t in (*mgr).trash.iter() {
        note_delete_on_disk(app, t.type_, t.path.as_ptr());
    }
    (*mgr).trash.clear();

    notes_save(app);
    notes_refresh(app);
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
    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, &mut tnote);

    if sel == SEL_NOTE && !note.is_null() {
        let name = if (*note).filename.is_empty() { &(*note).title } else { &(*note).filename };
        open_note(app, (*note).type_, name.as_ptr(), (*note).title.as_ptr(), (*note).path.as_ptr());
    } else if sel == SEL_TRASH_NOTE && !tnote.is_null() {
        let msg = gffi::g_strdup_printf(
            tr_static("Note '%s' is in the Trash bin.\nDo you want to restore it so you can edit it?"), (*tnote).title.as_ptr());
        if notes_confirm(app, tr_static("Restore Note"), msg, tr_static("_Restore"), false) {
            notes_restore_selected(app);
        }
        gffi::g_free(msg.cast());
    } else if sel == SEL_NOTEBOOK || sel == SEL_TRASH {
        // Toggle expand / collapse
        explorer_tree_toggle_expanded((*app).tree, tree_nav_selected(app));
    }
}
