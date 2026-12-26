//! The cells selected together in a Jupyter notebook tab (see
//! ipynb_tab_private.rs): a run of cells from an anchor to the current cell,
//! and the actions that take the whole run (move, delete, set the type,
//! copy, cut, paste, merge) and their keys
#![forbid(unsafe_code)]

use crate::gettext::ntr;
use crate::gettext::tr;
use crate::jupyter::ipynb_doc::CellKind;
use crate::jupyter::ipynb_doc::IpynbCell;
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css_str;
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::RefCell;

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(".ipynb-tab .ipynb-cell.ipynb-selected { border-left-color: @accent; }.ipynb-tab .ipynb-cell.ipynb-selected > .ipynb-cell-head { background-color: @bg_selected; border-radius: 3px 3px 0 0; }");
}

impl IpynbTab {
    fn n_cells(&self) -> u32 {
        self.doc.borrow().n_cells() as u32
    }

    /// The selected run, first..last (Some), or None without one (no anchor,
    /// or its cell deleted)
    fn selected_run(&self) -> Option<(u32, u32)> {
        if self.anchor.get() == 0 {
            return None;
        }
        let anchor = self.doc.borrow().find_cell(self.anchor.get());
        let Some(anchor) = anchor else {
            self.anchor.set(0);
            return None;
        };
        Some((anchor.min(self.current.get()), anchor.max(self.current.get())))
    }

    /// How many cells an action on the cell at index takes
    pub fn selected_count_at(&self, index: u32) -> u32 {
        match self.selected_run() {
            Some((first, last)) if index >= first && index <= last => last - first + 1,
            _ => 1,
        }
    }

    /// How many cells are selected (1 without a selection)
    pub fn selected_count(&self) -> u32 {
        match self.selected_run() {
            Some((first, last)) => last - first + 1,
            None => 1,
        }
    }

    /// The cells an action on the cell at index takes: the selected run when
    /// the cell is in it, else that cell alone (the selection dropped)
    pub fn selected_range(&self, index: u32) -> (u32, u32) {
        if let Some((first, last)) = self.selected_run() {
            if index >= first && index <= last {
                return (first, last);
            }
        }
        if self.anchor.get() != 0 {
            self.clear_selection(); // an action on another cell
        }
        (index, index)
    }

    /// Show which cells are selected (and their count in the status bar)
    pub fn show_selection(&self) {
        ensure_css();
        let (first, last) = match self.selected_run() {
            Some((f, l)) if f != l => (f, l),
            _ => (1, 0),
        };
        for i in 0..self.views.len() {
            let Some(cell) = self.views.at(i as usize).and_then(|v| v.parent()) else { continue };
            if i >= first && i <= last {
                cell.add_css_class("ipynb-selected");
            } else {
                cell.remove_css_class("ipynb-selected");
            }
        }
        self.update_info();
    }

    /// Drop the selection
    pub fn clear_selection(&self) {
        if self.anchor.get() == 0 {
            return;
        }
        self.anchor.set(0);
        self.show_selection();
    }

    /// Select from the current cell (or the start of the selected run) to
    /// index; the focus goes there
    pub fn extend_selection_to(&self, index: u32) {
        if index >= self.views.len() {
            return;
        }
        if self.anchor.get() == 0 {
            let key = self.doc.borrow().cell_key(self.current.get());
            self.anchor.set(key);
        }
        self.extending.set(true);
        self.focus_cell(index);
        self.extending.set(false);
        self.show_selection();
    }

    /// Select to the next cell shown after the current one (step 1) or before
    /// it (step -1)
    pub fn extend_selection(&self, step: i32) {
        let to = self.step_section(self.current.get(), step);
        self.extend_selection_to(to);
    }

