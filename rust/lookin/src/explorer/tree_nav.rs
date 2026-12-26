//! Explorer tree navigation (explorer/tree_nav.rs): visible-row moves
//! (j/k, gg/G, Ctrl+F/B, zz/zt/zb), lookup by name or path, the selection
//! handler blocked while the tree is rebuilt.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::view_modes::SidebarView;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_tree::ExplorerTreeObj;
use gtk4::prelude::{Cast, ObjectExt};

/// The explorer tree of the application
pub fn tree_nav_tree(app: App) -> Option<ExplorerTreeObj> {
    app.explorer.tree.get().and_then(|t| t.downcast::<ExplorerTreeObj>().ok())
}

/// The explorer's list view widget (app.explorer.tree_view), None without one
pub fn tree_nav_view(app: App) -> Option<gtk4::Widget> {
    app.explorer.tree_view.get()
}

/// The selected row
pub fn tree_nav_selected_row(app: App) -> Option<RowObj> {
    tree_nav_tree(app)?.selected()
}

/// Select a visible row and scroll it into view; re-selecting the selected row
/// still refreshes the preview
pub fn tree_nav_select(app: App, row: &RowObj) {
    if let Some(tree) = tree_nav_tree(app) {
        tree.select(row);
    }
}

fn select_position(app: App, pos: i32) {
    let Some(tree) = tree_nav_tree(app) else { return };
    let n = tree.n_visible() as i32;
    if n > 0 {
        if let Some(row) = tree.visible_row(pos.clamp(0, n - 1) as u32) {
            tree.select(&row);
        }
    }
}

/// Position of the selected row, None if none
fn selected_position(app: App) -> Option<i32> {
    let tree = tree_nav_tree(app)?;
    let row = tree.selected()?;
    Some(tree.position(&row).map_or(-1, |p| p as i32))
}

fn n_visible(app: App) -> i32 {
    tree_nav_tree(app).map_or(0, |t| t.n_visible() as i32)
}

fn page_rows(app: App) -> i32 {
    tree_nav_tree(app).map_or(0, |t| t.page_rows())
}

/// Select the first visible row
pub fn tree_nav_select_first(app: App) {
    select_position(app, 0);
}

pub fn select_first_row(app: App) {
    tree_nav_select_first(app);
}

pub fn select_last_row(app: App) {
    select_position(app, n_visible(app) - 1);
}

/// Move the selection by delta visible rows (from the first row if none)
fn move_selection(app: App, delta: i32) {
    match selected_position(app) {
        Some(pos) if pos >= 0 => select_position(app, pos + delta),
        _ => select_position(app, 0),
    }
}

pub fn select_next_row(app: App) {
    move_selection(app, 1);
}

pub fn select_prev_row(app: App) {
    move_selection(app, -1);
}

/// Jump by one page of visible rows (Ctrl-F / Ctrl-B)
pub fn page_down_rows(app: App) {
    move_selection(app, page_rows(app));
}

pub fn page_up_rows(app: App) {
    move_selection(app, -page_rows(app));
}

fn scroll_selected(app: App, align: f64) {
    if let Some(tree) = tree_nav_tree(app) {
        tree.scroll_to(tree.selected().as_ref(), align);
    }
}

/// Center the selected row vertically (vim 'zz')
pub fn center_selected_row(app: App) {
    scroll_selected(app, 0.5);
}

/// Scroll the selected row to the top (vim 'zt')
pub fn top_selected_row(app: App) {
    scroll_selected(app, 0.0);
}

/// Scroll the selected row to the bottom (vim 'zb')
pub fn bottom_selected_row(app: App) {
    scroll_selected(app, 1.0);
}

/// Select top-level row matching name (e.g. directory just left)
pub fn tree_nav_select_by_name(app: App, name: &[u8]) -> bool {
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

/// Expand the folders above row, then select it. False when row was
/// dropped meanwhile (nothing selected).
pub fn tree_nav_reveal(app: App, row: &RowObj) -> bool {
    let Some(tree) = tree_nav_tree(app) else { return false };
    tree.expand_to(row);
    let shown = tree.contains(row);
    if shown {
        tree.select(row);
    }
    shown
}

/// tree_nav_reveal() without running the selection handler
pub fn tree_nav_reveal_quietly(app: App, row: &RowObj) -> bool {
    block_selection_handler(app, true);
    let shown = tree_nav_reveal(app, row);
    block_selection_handler(app, false);
    shown
}

impl RowObj {
    /// The row of this path; regular rows take precedence over bookmarks
    fn find_path(&self, full_path: &[u8]) -> Option<RowObj> {
        self.find(&mut |r| !r.is("bookmark") && r.path_is(full_path)).or_else(|| self.find_by_path(full_path))
    }
}

/// Select row matching full path; regular rows take precedence over bookmarks
pub fn tree_nav_select_by_path(app: App, full_path: &[u8]) -> bool {
    let Some(tree) = tree_nav_tree(app) else { return false };
    let root = tree.root();
    let Some(mut row) = root.find_path(full_path) else { return false };
    // Expanding its folders may rebuild rows (bookmarks, notes): the row
    // found may be gone after, its new copy is looked up again
    tree.expand_to(&row);
    if !tree.contains(&row) {
        match root.find_path(full_path) {
            Some(r) => row = r,
            None => return false,
        }
    }
    tree.select(&row)
}

/// Block (or unblock) the preview update on selection changes (while the
/// tree is rebuilt). No-op until main_window.rs has connected the handler.
pub fn block_selection_handler(app: App, block: bool) {
    let id = app.explorer.selection_changed_id.borrow();
    let (Some(tree), Some(id)) = (app.explorer.tree.get(), &*id) else { return };
    if block {
        tree.block_signal(id);
    } else {
        tree.unblock_signal(id);
    }
}

pub fn tree_nav_block_selection_handler(app: App) {
    block_selection_handler(app, true);
}

pub fn tree_nav_unblock_selection_handler(app: App) {
    block_selection_handler(app, false);
}

/// The view of the explorer panel
pub fn explorer_view(app: App) -> SidebarView {
    app.explorer.view.get()
}

/// Switch the explorer panel to view; true when it changed
pub fn explorer_set_view(app: App, view: SidebarView) -> bool {
    tree_nav_set_view(app, view)
}

/// Switch the explorer panel to view; true when it changed
pub fn tree_nav_set_view(app: App, view: SidebarView) -> bool {
    if explorer_view(app) == view {
        return false;
    }
    app.explorer.view.set(view);
    true
}

/// app.explorer.cancellable cancelled and dropped: the running directory scan's
/// result is ignored
pub fn cancel_dir_scan(app: App) {
    let c: Option<gtk4::gio::Cancellable> = app.explorer.cancellable.take();
    if let Some(c) = c {
        gtk4::gio::prelude::CancellableExt::cancel(&c);
    }
}
