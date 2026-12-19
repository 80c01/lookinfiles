//! The cells selected together in a Jupyter notebook tab (see
//! ipynb_tab_private.rs): a run of cells from an anchor to the current cell,
//! and the actions that take the whole run (move, delete, set the type,
//! copy, cut, paste, merge) and their keys

use crate::gettext::{ntr, tr_static_cstr};
use crate::jupyter::ipynb_doc::{IpynbCell, IPYNB_CELL_CODE};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css_str;
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(c".ipynb-tab .ipynb-cell.ipynb-selected { border-left-color: @accent; }.ipynb-tab .ipynb-cell.ipynb-selected > .ipynb-cell-head { background-color: @bg_selected; border-radius: 3px 3px 0 0; }");
}

fn n_cells(t: &IpynbTab) -> c_uint {
    t.doc.borrow().n_cells() as c_uint
}

/// The selected run, first..last (Some), or None without one (no anchor,
/// or its cell deleted)
fn selected_run(t: &IpynbTab) -> Option<(c_uint, c_uint)> {
    if t.anchor.get() == 0 {
        return None;
    }
    let anchor = t.doc.borrow().find_cell(t.anchor.get());
    if anchor < 0 {
        t.anchor.set(0);
        return None;
    }
    let anchor = anchor as c_uint;
    Some((anchor.min(t.current.get()), anchor.max(t.current.get())))
}

/// How many cells an action on the cell at index takes
pub fn ipynb_select_count_at(t: &IpynbTab, index: c_uint) -> c_uint {
    match selected_run(t) {
        Some((first, last)) if index >= first && index <= last => last - first + 1,
        _ => 1,
    }
}

/// How many cells are selected (1 without a selection)
pub fn ipynb_select_count(t: &IpynbTab) -> c_uint {
    match selected_run(t) {
        Some((first, last)) => last - first + 1,
        None => 1,
    }
}

/// The cells an action on the cell at index takes: the selected run when
/// the cell is in it, else that cell alone (the selection dropped)
pub fn ipynb_select_range(t: &IpynbTab, index: c_uint) -> (c_uint, c_uint) {
    if let Some((first, last)) = selected_run(t) {
        if index >= first && index <= last {
            return (first, last);
        }
    }
    if t.anchor.get() != 0 {
        ipynb_select_clear(t); // an action on another cell
    }
    (index, index)
}

/// Show which cells are selected (and their count in the status bar)
pub fn ipynb_select_show(t: &IpynbTab) {
    ensure_css();
    let (first, last) = match selected_run(t) {
        Some((f, l)) if f != l => (f, l),
        _ => (1, 0),
    };
    for i in 0..t.views.len() {
        let Some(cell) = t.views.at(i as usize).and_then(|v| v.parent()) else { continue };
        if i >= first && i <= last {
            cell.add_css_class("ipynb-selected");
        } else {
            cell.remove_css_class("ipynb-selected");
        }
    }
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tab_update_info(t) };
}

/// Drop the selection
pub fn ipynb_select_clear(t: &IpynbTab) {
    if t.anchor.get() == 0 {
        return;
    }
    t.anchor.set(0);
    ipynb_select_show(t);
}

/// Select from the current cell (or the start of the selected run) to
/// index; the focus goes there
pub fn ipynb_select_extend_to(t: &IpynbTab, index: c_uint) {
    if index >= t.views.len() {
        return;
    }
    if t.anchor.get() == 0 {
        let key = t.doc.borrow().cell_key(t.current.get());
        t.anchor.set(key);
    }
    t.extending.set(1);
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tab_focus_cell(t, index) };
    t.extending.set(0);
    ipynb_select_show(t);
}

/// Select to the next cell shown after the current one (step 1) or before
/// it (step -1)
pub fn ipynb_select_extend(t: &IpynbTab, step: c_int) {
    // SAFETY: the tab, alive (borrowed)
    let to = unsafe { ipynb_fold_step(t, t.current.get(), step) };
    ipynb_select_extend_to(t, to);
}

/// A click on head (of the cell at index) focuses its cell, Shift+click
/// selects the cells from the current one up to it (not on its buttons)
pub fn ipynb_select_add_head(t: &IpynbTab, index: c_uint, head: &gtk4::Widget) {
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let weak = t.weak();
    click.connect_pressed(move |gesture, _, _, _| {
        let Some(t) = weak.upgrade() else { return };
        if gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK) {
            ipynb_select_extend_to(&t, index);
        } else {
            // SAFETY: the tab, alive (upgraded)
            unsafe { ipynb_tab_focus_cell(&t, index) };
        }
    });
    head.add_controller(click);
}