    /// A click on head (of the cell at index) focuses its cell, Shift+click
    /// selects the cells from the current one up to it (not on its buttons)
    pub fn add_select_head(&self, index: u32, head: &gtk4::Widget) {
        let click = gtk4::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        let weak = self.weak();
        click.connect_pressed(move |gesture, _, _, _| {
            let Some(t) = weak.upgrade() else { return };
            if gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK) {
                t.extend_selection_to(index);
            } else {
                t.focus_cell(index);
            }
        });
        head.add_controller(click);
    }

    /// The notebook changed: saved soon, its cells built again with the focus
    /// on the cell at focus
    fn cells_changed(&self, focus: u32) {
        self.mark_changed();
        self.queue_rebuild(focus);
    }
}

// --- Actions on the selected run ---

impl IpynbTab {
    /// Move the cells of index's range up (by -1) or down (1)
    pub fn move_selected(&self, index: u32, by: i32) {
        let n = self.n_cells();
        let (first, last) = self.selected_range(index);
        if last >= n || (by < 0 && first == 0) || (by > 0 && last.wrapping_add(1) >= n) {
            return;
        }
        // The cell next to the run goes to its other side
        if by < 0 {
            self.doc.borrow_mut().move_cell(first - 1, last);
        } else {
            self.doc.borrow_mut().move_cell(last + 1, first);
        }
        let focus = if first < last { self.current.get() } else { index }; // the run kept as it is
        self.cells_changed(if by < 0 { focus.wrapping_sub(1) } else { focus.wrapping_add(1) });
    }

    /// Forget the cells kept by the last delete
    pub fn drop_deleted(&self) {
        let cells = std::mem::take(&mut *self.deleted.borrow_mut());
        drop(cells);
    }

    fn show_undo(&self, shown: bool) {
        if let Some(undo) = self.undo_button.opt() {
            undo.set_visible(shown);
        }
    }

    /// Delete the cells of index's range, kept for IpynbTab::undo_delete()
    pub fn delete_selected(&self, index: u32) {
        let (first, last) = self.selected_range(index);
        if last >= self.n_cells() {
            return;
        }
        let taken: Vec<IpynbCell> = {
            let mut doc = self.doc.borrow_mut();
            (first..=last).filter_map(|_| doc.take_cell(first)).collect()
        };
        self.deleted.replace(taken);
        self.deleted_at.set(first);
        self.deleted_merged.set(0);
        self.anchor.set(0);
        self.show_undo(true);
        // A notebook keeps one cell to type in
        if self.n_cells() == 0 {
            self.doc.borrow_mut().insert_cell(0, CellKind::Code);
        }
        let n = self.n_cells();
        self.cells_changed(if first > 0 && first >= n { first - 1 } else { first });
    }

    /// Put back the cells deleted, cut or merged last and hide t->undo_button
    pub fn undo_delete(&self) {
        if self.deleted.borrow().is_empty() {
            return;
        }
        let mut at = self.deleted_at.get();
        if self.deleted_merged.get() != 0 {
            // The merged cell gives way to the cells it was made of
            let merged = self.doc.borrow().find_cell(self.deleted_merged.get());
            if let Some(merged) = merged {
                at = merged;
                self.doc.borrow_mut().remove_cell(at);
            }
            self.deleted_merged.set(0);
        }
        let cells = std::mem::take(&mut *self.deleted.borrow_mut()); // the notebook's again
        let mut focus = at;
        {
            let mut doc = self.doc.borrow_mut();
            for (i, cell) in cells.into_iter().enumerate() {
                let put = doc.put_cell(at.wrapping_add(i as u32), cell);
                if i == 0 {
                    focus = put;
                }
            }
        }
        self.show_undo(false);
        self.cells_changed(focus);
    }

    /// Give the cells of index's range that type
    pub fn set_selected_type(&self, index: u32, kind: CellKind) {
        let (first, last) = self.selected_range(index);
        let mut any = false;
        let mut i = first;
        while i <= last && i < self.n_cells() {
            let mut doc = self.doc.borrow_mut();
            if doc.cell_type(i) != kind {
                doc.set_type(i, kind);
                // Made Markdown: still edited until run
                self.editing.add(doc.cell_key(i));
                any = true;
            }
            i += 1;
        }
        if !any {
            return;
        }
        self.cells_changed(if first < last { self.current.get() } else { index });
    }
}

