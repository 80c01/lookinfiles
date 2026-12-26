//! Explorer tree navigation (explorer/tree_nav.rs): visible-row moves
//! (j/k, gg/G, Ctrl+F/B, zz/zt/zb), lookup by name or path, the selection
//! handler blocked while the tree is rebuilt.

#![forbid(unsafe_code)]

use crate::core::app_types::Explorer;
use crate::core::view_modes::SidebarView;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_tree::ExplorerTreeObj;
use gtk4::prelude::{Cast, ObjectExt};

impl Explorer {
    /// The explorer tree of the application
    pub fn tree(&self) -> Option<ExplorerTreeObj> {
        self.tree.get().and_then(|t| t.downcast::<ExplorerTreeObj>().ok())
    }

    /// The explorer's list view widget (app.explorer.tree_view), None without one
    pub fn list_view(&self) -> Option<gtk4::Widget> {
        self.tree_view.get()
    }

    /// The selected row
    pub fn selected_row(&self) -> Option<RowObj> {
        self.tree()?.selected()
    }

    /// Select a visible row and scroll it into view; re-selecting the selected row
    /// still refreshes the preview
    pub fn select(&self, row: &RowObj) {
        if let Some(tree) = self.tree() {
            tree.select(row);
        }
    }

    fn select_position(&self, pos: i32) {
        let Some(tree) = self.tree() else { return };
        let n = tree.n_visible() as i32;
        if n > 0 {
            if let Some(row) = tree.visible_row(pos.clamp(0, n - 1) as u32) {
                tree.select(&row);
            }
        }
    }

    /// Position of the selected row, None if none
    fn selected_position(&self) -> Option<i32> {
        let tree = self.tree()?;
        let row = tree.selected()?;
        Some(tree.position(&row).map_or(-1, |p| p as i32))
    }

    fn n_visible(&self) -> i32 {
        self.tree().map_or(0, |t| t.n_visible() as i32)
    }

    fn page_rows(&self) -> i32 {
        self.tree().map_or(0, |t| t.page_rows())
    }

    /// Select the first visible row
    pub fn select_first(&self) {
        self.select_position(0);
    }

    pub fn select_last_row(&self) {
        self.select_position(self.n_visible() - 1);
    }

    /// Move the selection by delta visible rows (from the first row if none)
    fn move_selection(&self, delta: i32) {
        match self.selected_position() {
            Some(pos) if pos >= 0 => self.select_position(pos + delta),
            _ => self.select_position(0),
        }
    }

    pub fn select_next_row(&self) {
        self.move_selection(1);
    }

    pub fn select_prev_row(&self) {
        self.move_selection(-1);
    }

    /// Jump by one page of visible rows (Ctrl-F / Ctrl-B)
    pub fn page_down_rows(&self) {
        self.move_selection(self.page_rows());
    }

    pub fn page_up_rows(&self) {
        self.move_selection(-self.page_rows());
    }

    fn scroll_selected(&self, align: f64) {
        if let Some(tree) = self.tree() {
            tree.scroll_to(tree.selected().as_ref(), align);
        }
    }

    /// Center the selected row vertically (vim 'zz')
    pub fn center_selected_row(&self) {
        self.scroll_selected(0.5);
    }

    /// Scroll the selected row to the top (vim 'zt')
    pub fn top_selected_row(&self) {
        self.scroll_selected(0.0);
    }

    /// Scroll the selected row to the bottom (vim 'zb')
    pub fn bottom_selected_row(&self) {
        self.scroll_selected(1.0);
    }

    /// Select top-level row matching name (e.g. directory just left)
    pub fn select_by_name(&self, name: &[u8]) -> bool {
        let Some(tree) = self.tree() else { return false };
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
    pub fn reveal(&self, row: &RowObj) -> bool {
        let Some(tree) = self.tree() else { return false };
        tree.expand_to(row);
        let shown = tree.contains(row);
        if shown {
            tree.select(row);
        }
        shown
    }

    /// Explorer::reveal() without running the selection handler
    pub fn reveal_quietly(&self, row: &RowObj) -> bool {
        self.set_selection_blocked(true);
        let shown = self.reveal(row);
        self.set_selection_blocked(false);
        shown
    }
}

impl RowObj {
    /// The row of this path; regular rows take precedence over bookmarks
    fn find_path(&self, full_path: &[u8]) -> Option<RowObj> {
        self.find(&mut |r| !r.is("bookmark") && r.path_is(full_path)).or_else(|| self.find_by_path(full_path))
    }
}

impl Explorer {
    /// Select row matching full path; regular rows take precedence over bookmarks
    pub fn select_by_path(&self, full_path: &[u8]) -> bool {
        let Some(tree) = self.tree() else { return false };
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
    pub fn set_selection_blocked(&self, block: bool) {
        let id = self.selection_changed_id.borrow();
        let (Some(tree), Some(id)) = (self.tree.get(), &*id) else { return };
        if block {
            tree.block_signal(id);
        } else {
            tree.unblock_signal(id);
        }
    }

    pub fn block_selection(&self) {
        self.set_selection_blocked(true);
    }

    pub fn unblock_selection(&self) {
        self.set_selection_blocked(false);
    }

    /// The view of the explorer panel
    pub fn view(&self) -> SidebarView {
        self.view.get()
    }

    /// Switch the explorer panel to view; true when it changed
    pub fn set_view(&self, view: SidebarView) -> bool {
        if self.view() == view {
            return false;
        }
        self.view.set(view);
        true
    }

    /// app.explorer.cancellable cancelled and dropped: the running directory scan's
    /// result is ignored
    pub fn cancel_dir_scan(&self) {
        let c: Option<gtk4::gio::Cancellable> = self.cancellable.take();
        if let Some(c) = c {
            gtk4::gio::prelude::CancellableExt::cancel(&c);
        }
    }
}
