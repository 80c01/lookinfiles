//! Notes & Notebooks Manager (src/notes/notes.h): notebooks of notes and a
//! trash bin in the explorer panel (rows, selection, keys, context menu),
//! saved to notes.xml and the note files under the notes directory of the
//! configuration (notes_store.h). The actions are in notes_actions.rs, the
//! dialogs in notes_dialogs.rs.

use crate::canvas::canvas_view::canvas_view_path_moved;
use crate::editor::editor::editor_apply_language;
use crate::editor::editor_modes::editor_tab_label_update;
use crate::explorer::explorer_tree::{explorer_tree_clear, explorer_tree_get_root, explorer_tree_row_at, explorer_tree_set_expanded,
                                     explorer_tree_unselect_all};
use crate::explorer::tree_nav::{reveal_row, reveal_row_quietly, select_first_row, select_row, tree_nav_block_selection_handler,
                                tree_nav_selected, tree_nav_unblock_selection_handler};
use crate::core::app_events::app_emit;
use crate::core::app_paths::app_config_dir;
use crate::core::app_types::{AppData, EditorTab};
use crate::explorer::explorer_row::{explorer_row_append, explorer_row_append_container, explorer_row_child,
                                    explorer_row_find_by_path, explorer_row_is, explorer_row_n_children,
                                    explorer_row_set_badge, explorer_row_set_glyph, explorer_row_set_icon_name,
                                    explorer_row_set_label, ExplorerRow};
use crate::gettext::tr_static;
use crate::glib::Gboolean;
use crate::notes::note_types::{note_type_badge, note_type_ext};
use crate::notes::notes_actions::{notes_activate_selected, notes_convert_selected_type, notes_delete_selected,
                                  notes_edit_selected, notes_empty_trash, notes_export_selected_markdown,
                                  notes_move_reorder, notes_move_selected, notes_new_note, notes_new_notebook,
                                  notes_restore_selected, notes_toggle_collapse_expand, notes_toggle_sort};
use crate::notes::notes_dialogs::{connect, NOTE_TYPE_CANVAS, NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG, NOTE_TYPE_TEXT};
use crate::notes::notes_store::{notes_store_free, notes_store_load, notes_store_save, NoteItem, NotebookItem,
                                NotesManager, TrashNoteItem};
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_SYN_CONTROL, PAL_SYN_FUNCTION, PAL_SYN_TYPE};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// SIDEBAR_VIEW_NOTES (app_types.h)
const SIDEBAR_VIEW_NOTES: c_int = 2;
/// APP_EVENT_CHROME_CHANGED, APP_EVENT_PREVIEW_STALE (app_events.h)
const APP_EVENT_CHROME_CHANGED: c_int = 0;
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// NOTES_STORE_TRASH (notes_store.h)
const NOTES_STORE_TRASH: &std::ffi::CStr = c".trash";

/// What the selected row of the Notes view is (NotesSelectionType)
pub(crate) const SEL_NONE: c_int = 0;
pub(crate) const SEL_NOTEBOOK: c_int = 1;
pub(crate) const SEL_NOTE: c_int = 2;
pub(crate) const SEL_TRASH: c_int = 3;
pub(crate) const SEL_TRASH_NOTE: c_int = 4;

const NOTE_ACTION_OPEN: c_int = 1;
const NOTE_ACTION_NEW_NOTE: c_int = 2;
const NOTE_ACTION_NEW_NOTEBOOK: c_int = 3;
const NOTE_ACTION_RENAME: c_int = 4;
const NOTE_ACTION_MOVE: c_int = 5;
const NOTE_ACTION_DELETE: c_int = 6;
const NOTE_ACTION_RESTORE: c_int = 7;
const NOTE_ACTION_EMPTY_TRASH: c_int = 8;
const NOTE_ACTION_MOVE_UP: c_int = 9;
const NOTE_ACTION_MOVE_DOWN: c_int = 10;
const NOTE_ACTION_SORT: c_int = 11;
const NOTE_ACTION_COLLAPSE: c_int = 12;
const NOTE_ACTION_CONVERT_TEXT: c_int = 13;
const NOTE_ACTION_CONVERT_MARKDOWN: c_int = 14;
const NOTE_ACTION_CONVERT_ORG: c_int = 15;
const NOTE_ACTION_EXPORT_MARKDOWN: c_int = 16;

