//! Notes & Notebooks Manager (notes/notes.rs): notebooks of notes and a
//! trash bin in the explorer panel (rows, selection, keys, context menu),
//! saved to notes.xml and the note files under the notes directory of the
//! configuration (notes_store.rs). The actions are in notes_actions.rs, the
//! dialogs in notes_dialogs.rs.

use crate::canvas::canvas_view::canvas_view_path_moved;
use crate::editor::editor::apply_language;
use crate::editor::editor_modes::editor_tab_label_update;
use crate::explorer::tree_nav::{select_first_row, tree_nav_block_selection_handler, tree_nav_reveal,
                                tree_nav_reveal_quietly, tree_nav_selected_row, tree_nav_tree,
                                tree_nav_unblock_selection_handler};
use crate::core::app_events::app_emit;
use crate::core::app_types::App;
use crate::explorer::explorer_row::RowObj;
use crate::gettext::{tr, tr_static_cstr};
use crate::glib::Gboolean;
use crate::notes::note_types::{note_type_badge, note_type_ext};
use crate::notes::notes_actions::{notes_activate_selected, notes_convert_selected_type, notes_delete_selected,
                                  notes_edit_selected, notes_empty_trash, notes_export_selected_markdown,
                                  notes_move_reorder, notes_move_selected, notes_new_note, notes_new_notebook,
                                  notes_restore_selected, notes_toggle_collapse_expand, notes_toggle_sort};
use crate::notes::notes_dialogs::{NOTE_TYPE_CANVAS, NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG, NOTE_TYPE_TEXT};
use crate::notes::notes_store::{notes_store_load, notes_store_save, NotebookItem, NotesManager};
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_SYN_CONTROL, PAL_SYN_FUNCTION, PAL_SYN_TYPE};
use crate::gtk_glue::borrow_c;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_double, c_int, c_uint, CStr, CString};
use crate::core::app_events::{APP_EVENT_CHROME_CHANGED, APP_EVENT_PREVIEW_STALE};

use crate::core::app_types::SIDEBAR_VIEW_NOTES;
use crate::notes::notes_store::NOTES_STORE_TRASH;

/// What the selected row of the Notes view is (NotesSelectionType)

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

/// dir/name, as g_build_filename()
fn build2(dir: &[u8], name: &[u8]) -> Vec<u8> {
    crate::glib::build_filename(dir, name)
}

fn path_of(b: &[u8]) -> std::path::PathBuf {
    crate::glib::path_from_bytes(b)
}

/// g_mkdir_with_parents(dir, 0755)
pub(crate) fn mkdir_with_parents(dir: &[u8]) {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o755);
    let _ = builder.create(path_of(dir));
}

/// The directory of the configuration
fn config_dir() -> Vec<u8> {
    crate::glib::path_bytes(&crate::core::app_paths::app_config_path()).into_owned()
}

/// The notes directory, created if missing
pub(crate) fn notes_root_dir() -> Vec<u8> {
    let dir = crate::glib::path_bytes(&crate::core::app_paths::app_notes_path()).into_owned();
    mkdir_with_parents(&dir);
    dir
}

/// The notes manager, owned by the application's Ext (notes_init() to
/// notes_free())
#[derive(Default)]
struct ManagerSlot(RefCell<Option<Box<NotesManager>>>);

/// Run f on the notes manager of app; None when there is none. f must not
/// call GTK, emit an event, show a dialog or call back into the notes (the
/// manager is borrowed while it runs)
pub fn notes_mgr_with<R>(app: App, f: impl FnOnce(&mut NotesManager) -> R) -> Option<R> {
    let slot = app.ext.get::<ManagerSlot>()?;
    let mut mgr = slot.0.borrow_mut();
    mgr.as_deref_mut().map(f)
}

/// A copy of the notes, for the code that calls GTK while it reads them
fn notes_snapshot(app: App) -> Option<NotesManager> {
    notes_mgr_with(app, |m| m.clone())
}

/// Make mgr (None: none) the notes manager of app; gives back the one it
/// had
pub fn notes_mgr_replace(app: App, mgr: Option<Box<NotesManager>>) -> Option<Box<NotesManager>> {
    app.ext.get_or_init::<ManagerSlot>().0.replace(mgr)
}

/// Helper to get root notes directory (caller frees)
pub unsafe extern "C" fn notes_get_root_dir() -> *mut c_char {
    crate::glib::strdup(&notes_root_dir())
}

/// The trash directory of the notes, created if missing
pub(crate) fn notes_trash_dir() -> Vec<u8> {
    let trash = build2(&notes_root_dir(), NOTES_STORE_TRASH.to_bytes());
    mkdir_with_parents(&trash);
    trash
}

