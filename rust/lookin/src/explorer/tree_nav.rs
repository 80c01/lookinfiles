//! Explorer tree navigation (explorer/tree_nav.rs): visible-row moves
//! (j/k, gg/G, Ctrl+F/B, zz/zt/zb), lookup by name or path, the selection
//! handler blocked while the tree is rebuilt.

use crate::core::app_types::{AppData, app_static, App};
use crate::explorer::explorer_row::{ExplorerRow, RowObj};
use crate::explorer::explorer_tree::ExplorerTreeObj;
use crate::glib::{Gboolean, FALSE};
use gtk4::prelude::Cast;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null_mut;

type Row = *mut ExplorerRow;

/// The explorer tree of the application (AppData stays a raw pointer until
/// step 6: `app` NULL or the application)
pub fn tree_nav_tree(app: *mut AppData) -> Option<ExplorerTreeObj> {
    if app.is_null() {
        None
    } else {
        app_static(app).tree.get().and_then(|t| t.downcast::<ExplorerTreeObj>().ok())
    }
}

/// The explorer's list view widget (app->tree_view), None without one
/// (`app` NULL or the application)
pub fn tree_nav_view(app: *mut AppData) -> Option<gtk4::Widget> {
    // SAFETY: NULL or the application (step 6); its list view NULL or live
    unsafe { app.as_ref().and_then(|a| a.tree_view.get()) }
}

/// The selected row (`app` NULL or the application)
pub fn tree_nav_selected_row(app: *mut AppData) -> Option<RowObj> {
    tree_nav_tree(app)?.selected()
}

/// Select a visible row and scroll it into view; re-selecting the selected
/// row still refreshes the preview (`app` NULL or the application)
pub fn tree_nav_select(app: *mut AppData, row: &RowObj) {
    if let Some(tree) = tree_nav_tree(app) {
        tree.select(row);
    }
}

/// Selected row, NULL if none (borrowed)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn tree_nav_selected(app: *mut AppData) -> Row {
    // the row stays held by the tree
    tree_nav_selected_row(app).map_or(null_mut(), |r| r.as_raw())
}

/// Select a visible row and scroll it into view; re-selecting the selected
/// row still refreshes the preview
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn select_row(app: *mut AppData, row: Row) {
    if let Some(row) = RowObj::from_raw(row) {
        tree_nav_select(app, &row);
    }
}

fn select_position(app: App, pos: c_int) {
    let Some(tree) = tree_nav_tree(app.as_raw()) else { return };
    let n = tree.n_visible() as c_int;
    if n > 0 {
        if let Some(row) = tree.visible_row(pos.clamp(0, n - 1) as u32) {
            tree.select(&row);
        }
    }
}

/// Position of the selected row, None if none
fn selected_position(app: App) -> Option<c_int> {
    let tree = tree_nav_tree(app.as_raw())?;
    let row = tree.selected()?;
    Some(tree.position(&row).map_or(-1, |p| p as c_int))
}

fn n_visible(app: App) -> c_int {
    tree_nav_tree(app.as_raw()).map_or(0, |t| t.n_visible() as c_int)
}

fn page_rows(app: App) -> c_int {
    tree_nav_tree(app.as_raw()).map_or(0, |t| t.page_rows())
}