/// The notebook changed: saved soon, its cells built again with the focus
/// on the cell at focus
fn changed(t: &IpynbTab, focus: c_uint) {
    ipynb_tab_mark_changed(t);
    // SAFETY: the tab, alive (borrowed)
    unsafe { ipynb_tab_queue_rebuild(t, focus) };
}

// --- Actions on the selected run ---

/// Move the cells of index's range up (by -1) or down (1)
pub fn ipynb_select_move(t: &IpynbTab, index: c_uint, by: c_int) {
    let n = n_cells(t);
    let (first, last) = ipynb_select_range(t, index);
    if last >= n || (by < 0 && first == 0) || (by > 0 && last.wrapping_add(1) >= n) {
        return;
    }
    // The cell next to the run goes to its other side
    if by < 0 {
        t.doc.borrow_mut().move_cell(first - 1, last);
    } else {
        t.doc.borrow_mut().move_cell(last + 1, first);
    }
    let focus = if first < last { t.current.get() } else { index }; // the run kept as it is
    changed(t, if by < 0 { focus.wrapping_sub(1) } else { focus.wrapping_add(1) });
}

/// Forget the cells kept by the last delete
pub fn ipynb_select_drop_deleted(t: &IpynbTab) {
    let cells = std::mem::take(&mut *t.deleted.borrow_mut());
    drop(cells);
}

fn show_undo(t: &IpynbTab, shown: bool) {
    if let Some(undo) = t.undo_button.opt() {
        undo.set_visible(shown);
    }
}

/// Delete the cells of index's range, kept for ipynb_select_undo_delete()
pub fn ipynb_select_delete(t: &IpynbTab, index: c_uint) {
    let (first, last) = ipynb_select_range(t, index);
    if last >= n_cells(t) {
        return;
    }
    let taken: Vec<IpynbCell> = {
        let mut doc = t.doc.borrow_mut();
        (first..=last).filter_map(|_| doc.take_cell(first)).collect()
    };
    t.deleted.replace(taken);
    t.deleted_at.set(first);
    t.deleted_merged.set(0);
    t.anchor.set(0);
    show_undo(t, true);
    // A notebook keeps one cell to type in
    if n_cells(t) == 0 {
        t.doc.borrow_mut().insert_cell(0, IPYNB_CELL_CODE);
    }
    let n = n_cells(t);
    changed(t, if first > 0 && first >= n { first - 1 } else { first });
}

/// Put back the cells deleted, cut or merged last and hide t->undo_button
pub fn ipynb_select_undo_delete(t: &IpynbTab) {
    if t.deleted.borrow().is_empty() {
        return;
    }
    let mut at = t.deleted_at.get();
    if t.deleted_merged.get() != 0 {
        // The merged cell gives way to the cells it was made of
        let merged = t.doc.borrow().find_cell(t.deleted_merged.get());
        if merged >= 0 {
            at = merged as c_uint;
            t.doc.borrow_mut().remove_cell(at);
        }
        t.deleted_merged.set(0);
    }
    let cells = std::mem::take(&mut *t.deleted.borrow_mut()); // the notebook's again
    let mut focus = at;
    {
        let mut doc = t.doc.borrow_mut();
        for (i, cell) in cells.into_iter().enumerate() {
            let put = doc.put_cell(at.wrapping_add(i as c_uint), cell);
            if i == 0 {
                focus = put;
            }
        }
    }
    show_undo(t, false);
    changed(t, focus);
}

/// Give the cells of index's range that type
pub fn ipynb_select_set_type(t: &IpynbTab, index: c_uint, kind: c_int) {
    let (first, last) = ipynb_select_range(t, index);
    let mut any = false;
    let mut i = first;
    while i <= last && i < n_cells(t) {
        let mut doc = t.doc.borrow_mut();
        if doc.cell_type(i) != kind {
            doc.set_type(i, kind);
            // Made Markdown: still edited until run
            t.editing.add(doc.cell_key(i));
            any = true;
        }
        i += 1;
    }
    if !any {
        return;
    }
    changed(t, if first < last { t.current.get() } else { index });
}

// --- Copy, cut, paste, merge ---