/* ------------------------------------------------------------------------- */
/* Saving                                                                    */
/* ------------------------------------------------------------------------- */

pub fn notes_save(app: App) {
    if let Some(Err(e)) = notes_mgr_with(app, |m| notes_store_save(m)) {
        gtk4::glib::g_printerr!("[ Notes manifest not saved: {} ]\n", e.message());
    }
}

/* ------------------------------------------------------------------------- */
/* Initialization and legacy migration                                       */
/* ------------------------------------------------------------------------- */

fn notes_migrate_legacy_buffers() {
    let old_buf_dir = build2(&config_dir(), b"buffers");
    if !path_of(&old_buf_dir).is_dir() {
        return;
    }
    let notes_root = notes_root_dir();
    let default_nb_dir = build2(&notes_root, b"General");
    mkdir_with_parents(&default_nb_dir);

    if let Ok(entries) = std::fs::read_dir(path_of(&old_buf_dir)) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.as_encoded_bytes();
            if name.first() == Some(&b'.') {
                continue;
            }
            let old_item = build2(&old_buf_dir, name);
            // Directory in buffers becomes a notebook, a file moves to General
            let target = if path_of(&old_item).is_dir() { build2(&notes_root, name) } else { build2(&default_nb_dir, name) };
            let _ = std::fs::rename(path_of(&old_item), path_of(&target));
        }
    }
    let _ = std::fs::remove_dir(path_of(&old_buf_dir));
}

pub fn notes_init(app: App) {
    notes_migrate_legacy_buffers();
    // (a manager made before is dropped, the C leaked it)
    drop(notes_mgr_replace(app, Some(notes_store_load(&notes_root_dir()))));
    notes_save(app);
}

pub fn notes_free(app: App) {
    if let Some(slot) = app.ext.take::<ManagerSlot>() {
        drop(slot.0.take());
    }
}

/* ------------------------------------------------------------------------- */
/* Explorer Rows                                                             */
/* ------------------------------------------------------------------------- */

/// A notebook row shows the icon its user chose
fn apply_notebook_icon(row: &RowObj, nb: &NotebookItem) {
    row.set_glyph(nb.icon.to_bytes());
    row.set_label(nb.name.to_bytes());
}

/// A note shows the VS Code icon of its type's extension (.md, .org...)
fn apply_note_icon(row: &RowObj, type_: c_int) {
    row.set_icon_name([b"note", note_type_ext(type_).to_bytes()].concat());
}

/// A count in the faint colour
fn count_badge(n: usize) -> String {
    format!("<span foreground=\"{}\">{}</span>", palette_color(PAL_FG_FAINT as c_int).as_str(), n)
}

/// Text escaped for markup, as g_markup_printf_escaped() puts it
fn esc(s: &CStr) -> String {
    gtk4::glib::markup_escape_text(&s.to_string_lossy()).to_string()
}

/// The notebooks with their notes, then the trash, below root (the Notes
/// view only)
pub fn notes_append_rows(root: &RowObj, app: App) {
    if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES {
        return;
    }
    let Some(mgr) = notes_snapshot(app) else { return };

    // 1. Notebooks
    for nb in &mgr.notebooks {
        let name = nb.name.to_bytes();
        let Some(nb_row) = root.append_container("notebook", name, name, nb.path.to_bytes()) else { return };
        apply_notebook_icon(&nb_row, nb);
        if nb.notes.is_empty() {
            nb_row.append("-", "", tr_static_cstr("  (empty)").to_bytes(), "");
        } else {
            nb_row.set_badge(count_badge(nb.notes.len()));
        }
        for note in &nb.notes {
            let title = note.title.to_bytes();
            let Some(row) = nb_row.append("note", title, title, note.path.to_bytes()) else { return };
            apply_note_icon(&row, note.type_);
            let badge = note_type_badge(note.type_);
            let badge_role = if note.type_ == NOTE_TYPE_ORG {
                PAL_SYN_CONTROL
            } else if note.type_ == NOTE_TYPE_CANVAS {
                PAL_SYN_FUNCTION
            } else {
                PAL_SYN_TYPE
            };
            if !badge.is_empty() {
                row.set_badge(format!("<span foreground=\"{}\" size=\"small\">{}</span>",
                                      esc(&palette_color(badge_role as c_int)), esc(badge)));
            }
        }
    }

    // 2. Trash Bin
    let t_label = if mgr.trash.is_empty() { tr_static_cstr("Trash (empty)") } else { tr_static_cstr("Trash") };
    let Some(trash_row) = root.append_container("trash", "Trash", t_label.to_bytes(), notes_trash_dir()) else { return };
    trash_row.set_glyph("trash");
    if mgr.trash.is_empty() {
        trash_row.append("-", "", tr_static_cstr("  (trash is empty)").to_bytes(), "");
    } else {
        trash_row.set_badge(count_badge(mgr.trash.len()));
    }
    for tnote in &mgr.trash {
        // A translation keeps the two %s in their order
        let format = tr("<span foreground=\"%s\" size=\"small\">from %s</span>").to_string_lossy().into_owned();
        let origin_badge = format.replacen("%s", &esc(&palette_color(PAL_FG_FAINT as c_int)), 1)
            .replacen("%s", &esc(&tnote.original_nb), 1);
        let title = tnote.title.to_bytes();
        let Some(row) = trash_row.append("trash_note", title, title, tnote.path.to_bytes()) else { return };
        apply_note_icon(&row, tnote.type_);
        row.set_badge(origin_badge);
    }
}