/// Select the first visible row (`app` NULL or the application)
pub fn tree_nav_select_first(app: *mut AppData) {
    let app = app_static(app);
    select_position(app, 0);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn select_first_row(app: *mut AppData) {
    tree_nav_select_first(app);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn select_last_row(app: *mut AppData) {
    let app = app_static(app);
    select_position(app, n_visible(app) - 1);
}

/// Move the selection by delta visible rows (from the first row if none)
fn move_selection(app: App, delta: c_int) {
    match selected_position(app) {
        Some(pos) if pos >= 0 => select_position(app, pos + delta),
        _ => select_position(app, 0),
    }
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn select_next_row(app: *mut AppData) {
    let app = app_static(app);
    move_selection(app, 1);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn select_prev_row(app: *mut AppData) {
    let app = app_static(app);
    move_selection(app, -1);
}

/// Jump by one page of visible rows (Ctrl-F / Ctrl-B)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn page_down_rows(app: *mut AppData) {
    let app = app_static(app);
    move_selection(app, page_rows(app));
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn page_up_rows(app: *mut AppData) {
    let app = app_static(app);
    move_selection(app, -page_rows(app));
}

fn scroll_selected(app: App, align: f64) {
    if let Some(tree) = tree_nav_tree(app.as_raw()) {
        tree.scroll_to(tree.selected().as_ref(), align);
    }
}

/// Center the selected row vertically (vim 'zz')
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn center_selected_row(app: *mut AppData) {
    let app = app_static(app);
    scroll_selected(app, 0.5);
}

/// Scroll the selected row to the top (vim 'zt')
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn top_selected_row(app: *mut AppData) {
    let app = app_static(app);
    scroll_selected(app, 0.0);
}

/// Scroll the selected row to the bottom (vim 'zb')
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn bottom_selected_row(app: *mut AppData) {
    let app = app_static(app);
    scroll_selected(app, 1.0);
}

/// Select top-level row matching name (e.g. directory just left)
pub fn tree_nav_select_by_name(app: *mut AppData, name: &[u8]) -> bool {
    let Some(tree) = tree_nav_tree(app) else { return false };
    let root = tree.root();
    let mut i = 0;
    while i < root.n_children() {
        if let Some(row) = root.child(i) {
            if !row.is("bookmark") && row.name_bytes() == name {
                tree.select(&row);
                return true;
            }
        }
        i += 1;
    }
    false
}

/// # Safety
/// `app` the application, `name` NULL or a C string.
pub unsafe extern "C" fn select_by_name(app: *mut AppData, name: *const c_char) -> Gboolean {
    if name.is_null() {
        return FALSE;
    }
    tree_nav_select_by_name(app, CStr::from_ptr(name).to_bytes()) as Gboolean
}

/// Expand the folders above row, then select it. False when row was
/// dropped meanwhile (nothing selected).
pub fn tree_nav_reveal(app: *mut AppData, row: &RowObj) -> bool {
    let Some(tree) = tree_nav_tree(app) else { return false };
    tree.expand_to(row);
    let shown = tree.contains(row);
    if shown {
        tree.select(row);
    }
    shown
}

/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn reveal_row(app: *mut AppData, row: Row) -> Gboolean {
    // held while its folders expand
    RowObj::from_raw(row).is_some_and(|row| tree_nav_reveal(app, &row)) as Gboolean
}

/// tree_nav_reveal() without running the selection handler
pub fn tree_nav_reveal_quietly(app: *mut AppData, row: &RowObj) -> bool {
    block_selection_handler(app, true);
    let shown = tree_nav_reveal(app, row);
    block_selection_handler(app, false);
    shown
}

/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn reveal_row_quietly(app: *mut AppData, row: Row) -> Gboolean {
    RowObj::from_raw(row).is_some_and(|row| tree_nav_reveal_quietly(app, &row)) as Gboolean
}

/// The row of this path; regular rows take precedence over bookmarks
fn find_path(root: &RowObj, full_path: &[u8]) -> Option<RowObj> {
    root.find(&mut |r| !r.is("bookmark") && r.path_is(full_path)).or_else(|| root.find_by_path(full_path))
}

/// Select row matching full path; regular rows take precedence over bookmarks
pub fn tree_nav_select_by_path(app: *mut AppData, full_path: &[u8]) -> bool {
    let Some(tree) = tree_nav_tree(app) else { return false };
    let root = tree.root();
    let Some(mut row) = find_path(&root, full_path) else { return false };
    // Expanding its folders may rebuild rows (bookmarks, notes): the row
    // found may be gone after, its new copy is looked up again
    tree.expand_to(&row);
    if !tree.contains(&row) {
        match find_path(&root, full_path) {
            Some(r) => row = r,
            None => return false,
        }
    }
    tree.select(&row)
}

/// # Safety
/// `app` the application, `full_path` NULL or a C string.
pub unsafe extern "C" fn select_by_path(app: *mut AppData, full_path: *const c_char) -> Gboolean {
    if full_path.is_null() {
        return FALSE;
    }
    tree_nav_select_by_path(app, CStr::from_ptr(full_path).to_bytes()) as Gboolean
}

/// Block (or unblock) the preview update on selection changes (while the
/// tree is rebuilt). No-op until main.c has connected the handler.
pub fn block_selection_handler(app: *mut AppData, block: bool) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    // SAFETY: app NULL or the application (step 6); its tree NULL or live
    unsafe {
        if app.tree.ptr().is_null() || app.selection_changed_id.get() == 0 {
            return;
        }
        if block {
            gobject::g_signal_handler_block(app.tree.ptr().cast(), app.selection_changed_id.get());
        } else {
            gobject::g_signal_handler_unblock(app.tree.ptr().cast(), app.selection_changed_id.get());
        }
    }
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn tree_nav_block_selection_handler(app: *mut AppData) {
    block_selection_handler(app, true);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn tree_nav_unblock_selection_handler(app: *mut AppData) {
    block_selection_handler(app, false);
}

/// The view of the explorer panel (SIDEBAR_VIEW_...), None without the
/// application (`app` NULL or the application)
pub fn explorer_view(app: *mut AppData) -> Option<c_int> {
    (!app.is_null()).then(|| app_static(app).sidebar_view.get())
}

/// Switch the explorer panel to view (SIDEBAR_VIEW_...); TRUE when it changed
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn explorer_set_view(app: *mut AppData, view: c_int) -> Gboolean {
    tree_nav_set_view(app, view) as Gboolean
}

/// Switch the explorer panel to view (SIDEBAR_VIEW_...); true when it
/// changed (`app` NULL or the application)
pub fn tree_nav_set_view(app: *mut AppData, view: c_int) -> bool {
    if app.is_null() {
        return false;
    }
    let app = app_static(app);
    if explorer_view(app.as_raw()).is_none_or(|v| v == view) {
        return false;
    }
    app.sidebar_view.set(view);
    true
}

/// app->dir_cancellable cancelled and dropped: the running directory scan's
/// result is ignored
pub fn cancel_dir_scan(app: *mut AppData) {
    let app = app_static(app);
    let c: Option<gtk4::gio::Cancellable> = app.dir_cancellable.take();
    if let Some(c) = c {
        gtk4::gio::prelude::CancellableExt::cancel(&c);
    }
}