extern "C" {
    fn g_rename(oldfilename: *const c_char, newfilename: *const c_char) -> c_int;
    fn g_rmdir(filename: *const c_char) -> c_int;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
}

unsafe fn build2(a: *const c_char, b: *const c_char) -> *mut c_char {
    gffi::g_build_filename(a, b, std::ptr::null::<c_char>())
}

/// GLib list functions on the lists of notes_store.rs
pub(crate) mod lst {
    use crate::notes::notes_store::GList;
    use gtk4::glib::ffi as gffi;
    use std::ffi::{c_int, c_uint, c_void};

    pub(crate) unsafe fn append(l: *mut GList, data: *mut c_void) -> *mut GList {
        gffi::g_list_append(l.cast(), data).cast()
    }
    pub(crate) unsafe fn remove(l: *mut GList, data: *const c_void) -> *mut GList {
        gffi::g_list_remove(l.cast(), data).cast()
    }
    pub(crate) unsafe fn insert(l: *mut GList, data: *mut c_void, position: c_int) -> *mut GList {
        gffi::g_list_insert(l.cast(), data, position).cast()
    }
    pub(crate) unsafe fn index(l: *mut GList, data: *const c_void) -> c_int {
        gffi::g_list_index(l.cast(), data)
    }
    pub(crate) unsafe fn find(l: *mut GList, data: *const c_void) -> *mut GList {
        gffi::g_list_find(l.cast(), data).cast()
    }
    pub(crate) unsafe fn length(l: *mut GList) -> c_uint {
        gffi::g_list_length(l.cast())
    }
    pub(crate) unsafe fn sort(l: *mut GList, compare: gffi::GCompareFunc) -> *mut GList {
        gffi::g_list_sort(l.cast(), compare).cast()
    }
    pub(crate) unsafe fn free_full(l: *mut GList, free: gffi::GDestroyNotify) {
        gffi::g_list_free_full(l.cast(), free)
    }
}

/// app->notes_mgr, or NULL
pub(crate) unsafe fn notes_mgr_of(app: *mut AppData) -> *mut NotesManager {
    if app.is_null() {
        null_mut()
    } else {
        (*app).notes_mgr.cast()
    }
}

/// Helper to get root notes directory
#[no_mangle]
pub unsafe extern "C" fn notes_get_root_dir() -> *mut c_char {
    let cfg_dir = app_config_dir();
    let dir = build2(cfg_dir, c"notes".as_ptr());
    gffi::g_free(cfg_dir.cast());
    g_mkdir_with_parents(dir, 0o755);
    dir
}

/// The trash directory of the notes, created if missing. Caller frees.
pub(crate) unsafe fn notes_get_trash_dir() -> *mut c_char {
    let root = notes_get_root_dir();
    let trash = build2(root, NOTES_STORE_TRASH.as_ptr());
    g_mkdir_with_parents(trash, 0o755);
    gffi::g_free(root.cast());
    trash
}

/* ------------------------------------------------------------------------- */
/* Saving                                                                    */
/* ------------------------------------------------------------------------- */

#[no_mangle]
pub unsafe extern "C" fn notes_save(app: *mut AppData) {
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }
    let mut error: *mut gffi::GError = null_mut();
    if notes_store_save(mgr, (&mut error as *mut *mut gffi::GError).cast()) == 0 {
        gffi::g_printerr(c"[ Notes manifest not saved: %s ]\n".as_ptr(), (*error).message);
        gffi::g_clear_error(&mut error);
    }
}

/* ------------------------------------------------------------------------- */
/* Initialization and legacy migration                                       */
/* ------------------------------------------------------------------------- */