pub fn notes_reexpand(app: App) {
    if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES {
        return;
    }
    let Some(tree) = tree_nav_tree(app) else { return };
    let Some(mgr) = notes_snapshot(app) else { return };

    for row in tree.root().children() {
        let expanded = if row.is("notebook") {
            let name = row.name_bytes();
            mgr.notebooks.iter().any(|nb| nb.name.to_bytes() == name && nb.expanded)
        } else {
            row.is("trash") && mgr.trash_expanded
        };
        if expanded {
            tree.set_expanded(&row, true);
        }
    }
}

/// Expand / collapse of a notebook or the trash (remembered); false for
/// other rows
pub fn notes_handle_row_toggled(app: App, row: &RowObj, expanded: bool) -> bool {
    if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES || notes_mgr_with(app, |_| ()).is_none() {
        return false;
    }

    if row.is("notebook") {
        let name = row.name_bytes();
        let nb = notes_mgr_with(app, |m| {
            let nb = m.notebooks.iter_mut().find(|nb| nb.name.to_bytes() == name)?;
            nb.expanded = expanded;
            Some((**nb).clone())
        }).flatten();
        if let Some(nb) = nb {
            notes_save(app);
            apply_notebook_icon(row, &nb);
        }
        true
    } else if row.is("trash") {
        notes_mgr_with(app, |m| m.trash_expanded = expanded);
        notes_save(app);
        true
    } else {
        false
    }
}

/// Select the row of a note or notebook by path, showing it if needed
pub(crate) fn notes_select_path(app: App, path: &CStr) {
    if let Some(row) = tree_nav_tree(app).and_then(|tree| tree.root().find_by_path(path.to_bytes())) {
        tree_nav_reveal(app, &row);
    }
}

