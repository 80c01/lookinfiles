//! Explorer tree navigation (src/explorer/tree_nav.h): visible-row moves
//! (j/k, gg/G, Ctrl+F/B, zz/zt/zb), lookup by name or path, the selection
//! handler blocked while the tree is rebuilt.

use crate::core::app_types::AppData;
use crate::explorer::explorer_row::{explorer_row_child, explorer_row_find, explorer_row_find_by_path, explorer_row_is,
                                    explorer_row_n_children, ExplorerRow};
use crate::explorer::explorer_tree::{explorer_tree_contains, explorer_tree_expand_to, explorer_tree_get_root,
                                     explorer_tree_get_selected, explorer_tree_n_visible, explorer_tree_page_rows,
                                     explorer_tree_position, explorer_tree_scroll_to, explorer_tree_select,
                                     explorer_tree_visible_row};
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

type Row = *mut ExplorerRow;

/// Selected row, NULL if none (borrowed)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn tree_nav_selected(app: *mut AppData) -> Row {
    if !app.is_null() && !(*app).tree.is_null() {
        explorer_tree_get_selected((*app).tree)
    } else {
        null_mut()
    }
}

/// Select a visible row and scroll it into view; re-selecting the selected
/// row still refreshes the preview
///
/// # Safety
/// `app` the application, `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn select_row(app: *mut AppData, row: Row) {
    if !row.is_null() {
        explorer_tree_select((*app).tree, row);
    }
}

unsafe fn select_position(app: *mut AppData, pos: c_int) {
    let n = explorer_tree_n_visible((*app).tree) as c_int;
    if n > 0 {
        select_row(app, explorer_tree_visible_row((*app).tree, pos.clamp(0, n - 1) as c_uint));
    }
}

/// Position of the selected row, -1 if none
unsafe fn selected_position(app: *mut AppData) -> c_int {
    let row = tree_nav_selected(app);
    if row.is_null() {
        -1
    } else {
        explorer_tree_position((*app).tree, row)
    }
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn select_first_row(app: *mut AppData) {
    select_position(app, 0);
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn select_last_row(app: *mut AppData) {
    select_position(app, explorer_tree_n_visible((*app).tree) as c_int - 1);
}

/// Move the selection by delta visible rows (from the first row if none)
unsafe fn move_selection(app: *mut AppData, delta: c_int) {
    let pos = selected_position(app);
    if pos < 0 {
        select_first_row(app);
        return;
    }
    select_position(app, pos + delta);
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn select_next_row(app: *mut AppData) {
    move_selection(app, 1);
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn select_prev_row(app: *mut AppData) {
    move_selection(app, -1);
}

/// Jump by one page of visible rows (Ctrl-F / Ctrl-B)
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn page_down_rows(app: *mut AppData) {
    move_selection(app, explorer_tree_page_rows((*app).tree));
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn page_up_rows(app: *mut AppData) {
    move_selection(app, -explorer_tree_page_rows((*app).tree));
}

/// Center the selected row vertically (vim 'zz')
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn center_selected_row(app: *mut AppData) {
    explorer_tree_scroll_to((*app).tree, tree_nav_selected(app), 0.5);
}

/// Scroll the selected row to the top (vim 'zt')
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn top_selected_row(app: *mut AppData) {
    explorer_tree_scroll_to((*app).tree, tree_nav_selected(app), 0.0);
}

/// Scroll the selected row to the bottom (vim 'zb')
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn bottom_selected_row(app: *mut AppData) {
    explorer_tree_scroll_to((*app).tree, tree_nav_selected(app), 1.0);
}

unsafe fn is_bookmark(row: Row) -> bool {
    explorer_row_is(row, c"bookmark".as_ptr()) != FALSE
}

/// Select top-level row matching name (e.g. directory just left)
///
/// # Safety
/// `app` the application, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn select_by_name(app: *mut AppData, name: *const c_char) -> Gboolean {
    if name.is_null() {
        return FALSE;
    }
    let root = explorer_tree_get_root((*app).tree);
    let mut i = 0;
    while i < explorer_row_n_children(root) {
        let row = explorer_row_child(root, i);
        if !is_bookmark(row) && gffi::g_strcmp0((*row).name, name) == 0 {
            select_row(app, row);
            return TRUE;
        }
        i += 1;
    }
    FALSE
}

unsafe extern "C" fn match_path_not_bookmark(row: Row, data: *mut c_void) -> Gboolean {
    (!is_bookmark(row) && gffi::g_strcmp0((*row).path, data as *const c_char) == 0) as Gboolean
}

/// Expand the folders above row, then select it. FALSE when row was
/// dropped meanwhile (nothing selected).
///
/// # Safety
/// `app` the application, `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn reveal_row(app: *mut AppData, row: Row) -> Gboolean {
    if row.is_null() {
        return FALSE;
    }
    gobject::g_object_ref(row.cast());
    explorer_tree_expand_to((*app).tree, row);
    let shown = explorer_tree_contains((*app).tree, row) != FALSE;
    if shown {
        select_row(app, row);
    }
    gobject::g_object_unref(row.cast());
    shown as Gboolean
}

/// reveal_row() without running the selection handler
///
/// # Safety
/// `app` the application, `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn reveal_row_quietly(app: *mut AppData, row: Row) -> Gboolean {
    tree_nav_block_selection_handler(app);
    let shown = reveal_row(app, row);
    tree_nav_unblock_selection_handler(app);
    shown
}

unsafe fn find_path(root: Row, full_path: *const c_char) -> Row {
    let row = explorer_row_find(root, match_path_not_bookmark, full_path as *mut c_void);
    if row.is_null() {
        explorer_row_find_by_path(root, full_path)
    } else {
        row
    }
}

/// Select row matching full path; regular rows take precedence over bookmarks
///
/// # Safety
/// `app` the application, `full_path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn select_by_path(app: *mut AppData, full_path: *const c_char) -> Gboolean {
    if full_path.is_null() {
        return FALSE;
    }
    let root = explorer_tree_get_root((*app).tree);
    let mut row = find_path(root, full_path);
    if row.is_null() {
        return FALSE;
    }
    // Expanding its folders may rebuild rows (bookmarks, notes): the row
    // found may be gone after, its new copy is looked up again
    gobject::g_object_ref(row.cast());
    explorer_tree_expand_to((*app).tree, row);
    if explorer_tree_contains((*app).tree, row) == FALSE {
        gobject::g_object_unref(row.cast());
        row = find_path(root, full_path);
        if row.is_null() {
            return FALSE;
        }
        gobject::g_object_ref(row.cast());
    }
    let selected = explorer_tree_select((*app).tree, row);
    gobject::g_object_unref(row.cast());
    selected
}

/// Suspend the preview update on selection changes (while the tree is
/// rebuilt). No-op until main.c has connected the handler.
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn tree_nav_block_selection_handler(app: *mut AppData) {
    if !(*app).tree.is_null() && (*app).selection_changed_id != 0 {
        gobject::g_signal_handler_block((*app).tree.cast(), (*app).selection_changed_id);
    }
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn tree_nav_unblock_selection_handler(app: *mut AppData) {
    if !(*app).tree.is_null() && (*app).selection_changed_id != 0 {
        gobject::g_signal_handler_unblock((*app).tree.cast(), (*app).selection_changed_id);
    }
}

/// Switch the explorer panel to view (SIDEBAR_VIEW_...); TRUE when it changed
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn explorer_set_view(app: *mut AppData, view: c_int) -> Gboolean {
    if app.is_null() || (*app).sidebar_view == view {
        return FALSE;
    }
    (*app).sidebar_view = view;
    TRUE
}