unsafe fn notes_migrate_legacy_buffers() {
    let cfg_dir = app_config_dir();
    let old_buf_dir = build2(cfg_dir, c"buffers".as_ptr());
    gffi::g_free(cfg_dir.cast());
    if gffi::g_file_test(old_buf_dir, gffi::G_FILE_TEST_IS_DIR) == 0 {
        gffi::g_free(old_buf_dir.cast());
        return;
    }

    let notes_root = notes_get_root_dir();
    let default_nb_dir = build2(notes_root, c"General".as_ptr());
    g_mkdir_with_parents(default_nb_dir, 0o755);

    let d = gffi::g_dir_open(old_buf_dir, 0, null_mut());
    if !d.is_null() {
        loop {
            let name = gffi::g_dir_read_name(d);
            if name.is_null() {
                break;
            }
            if *name == b'.' as c_char {
                continue;
            }
            let old_item = build2(old_buf_dir, name);
            if gffi::g_file_test(old_item, gffi::G_FILE_TEST_IS_DIR) != 0 {
                // Directory in buffers becomes a notebook
                let target_nb = build2(notes_root, name);
                g_rename(old_item, target_nb);
                gffi::g_free(target_nb.cast());
            } else {
                // File moves to General
                let target_file = build2(default_nb_dir, name);
                g_rename(old_item, target_file);
                gffi::g_free(target_file.cast());
            }
            gffi::g_free(old_item.cast());
        }
        gffi::g_dir_close(d);
    }
    g_rmdir(old_buf_dir);
    gffi::g_free(default_nb_dir.cast());
    gffi::g_free(notes_root.cast());
    gffi::g_free(old_buf_dir.cast());
}

#[no_mangle]
pub unsafe extern "C" fn notes_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    notes_migrate_legacy_buffers();
    let root = notes_get_root_dir();
    (*app).notes_mgr = notes_store_load(root).cast();
    gffi::g_free(root.cast());
    notes_save(app);
}

#[no_mangle]
pub unsafe extern "C" fn notes_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let mgr = notes_mgr_of(app);
    (*app).notes_mgr = null_mut();
    if !mgr.is_null() {
        notes_store_free(mgr);
    }
}

/* ------------------------------------------------------------------------- */
/* Explorer Rows                                                             */
/* ------------------------------------------------------------------------- */

/// A notebook row shows the icon its user chose
unsafe fn apply_notebook_icon(row: *mut ExplorerRow, nb: *const NotebookItem) {
    explorer_row_set_glyph(row, (*nb).icon);
    explorer_row_set_label(row, (*nb).name);
}

/// A note shows the VS Code icon of its type's extension (.md, .org...)
unsafe fn apply_note_icon(row: *mut ExplorerRow, type_: c_int) {
    let name = gffi::g_strconcat(c"note".as_ptr(), note_type_ext(type_), std::ptr::null::<c_char>());
    explorer_row_set_icon_name(row, name);
    gffi::g_free(name.cast());
}

/// A count in the faint colour
unsafe fn count_badge(n: c_uint) -> *mut c_char {
    gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(), palette_color(PAL_FG_FAINT as c_int), n)
}