pub fn notes_refresh(app: App) {
    if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES {
        return;
    }
    let Some(tree) = tree_nav_tree(app) else { return };
    let sel_path = tree_nav_selected_row(app).map(|row| row.path_bytes()).filter(|p| !p.is_empty());

    tree_nav_block_selection_handler(app);
    tree.clear();
    notes_append_rows(&tree.root(), app);
    notes_reexpand(app);
    tree_nav_unblock_selection_handler(app);

    let row = sel_path.and_then(|p| tree.root().find_by_path(p));
    // The same row again (e.g. a note saved): its preview is re-rendered
    // without bringing the preview tab in front of the editor
    if row.is_some_and(|row| tree_nav_reveal_quietly(app, &row)) {
        app_emit(app, APP_EVENT_PREVIEW_STALE);
    } else {
        select_first_row(app);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/* ------------------------------------------------------------------------- */
/* Selection Helpers                                                         */
/* ------------------------------------------------------------------------- */

/// What is selected in the Notes view, the notebooks and notes named by
/// their paths (they may change while a dialog is open)
pub(crate) enum Selected {
    None,
    Notebook(CString),
    Note { nb: CString, path: CString },
    Trash,
    TrashNote(CString),
}

/// The selected row of the Notes view
pub(crate) fn notes_selected(app: App) -> Selected {
    if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES {
        return Selected::None;
    }
    let Some(row) = tree_nav_selected_row(app) else { return Selected::None };
    let (name, path) = (row.name_bytes(), row.path_bytes());
    notes_mgr_with(app, |mgr| {
        if row.is("notebook") {
            let nb = mgr.notebooks.iter().find(|nb| nb.name.to_bytes() == name || nb.path.to_bytes() == path);
            nb.map_or(Selected::None, |nb| Selected::Notebook(nb.path.clone()))
        } else if row.is("note") {
            for nb in &mgr.notebooks {
                if let Some(note) = nb.notes.iter().find(|note| note.path.to_bytes() == path) {
                    return Selected::Note { nb: nb.path.clone(), path: note.path.clone() };
                }
            }
            Selected::None
        } else if row.is("trash") {
            Selected::Trash
        } else if row.is("trash_note") {
            let t = mgr.trash.iter().find(|t| t.path.to_bytes() == path);
            t.map_or(Selected::None, |t| Selected::TrashNote(t.path.clone()))
        } else {
            Selected::None
        }
    }).unwrap_or(Selected::None)
}

/// Editor tabs of every workspace on old_path follow the note to new_path
pub(crate) fn notes_update_open_editors(app: App, old_path: &CStr, new_path: &CStr, new_name: Option<&CStr>) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let new_name = new_name.map_or(std::ptr::null(), CStr::as_ptr);
        let (old_path, new_path) = (old_path.as_ptr(), new_path.as_ptr());
        let old_len = libc::strlen(old_path);
        for w in 0..app.num_workspaces.get().max(0) as usize {
            let tabs = app.workspace_tabs(w);
            for tab in &tabs {
                if !tab.path.is_set() {
                    continue;
                }
                if gffi::g_strcmp0(tab.path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), old_path) == 0 {
                    tab.path.set(crate::glib::cstr(new_path));
                    if !new_name.is_null() {
                        tab.name.set(crate::glib::cstr(new_name));
                    }
                    editor_tab_label_update(tab);
                    if !new_name.is_null() {
                        if let Some(b) = tab.buffer.get() {
                            apply_language(&b, crate::glib::cstr(new_name));
                        }
                    }
                } else if gffi::g_str_has_prefix(tab.path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr), old_path) != 0
                    && tab.path.with(|p| matches!(p.and_then(|p| p.get(old_len)), Some(b'/') | None))
                {
                    let mut sub = crate::glib::cstr(new_path).unwrap_or_default().to_vec();
                    sub.extend_from_slice(&tab.path.get().unwrap_or_default()[old_len..]);
                    tab.path.set(Some(&sub));
                }
            }
        }
        canvas_view_path_moved(app, old_path, new_path, new_name);
    }
}

/* ------------------------------------------------------------------------- */
/* Keyboard Handler                                                          */
/* ------------------------------------------------------------------------- */

pub fn notes_handle_key(app: App, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES {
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

    app.nav_prefix.set(0); // NAV_PREFIX_NONE
    1
}

/* ------------------------------------------------------------------------- */
/* Context Menu                                                              */
/* ------------------------------------------------------------------------- */

/// Run a menu action on the application
fn notes_run_menu_action(app: App, action: c_int) {
    match action {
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
}

/// A menu item: the popover goes down, the action runs once idle
fn note_menu_item(bx: &gtk4::Box, popover: &gtk4::Popover, app: App, text: &CStr, hint: Option<&str>,
                  action: c_int) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
    let label = gtk4::Label::new(Some(&text.to_string_lossy()));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);
    if let Some(hint) = hint {
        let key = gtk4::Label::new(Some(hint));
        key.add_css_class("dim-label");
        row.append(&key);
    }
    btn.set_child(Some(&row));
    let popover = popover.downgrade();
    btn.connect_clicked(move |_| {
        if let Some(p) = popover.upgrade() {
            p.popdown();
        }
        gtk4::glib::idle_add_local_once(move || notes_run_menu_action(app, action));
    });
    bx.append(&btn);
}

fn note_menu_separator(bx: &gtk4::Box) {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(3);
    sep.set_margin_bottom(3);
    bx.append(&sep);
}