thread_local! {
    /// The cells copied last, for every notebook tab
    static CLIPBOARD: RefCell<Vec<IpynbCell>> = const { RefCell::new(Vec::new()) };
}

fn status_count(t: &IpynbTab, one: &str, more: &str, n: c_uint) {
    let format = ntr(one, more, n as u64);
    t.set_status(&String::from_utf8_lossy(&crate::glib::printf_u(&format, &[n])), false);
}

fn tr_s(msgid: &'static str) -> String {
    tr_static_cstr(msgid).to_string_lossy().into_owned()
}

/// Copy the cells of index's range (for every notebook tab)
pub fn ipynb_select_copy(t: &IpynbTab, index: c_uint) {
    let (first, last) = ipynb_select_range(t, index);
    if last >= n_cells(t) {
        return;
    }
    let copied: Vec<IpynbCell> = {
        let doc = t.doc.borrow();
        (first..=last).filter_map(|i| doc.copy_cell(i)).collect()
    };
    let n = copied.len() as c_uint;
    CLIPBOARD.with_borrow_mut(|c| *c = copied);
    status_count(t, "%u cell copied", "%u cells copied", n);
}

/// Copy and delete the cells of index's range
pub fn ipynb_select_cut(t: &IpynbTab, index: c_uint) {
    ipynb_select_copy(t, index);
    ipynb_select_delete(t, index);
}

/// Paste the cells copied below index's range (then selected)
pub fn ipynb_select_paste(t: &IpynbTab, index: c_uint) {
    let n = CLIPBOARD.with_borrow(Vec::len) as c_uint;
    if n == 0 {
        t.set_status(&tr_s("No cells to paste: copy some first"), false);
        return;
    }
    let (_, last) = ipynb_select_range(t, index);
    let at = last.wrapping_add(1).min(n_cells(t));
    CLIPBOARD.with_borrow(|cells| {
        let mut doc = t.doc.borrow_mut();
        for (i, cell) in cells.iter().enumerate() {
            doc.paste_cell(at.wrapping_add(i as c_uint), cell);
        }
    });
    // The pasted cells selected, the focus on the last
    let key = t.doc.borrow().cell_key(at);
    t.anchor.set(key);
    changed(t, at.wrapping_add(n).wrapping_sub(1));
}

/// Merge index's range into its first cell (a cell alone: with the next
/// one; Undo splits them again)
pub fn ipynb_select_merge(t: &IpynbTab, index: c_uint) {
    let (first, mut last) = ipynb_select_range(t, index);
    if first == last {
        last = first.wrapping_add(1); // a cell alone: with the next one
    }
    if last >= n_cells(t) {
        t.set_status(&tr_s("No cell below to merge with"), false);
        return;
    }
    // Kept for Undo, which puts them back in place of the merged cell
    let kept: Vec<IpynbCell> = {
        let doc = t.doc.borrow();
        (first..=last).filter_map(|i| doc.copy_cell(i)).collect()
    };
    t.deleted.replace(kept);
    t.deleted_at.set(first);
    let key = t.doc.borrow().cell_key(first);
    t.deleted_merged.set(key);
    t.doc.borrow_mut().merge_cells(first, last);
    show_undo(t, true);
    t.anchor.set(0);
    status_count(t, "%u cell merged", "%u cells merged", last - first + 1);
    changed(t, first);
}

/// The selection keys (Ctrl+Shift+Up / Down, Esc) and those of the actions
/// (Ctrl+Shift+C / X / V / M); true when key is one of them
pub fn ipynb_select_key(t: &IpynbTab, keyval: gdk::Key, mods: gdk::ModifierType) -> bool {
    if keyval == gdk::Key::Escape && mods.is_empty() && ipynb_select_count(t) > 1 {
        ipynb_select_clear(t);
        return true;
    }
    if mods != gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK {
        return false;
    }
    match keyval.to_lower() {
        gdk::Key::Up | gdk::Key::Down => ipynb_select_extend(t, if keyval == gdk::Key::Up { -1 } else { 1 }),
        gdk::Key::c => ipynb_select_copy(t, t.current.get()),
        gdk::Key::x => ipynb_select_cut(t, t.current.get()),
        gdk::Key::v => ipynb_select_paste(t, t.current.get()),
        gdk::Key::m => ipynb_select_merge(t, t.current.get()),
        _ => return false,
    }
    true
}