#[no_mangle]
pub unsafe extern "C" fn notes_append_rows(root: *mut ExplorerRow, app: *mut AppData) {
    if root.is_null() || app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return;
    }
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    // 1. Notebooks
    let mut l = (*mgr).notebooks;
    while !l.is_null() {
        let nb = (*l).data as *mut NotebookItem;
        l = (*l).next;
        let nb_row = explorer_row_append_container(root, c"notebook".as_ptr(), (*nb).name, (*nb).name, (*nb).path);
        apply_notebook_icon(nb_row, nb);
        let n_notes = lst::length((*nb).notes);
        if n_notes > 0 {
            let badge = count_badge(n_notes);
            explorer_row_set_badge(nb_row, badge);
            gffi::g_free(badge.cast());
        }

        if (*nb).notes.is_null() {
            explorer_row_append(nb_row, c"-".as_ptr(), c"".as_ptr(), tr_static("  (empty)"), c"".as_ptr());
        } else {
            let mut nl = (*nb).notes;
            while !nl.is_null() {
                let note = (*nl).data as *mut NoteItem;
                nl = (*nl).next;
                let row = explorer_row_append(nb_row, c"note".as_ptr(), (*note).title, (*note).title, (*note).path);
                apply_note_icon(row, (*note).type_);
                let badge = note_type_badge((*note).type_);
                let badge_role = if (*note).type_ == NOTE_TYPE_ORG {
                    PAL_SYN_CONTROL
                } else if (*note).type_ == NOTE_TYPE_CANVAS {
                    PAL_SYN_FUNCTION
                } else {
                    PAL_SYN_TYPE
                };
                let type_badge = if *badge != 0 {
                    gffi::g_markup_printf_escaped(c"<span foreground=\"%s\" size=\"small\">%s</span>".as_ptr(),
                                                  palette_color(badge_role as c_int), badge)
                } else {
                    gffi::g_strdup(c"".as_ptr())
                };
                explorer_row_set_badge(row, type_badge);
                gffi::g_free(type_badge.cast());
            }
        }
    }

    // 2. Trash Bin
    let trash_dir = notes_get_trash_dir();
    let n_trash = lst::length((*mgr).trash);
    let t_label = gffi::g_strdup(if n_trash == 0 { tr_static("Trash (empty)") } else { tr_static("Trash") });
    let trash_row = explorer_row_append_container(root, c"trash".as_ptr(), c"Trash".as_ptr(), t_label, trash_dir);
    explorer_row_set_glyph(trash_row, c"trash".as_ptr());
    gffi::g_free(trash_dir.cast());
    gffi::g_free(t_label.cast());
    if n_trash > 0 {
        let t_badge = count_badge(n_trash);
        explorer_row_set_badge(trash_row, t_badge);
        gffi::g_free(t_badge.cast());
    }

    if (*mgr).trash.is_null() {
        explorer_row_append(trash_row, c"-".as_ptr(), c"".as_ptr(), tr_static("  (trash is empty)"), c"".as_ptr());
    } else {
        let mut tl = (*mgr).trash;
        while !tl.is_null() {
            let tnote = (*tl).data as *mut TrashNoteItem;
            tl = (*tl).next;
            let origin = if (*tnote).original_nb.is_null() { c"General".as_ptr() } else { (*tnote).original_nb as *const c_char };
            let origin_badge =
                gffi::g_markup_printf_escaped(tr_static("<span foreground=\"%s\" size=\"small\">from %s</span>"),
                                              palette_color(PAL_FG_FAINT as c_int), origin);
            let row = explorer_row_append(trash_row, c"trash_note".as_ptr(), (*tnote).title, (*tnote).title, (*tnote).path);
            apply_note_icon(row, (*tnote).type_);
            explorer_row_set_badge(row, origin_badge);
            gffi::g_free(origin_badge.cast());
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_reexpand(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return;
    }
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return;
    }

    let root = explorer_tree_get_root((*app).tree);
    let mut i: c_uint = 0;
    while i < explorer_row_n_children(root) {
        let row = explorer_row_child(root, i);
        i += 1;
        if explorer_row_is(row, c"notebook".as_ptr()) != 0 {
            let mut l = (*mgr).notebooks;
            while !l.is_null() {
                let nb = (*l).data as *mut NotebookItem;
                if gffi::g_strcmp0((*nb).name, (*row).name) == 0 && (*nb).expanded != 0 {
                    explorer_tree_set_expanded((*app).tree, row, 1);
                    break;
                }
                l = (*l).next;
            }
        } else if explorer_row_is(row, c"trash".as_ptr()) != 0 && (*mgr).trash_expanded != 0 {
            explorer_tree_set_expanded((*app).tree, row, 1);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn notes_handle_row_toggled(app: *mut AppData, row: *mut ExplorerRow, expanded: Gboolean) -> Gboolean {
    if app.is_null() || row.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return 0;
    }
    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return 0;
    }

    if explorer_row_is(row, c"notebook".as_ptr()) != 0 {
        let mut l = (*mgr).notebooks;
        while !l.is_null() {
            let nb = (*l).data as *mut NotebookItem;
            if gffi::g_strcmp0((*nb).name, (*row).name) == 0 {
                (*nb).expanded = expanded;
                notes_save(app);
                apply_notebook_icon(row, nb);
                break;
            }
            l = (*l).next;
        }
        1
    } else if explorer_row_is(row, c"trash".as_ptr()) != 0 {
        (*mgr).trash_expanded = expanded;
        notes_save(app);
        1
    } else {
        0
    }
}

/// Select the row of a note or notebook by path, showing it if needed
pub(crate) unsafe fn notes_select_path(app: *mut AppData, path: *const c_char) {
    let row = explorer_row_find_by_path(explorer_tree_get_root((*app).tree), path);
    reveal_row(app, row);
}

#[no_mangle]
pub unsafe extern "C" fn notes_refresh(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return;
    }

    let selected = tree_nav_selected(app);
    let sel_path = if !selected.is_null() && *(*selected).path != 0 { gffi::g_strdup((*selected).path) } else { null_mut() };

    tree_nav_block_selection_handler(app);
    explorer_tree_clear((*app).tree);
    notes_append_rows(explorer_tree_get_root((*app).tree), app);
    notes_reexpand(app);
    tree_nav_unblock_selection_handler(app);

    let row = explorer_row_find_by_path(explorer_tree_get_root((*app).tree), sel_path);
    // The same row again (e.g. a note saved): its preview is re-rendered
    // without bringing the preview tab in front of the editor
    if !row.is_null() && reveal_row_quietly(app, row) != 0 {
        app_emit(app, APP_EVENT_PREVIEW_STALE);
    } else {
        select_first_row(app);
    }
    gffi::g_free(sel_path.cast());
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/* ------------------------------------------------------------------------- */
/* Selection Helpers                                                         */
/* ------------------------------------------------------------------------- */

/// The selected row of the Notes view and its items (each out may be NULL)
pub(crate) unsafe fn notes_selected_info(app: *mut AppData, out_nb: *mut *mut NotebookItem, out_note: *mut *mut NoteItem,
                                         out_trash: *mut *mut TrashNoteItem) -> c_int {
    if !out_nb.is_null() {
        *out_nb = null_mut();
    }
    if !out_note.is_null() {
        *out_note = null_mut();
    }
    if !out_trash.is_null() {
        *out_trash = null_mut();
    }
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return SEL_NONE;
    }

    let row = tree_nav_selected(app);
    if row.is_null() {
        return SEL_NONE;
    }

    let mgr = notes_mgr_of(app);
    if mgr.is_null() {
        return SEL_NONE;
    }

    let type_ = (*row).type_;
    let path = (*row).path;
    let name = (*row).name;

    if gffi::g_strcmp0(type_, c"notebook".as_ptr()) == 0 {
        let mut l = (*mgr).notebooks;
        while !l.is_null() {
            let nb = (*l).data as *mut NotebookItem;
            if gffi::g_strcmp0((*nb).name, name) == 0 || (!path.is_null() && gffi::g_strcmp0((*nb).path, path) == 0) {
                if !out_nb.is_null() {
                    *out_nb = nb;
                }
                return SEL_NOTEBOOK;
            }
            l = (*l).next;
        }
    } else if gffi::g_strcmp0(type_, c"note".as_ptr()) == 0 && !path.is_null() {
        let mut l = (*mgr).notebooks;
        while !l.is_null() {
            let nb = (*l).data as *mut NotebookItem;
            let mut nl = (*nb).notes;
            while !nl.is_null() {
                let note = (*nl).data as *mut NoteItem;
                if gffi::g_strcmp0((*note).path, path) == 0 {
                    if !out_nb.is_null() {
                        *out_nb = nb;
                    }
                    if !out_note.is_null() {
                        *out_note = note;
                    }
                    return SEL_NOTE;
                }
                nl = (*nl).next;
            }
            l = (*l).next;
        }
    } else if gffi::g_strcmp0(type_, c"trash".as_ptr()) == 0 {
        return SEL_TRASH;
    } else if gffi::g_strcmp0(type_, c"trash_note".as_ptr()) == 0 && !path.is_null() {
        let mut tl = (*mgr).trash;
        while !tl.is_null() {
            let t = (*tl).data as *mut TrashNoteItem;
            if gffi::g_strcmp0((*t).path, path) == 0 {
                if !out_trash.is_null() {
                    *out_trash = t;
                }
                return SEL_TRASH_NOTE;
            }
            tl = (*tl).next;
        }
    }
    SEL_NONE
}