fn notes_on_right_click(app: App, gesture: &gtk4::GestureClick, x: c_double, y: c_double) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.sidebar_view.get() != SIDEBAR_VIEW_NOTES {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);

        if let Some(tree) = tree_nav_tree(app) {
            match tree.row_at(x, y) {
                Some(row) => {
                    tree.select(&row);
                }
                None => tree.unselect_all(),
            }
        }

        let sel = notes_selected(app);
        let note_type = match &sel {
            Selected::Note { path, .. } => notes_mgr_with(app, |m| {
                m.notebooks.iter().flat_map(|nb| nb.notes.iter()).find(|n| n.path == *path).map(|n| n.type_)
            }).flatten(),
            _ => None,
        };

        let popover = gtk4::Popover::new();
        popover.set_parent(&*borrow_c(app.tree_view.ptr()));
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as c_int, y as c_int, 1, 1)));
        popover.set_halign(gtk4::Align::Start);

        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let item = |text: &CStr, hint: Option<&str>, action: c_int| note_menu_item(&bx, &popover, app, text, hint, action);

        if matches!(sel, Selected::Note { .. }) {
            item(tr_static_cstr("Open Note"), Some("Enter"), NOTE_ACTION_OPEN);
            item(tr_static_cstr("Edit / Rename Note…"), Some("F2"), NOTE_ACTION_RENAME);
            item(tr_static_cstr("Move to Notebook…"), Some("m"), NOTE_ACTION_MOVE);
            note_menu_separator(&bx);
            let convertible = note_type.is_some_and(|ty| ty != NOTE_TYPE_CANVAS);
            if convertible && note_type != Some(NOTE_TYPE_TEXT) {
                item(tr_static_cstr("Convert to Plain Text (.txt)"), None, NOTE_ACTION_CONVERT_TEXT);
            }
            if convertible && note_type != Some(NOTE_TYPE_MARKDOWN) {
                item(tr_static_cstr("Convert to Markdown (.md)"), None, NOTE_ACTION_CONVERT_MARKDOWN);
            }
            if note_type == Some(NOTE_TYPE_CANVAS) {
                item(tr_static_cstr("Export to Markdown (.md)"), None, NOTE_ACTION_EXPORT_MARKDOWN);
            }
            if convertible && note_type != Some(NOTE_TYPE_ORG) {
                item(tr_static_cstr("Convert to Org-mode (.org)"), None, NOTE_ACTION_CONVERT_ORG);
            }
            note_menu_separator(&bx);
            item(tr_static_cstr("Move Up"), Some("Shift+K"), NOTE_ACTION_MOVE_UP);
            item(tr_static_cstr("Move Down"), Some("Shift+J"), NOTE_ACTION_MOVE_DOWN);
            note_menu_separator(&bx);
            item(tr_static_cstr("Move to Trash"), Some("Delete"), NOTE_ACTION_DELETE);
            note_menu_separator(&bx);
            item(tr_static_cstr("New Note Here"), Some("a"), NOTE_ACTION_NEW_NOTE);
            item(tr_static_cstr("New Notebook…"), Some("Shift+A"), NOTE_ACTION_NEW_NOTEBOOK);
        } else if matches!(sel, Selected::Notebook(_)) {
            item(tr_static_cstr("New Note Here"), Some("a"), NOTE_ACTION_NEW_NOTE);
            item(tr_static_cstr("Edit Notebook…"), Some("F2"), NOTE_ACTION_RENAME);
            note_menu_separator(&bx);
            item(tr_static_cstr("Move Up"), Some("Shift+K"), NOTE_ACTION_MOVE_UP);
            item(tr_static_cstr("Move Down"), Some("Shift+J"), NOTE_ACTION_MOVE_DOWN);
            note_menu_separator(&bx);
            item(tr_static_cstr("Move Notebook to Trash"), Some("Delete"), NOTE_ACTION_DELETE);
            note_menu_separator(&bx);
            item(tr_static_cstr("New Notebook…"), Some("Shift+A"), NOTE_ACTION_NEW_NOTEBOOK);
        } else if matches!(sel, Selected::TrashNote(_)) {
            item(tr_static_cstr("Restore Note"), Some("Shift+R"), NOTE_ACTION_RESTORE);
            item(tr_static_cstr("Delete Permanently"), Some("Delete"), NOTE_ACTION_DELETE);
            note_menu_separator(&bx);
            item(tr_static_cstr("Empty Trash…"), None, NOTE_ACTION_EMPTY_TRASH);
        } else if matches!(sel, Selected::Trash) {
            item(tr_static_cstr("Empty Trash…"), None, NOTE_ACTION_EMPTY_TRASH);
        } else {
            item(tr_static_cstr("New Note"), Some("a"), NOTE_ACTION_NEW_NOTE);
            item(tr_static_cstr("New Notebook…"), Some("Shift+A"), NOTE_ACTION_NEW_NOTEBOOK);
        }

        note_menu_separator(&bx);
        item(tr_static_cstr("Sort / Order Mode"), Some("o"), NOTE_ACTION_SORT);
        item(tr_static_cstr("Collapse / Expand All"), None, NOTE_ACTION_COLLAPSE);

        popover.set_child(Some(&bx));
        popover.connect_closed(|p| {
            let p = p.clone();
            gtk4::glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }
}

pub fn notes_attach_context_menu(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !app.tree_view.is_set() {
            return;
        }
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_SECONDARY);
        click.connect_pressed(move |gesture, _, x, y| notes_on_right_click(app, gesture, x, y));
        borrow_c(app.tree_view.ptr()).add_controller(click);
    }
}