// --- Copy, cut, paste, merge ---

thread_local! {
    /// The cells copied last, for every notebook tab
    static CLIPBOARD: RefCell<Vec<IpynbCell>> = const { RefCell::new(Vec::new()) };
}

impl IpynbTab {
    fn status_count(&self, format: String, n: u32) {
        self.set_status(&String::from_utf8_lossy(&crate::glib::printf_u(&format, &[n])), false);
    }

    /// Copy the cells of index's range (for every notebook tab)
    pub fn copy_selected(&self, index: u32) {
        let (first, last) = self.selected_range(index);
        if last >= self.n_cells() {
            return;
        }
        let copied: Vec<IpynbCell> = {
            let doc = self.doc.borrow();
            (first..=last).filter_map(|i| doc.copy_cell(i)).collect()
        };
        let n = copied.len() as u32;
        CLIPBOARD.with_borrow_mut(|c| *c = copied);
        self.status_count(ntr("%u cell copied", "%u cells copied", n as u64), n);
    }

    /// Copy and delete the cells of index's range
    pub fn cut_selected(&self, index: u32) {
        self.copy_selected(index);
        self.delete_selected(index);
    }

    /// Paste the cells copied below index's range (then selected)
    pub fn paste_cells(&self, index: u32) {
        let n = CLIPBOARD.with_borrow(Vec::len) as u32;
        if n == 0 {
            self.set_status(&tr("No cells to paste: copy some first"), false);
            return;
        }
        let (_, last) = self.selected_range(index);
        let at = last.wrapping_add(1).min(self.n_cells());
        CLIPBOARD.with_borrow(|cells| {
            let mut doc = self.doc.borrow_mut();
            for (i, cell) in cells.iter().enumerate() {
                doc.paste_cell(at.wrapping_add(i as u32), cell);
            }
        });
        // The pasted cells selected, the focus on the last
        let key = self.doc.borrow().cell_key(at);
        self.anchor.set(key);
        self.cells_changed(at.wrapping_add(n).wrapping_sub(1));
    }

    /// Merge index's range into its first cell (a cell alone: with the next
    /// one; Undo splits them again)
    pub fn merge_selected(&self, index: u32) {
        let (first, mut last) = self.selected_range(index);
        if first == last {
            last = first.wrapping_add(1); // a cell alone: with the next one
        }
        if last >= self.n_cells() {
            self.set_status(&tr("No cell below to merge with"), false);
            return;
        }
        // Kept for Undo, which puts them back in place of the merged cell
        let kept: Vec<IpynbCell> = {
            let doc = self.doc.borrow();
            (first..=last).filter_map(|i| doc.copy_cell(i)).collect()
        };
        self.deleted.replace(kept);
        self.deleted_at.set(first);
        let key = self.doc.borrow().cell_key(first);
        self.deleted_merged.set(key);
        self.doc.borrow_mut().merge_cells(first, last);
        self.show_undo(true);
        self.anchor.set(0);
        self.status_count(ntr("%u cell merged", "%u cells merged", (last - first + 1) as u64), last - first + 1);
        self.cells_changed(first);
    }

    /// The selection keys (Ctrl+Shift+Up / Down, Esc) and those of the actions
    /// (Ctrl+Shift+C / X / V / M); true when key is one of them
    pub fn select_key(&self, keyval: gdk::Key, mods: gdk::ModifierType) -> bool {
        if keyval == gdk::Key::Escape && mods.is_empty() && self.selected_count() > 1 {
            self.clear_selection();
            return true;
        }
        if mods != gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK {
            return false;
        }
        match keyval.to_lower() {
            gdk::Key::Up | gdk::Key::Down => self.extend_selection(if keyval == gdk::Key::Up { -1 } else { 1 }),
            gdk::Key::c => self.copy_selected(self.current.get()),
            gdk::Key::x => self.cut_selected(self.current.get()),
            gdk::Key::v => self.paste_cells(self.current.get()),
            gdk::Key::m => self.merge_selected(self.current.get()),
            _ => return false,
        }
        true
    }
}