/// Editor tabs of every workspace on old_path follow the note to new_path
pub(crate) unsafe fn notes_update_open_editors(app: *mut AppData, old_path: *const c_char, new_path: *const c_char,
                                               new_name: *const c_char) {
    if app.is_null() || old_path.is_null() || new_path.is_null() {
        return;
    }
    let old_len = libc::strlen(old_path);
    for w in 0..(*app).num_workspaces.max(0) as usize {
        let mut l = (*app).workspaces[w].editors;
        while !l.is_null() {
            let tab = (*l).data as *mut EditorTab;
            l = (*l).next;
            if tab.is_null() || (*tab).path.is_null() {
                continue;
            }
            if gffi::g_strcmp0((*tab).path, old_path) == 0 {
                gffi::g_free((*tab).path.cast());
                (*tab).path = gffi::g_strdup(new_path);
                if !new_name.is_null() {
                    gffi::g_free((*tab).name.cast());
                    (*tab).name = gffi::g_strdup(new_name);
                }
                editor_tab_label_update(tab);
                if !new_name.is_null() {
                    editor_apply_language((*tab).buffer, new_name);
                }
            } else if gffi::g_str_has_prefix((*tab).path, old_path) != 0
                && matches!(*(*tab).path.add(old_len) as u8, b'/' | 0)
            {
                let sub = gffi::g_strdup_printf(c"%s%s".as_ptr(), new_path, (*tab).path.add(old_len));
                gffi::g_free((*tab).path.cast());
                (*tab).path = sub;
            }
        }
    }
    canvas_view_path_moved(app, old_path, new_path, new_name);
}

/* ------------------------------------------------------------------------- */
/* Keyboard Handler                                                          */
/* ------------------------------------------------------------------------- */

#[no_mangle]
pub unsafe extern "C" fn notes_handle_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return 0;
    }
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    if state & gdk::GDK_ALT_MASK != 0 {
        return 0;
    }

    match keyval as c_int {
        gdk::GDK_KEY_a => {
            if ctrl {
                return 0; // Ctrl+A: toggle bookmarks
            }
            notes_new_note(app);
        }
        gdk::GDK_KEY_A => {
            if ctrl {
                return 0;
            }
            notes_new_notebook(app);
        }
        gdk::GDK_KEY_r | gdk::GDK_KEY_R => {
            if !ctrl && keyval as c_int == gdk::GDK_KEY_R {
                notes_restore_selected(app);
            } else {
                notes_edit_selected(app);
            }
        }
        gdk::GDK_KEY_F2 => notes_edit_selected(app),
        gdk::GDK_KEY_m => notes_move_selected(app),
        gdk::GDK_KEY_d | gdk::GDK_KEY_D => {
            if ctrl {
                return 0;
            }
            notes_delete_selected(app);
        }
        gdk::GDK_KEY_Delete | gdk::GDK_KEY_KP_Delete => notes_delete_selected(app),
        gdk::GDK_KEY_J => {
            if ctrl {
                return 0;
            }
            notes_move_reorder(app, 1);
        }
        gdk::GDK_KEY_K => {
            if ctrl {
                return 0;
            }
            notes_move_reorder(app, -1);
        }
        _ => return 0,
    }

    (*app).nav_prefix = 0; // NAV_PREFIX_NONE
    1
}

/* ------------------------------------------------------------------------- */
/* Context Menu                                                              */
/* ------------------------------------------------------------------------- */

struct NoteMenuAction {
    app: *mut AppData,
    action: c_int,
}

unsafe extern "C" fn notes_run_menu_action(data: *mut c_void) -> Gboolean {
    let a = Box::from_raw(data as *mut NoteMenuAction);
    let app = a.app;
    match a.action {
        NOTE_ACTION_OPEN => notes_activate_selected(app),
        NOTE_ACTION_NEW_NOTE => notes_new_note(app),
        NOTE_ACTION_NEW_NOTEBOOK => notes_new_notebook(app),
        NOTE_ACTION_RENAME => notes_edit_selected(app),
        NOTE_ACTION_MOVE => notes_move_selected(app),
        NOTE_ACTION_DELETE => notes_delete_selected(app),
        NOTE_ACTION_RESTORE => notes_restore_selected(app),
        NOTE_ACTION_EMPTY_TRASH => notes_empty_trash(app),
        NOTE_ACTION_MOVE_UP => notes_move_reorder(app, -1),
        NOTE_ACTION_MOVE_DOWN => notes_move_reorder(app, 1),
        NOTE_ACTION_SORT => notes_toggle_sort(app),
        NOTE_ACTION_COLLAPSE => notes_toggle_collapse_expand(app),
        NOTE_ACTION_CONVERT_TEXT => notes_convert_selected_type(app, NOTE_TYPE_TEXT),
        NOTE_ACTION_CONVERT_MARKDOWN => notes_convert_selected_type(app, NOTE_TYPE_MARKDOWN),
        NOTE_ACTION_CONVERT_ORG => notes_convert_selected_type(app, NOTE_TYPE_ORG),
        NOTE_ACTION_EXPORT_MARKDOWN => notes_export_selected_markdown(app),
        _ => {}
    }
    0 // G_SOURCE_REMOVE
}

unsafe extern "C" fn on_note_menu_item_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let popover = data as *mut gtk::GtkPopover;
    let a = Box::new(NoteMenuAction {
        app: gobject::g_object_get_data(btn.cast(), c"app".as_ptr()).cast(),
        action: gobject::g_object_get_data(btn.cast(), c"action".as_ptr()) as isize as c_int,
    });
    gtk::gtk_popover_popdown(popover);
    gffi::g_idle_add(Some(notes_run_menu_action), Box::into_raw(a).cast());
}

#[allow(clippy::too_many_arguments)]
unsafe fn note_menu_item(bx: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData, text: *const c_char,
                         hint: *const c_char, action: c_int, sensitive: bool) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), 0);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, 1);
    gtk::gtk_box_append(row.cast(), label);
    if !hint.is_null() {
        let key = gtk::gtk_label_new(hint);
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gtk::gtk_widget_set_sensitive(btn, sensitive as c_int);
    gobject::g_object_set_data(btn.cast(), c"app".as_ptr(), app.cast());
    gobject::g_object_set_data(btn.cast(), c"action".as_ptr(), action as isize as *mut c_void);
    connect(btn.cast(), c"clicked", on_note_menu_item_clicked as *const (), popover.cast());
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe fn note_menu_separator(bx: *mut gtk::GtkWidget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 3);
    gtk::gtk_widget_set_margin_bottom(sep, 3);
    gtk::gtk_box_append(bx.cast(), sep);
}

unsafe extern "C" fn notes_unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    0 // G_SOURCE_REMOVE
}

unsafe extern "C" fn notes_on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gffi::g_idle_add(Some(notes_unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe extern "C" fn notes_on_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: c_double, y: c_double,
                                          data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        return;
    }

    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);

    let row = explorer_tree_row_at((*app).tree, x, y);
    if !row.is_null() {
        select_row(app, row);
    } else {
        explorer_tree_unselect_all((*app).tree);
    }

    let mut nb: *mut NotebookItem = null_mut();
    let mut note: *mut NoteItem = null_mut();
    let mut tnote: *mut TrashNoteItem = null_mut();
    let sel = notes_selected_info(app, &mut nb, &mut note, &mut tnote);

    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, (*app).tree_view);
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gdk::GdkRectangle { x: x as c_int, y: y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let item = |text: *const c_char, hint: *const c_char, action: c_int| note_menu_item(bx, popover, app, text, hint, action, true);
    let none = std::ptr::null::<c_char>();

    if sel == SEL_NOTE {
        item(tr_static("Open Note"), c"Enter".as_ptr(), NOTE_ACTION_OPEN);
        item(tr_static("Edit / Rename Note…"), c"F2".as_ptr(), NOTE_ACTION_RENAME);
        item(tr_static("Move to Notebook…"), c"m".as_ptr(), NOTE_ACTION_MOVE);
        note_menu_separator(bx);
        let convertible = !note.is_null() && (*note).type_ != NOTE_TYPE_CANVAS;
        if convertible && (*note).type_ != NOTE_TYPE_TEXT {
            item(tr_static("Convert to Plain Text (.txt)"), none, NOTE_ACTION_CONVERT_TEXT);
        }
        if convertible && (*note).type_ != NOTE_TYPE_MARKDOWN {
            item(tr_static("Convert to Markdown (.md)"), none, NOTE_ACTION_CONVERT_MARKDOWN);
        }
        if !note.is_null() && (*note).type_ == NOTE_TYPE_CANVAS {
            item(tr_static("Export to Markdown (.md)"), none, NOTE_ACTION_EXPORT_MARKDOWN);
        }
        if convertible && (*note).type_ != NOTE_TYPE_ORG {
            item(tr_static("Convert to Org-mode (.org)"), none, NOTE_ACTION_CONVERT_ORG);
        }
        note_menu_separator(bx);
        item(tr_static("Move Up"), c"Shift+K".as_ptr(), NOTE_ACTION_MOVE_UP);
        item(tr_static("Move Down"), c"Shift+J".as_ptr(), NOTE_ACTION_MOVE_DOWN);
        note_menu_separator(bx);
        item(tr_static("Move to Trash"), c"Delete".as_ptr(), NOTE_ACTION_DELETE);
        note_menu_separator(bx);
        item(tr_static("New Note Here"), c"a".as_ptr(), NOTE_ACTION_NEW_NOTE);
        item(tr_static("New Notebook…"), c"Shift+A".as_ptr(), NOTE_ACTION_NEW_NOTEBOOK);
    } else if sel == SEL_NOTEBOOK {
        item(tr_static("New Note Here"), c"a".as_ptr(), NOTE_ACTION_NEW_NOTE);
        item(tr_static("Edit Notebook…"), c"F2".as_ptr(), NOTE_ACTION_RENAME);
        note_menu_separator(bx);
        item(tr_static("Move Up"), c"Shift+K".as_ptr(), NOTE_ACTION_MOVE_UP);
        item(tr_static("Move Down"), c"Shift+J".as_ptr(), NOTE_ACTION_MOVE_DOWN);
        note_menu_separator(bx);
        item(tr_static("Move Notebook to Trash"), c"Delete".as_ptr(), NOTE_ACTION_DELETE);
        note_menu_separator(bx);
        item(tr_static("New Notebook…"), c"Shift+A".as_ptr(), NOTE_ACTION_NEW_NOTEBOOK);
    } else if sel == SEL_TRASH_NOTE {
        item(tr_static("Restore Note"), c"Shift+R".as_ptr(), NOTE_ACTION_RESTORE);
        item(tr_static("Delete Permanently"), c"Delete".as_ptr(), NOTE_ACTION_DELETE);
        note_menu_separator(bx);
        item(tr_static("Empty Trash…"), none, NOTE_ACTION_EMPTY_TRASH);
    } else if sel == SEL_TRASH {
        item(tr_static("Empty Trash…"), none, NOTE_ACTION_EMPTY_TRASH);
    } else {
        item(tr_static("New Note"), c"a".as_ptr(), NOTE_ACTION_NEW_NOTE);
        item(tr_static("New Notebook…"), c"Shift+A".as_ptr(), NOTE_ACTION_NEW_NOTEBOOK);
    }

    note_menu_separator(bx);
    item(tr_static("Sort / Order Mode"), c"o".as_ptr(), NOTE_ACTION_SORT);
    item(tr_static("Collapse / Expand All"), none, NOTE_ACTION_COLLAPSE);

    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"closed", notes_on_popover_closed as *const (), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

#[no_mangle]
pub unsafe extern "C" fn notes_attach_context_menu(app: *mut AppData) {
    if app.is_null() || (*app).tree_view.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(click.cast(), c"pressed", notes_on_right_click as *const (), app.cast());
    gtk::gtk_widget_add_controller((*app).tree_view, click.cast());
}
