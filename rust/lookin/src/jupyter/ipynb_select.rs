//! The cells selected together in a Jupyter notebook tab (see
//! ipynb_tab_private.rs): a run of cells from an anchor to the current cell,
//! and the actions that take the whole run (move, delete, set the type,
//! copy, cut, paste, merge) and their keys
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::{ntr, tr_static};
use crate::glib::Gboolean;
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_double, c_int, c_uint, c_void, CString};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const HEAD_INDEX_KEY: &std::ffi::CStr = c"lookin-ipynb-head-index";

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

unsafe fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(c".ipynb-tab .ipynb-cell.ipynb-selected { border-left-color: @accent; }.ipynb-tab .ipynb-cell.ipynb-selected > .ipynb-cell-head { background-color: @bg_selected; border-radius: 3px 3px 0 0; }".as_ptr());
}

unsafe fn doc(t: &IpynbTab) -> *mut IpynbDoc {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).doc.get().cast()
}

unsafe fn deleted(t: &IpynbTab) -> *mut gl::GPtrArray {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).deleted.get().cast()
}

/// The selected run, first..last (Some), or None without one (no anchor,
/// or its cell deleted)
unsafe fn selected_run(t: &IpynbTab) -> Option<(c_uint, c_uint)> {
    let t = std::ptr::from_ref(t).cast_mut();
    if (*t).anchor.get() == 0 {
        return None;
    }
    let anchor = (*t).doc.borrow().find_cell((*t).anchor.get());
    if anchor < 0 {
        (*t).anchor.set(0);
        return None;
    }
    let anchor = anchor as c_uint;
    Some((anchor.min((*t).current.get()), anchor.max((*t).current.get())))
}

/// How many cells an action on the cell at index takes
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_count_at(t: &IpynbTab, index: c_uint) -> c_uint {
    let t = std::ptr::from_ref(t).cast_mut();
    match selected_run(&*t) {
        Some((first, last)) if index >= first && index <= last => last - first + 1,
        _ => 1,
    }
}

/// How many cells are selected (1 without a selection)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_count(t: &IpynbTab) -> c_uint {
    let t = std::ptr::from_ref(t).cast_mut();
    match selected_run(&*t) {
        Some((first, last)) => last - first + 1,
        None => 1,
    }
}

unsafe fn range(t: &IpynbTab, index: c_uint) -> (c_uint, c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if let Some((first, last)) = selected_run(&*t) {
        if index >= first && index <= last {
            return (first, last);
        }
    }
    if (*t).anchor.get() != 0 {
        ipynb_select_clear(&*t); // an action on another cell
    }
    (index, index)
}

/// The cells an action on the cell at index takes: the selected run when
/// the cell is in it, else that cell alone (the selection dropped)
///
/// # Safety
/// `t` is a notebook tab, `first` and `last` writable.
pub unsafe fn ipynb_select_range(t: &IpynbTab, index: c_uint, first: *mut c_uint, last: *mut c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (f, l) = range(&*t, index);
    *first = f;
    *last = l;
}

/// Show which cells are selected (and their count in the status bar)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_show(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    ensure_css();
    let (first, last) = match selected_run(&*t) {
        Some((f, l)) if f != l => (f, l),
        _ => (1, 0),
    };
    for i in 0..n_views(&*t) {
        let cell = gtk::gtk_widget_get_parent(view_index(&*t, i));
        if i >= first && i <= last {
            gtk::gtk_widget_add_css_class(cell, c"ipynb-selected".as_ptr());
        } else {
            gtk::gtk_widget_remove_css_class(cell, c"ipynb-selected".as_ptr());
        }
    }
    ipynb_tab_update_info(&*t);
}

/// Drop the selection
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_clear(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    if (*t).anchor.get() == 0 {
        return;
    }
    (*t).anchor.set(0);
    ipynb_select_show(&*t);
}

/// Select from the current cell (or the start of the selected run) to
/// index; the focus goes there
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_extend_to(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if index >= n_views(&*t) {
        return;
    }
    if (*t).anchor.get() == 0 {
        (*t).anchor.set((*t).doc.borrow().cell_key((*t).current.get()));
    }
    (*t).extending.set(1);
    ipynb_tab_focus_cell(&*t, index);
    (*t).extending.set(0);
    ipynb_select_show(&*t);
}

/// Select to the next cell shown after the current one (step 1) or before
/// it (step -1)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_extend(t: &IpynbTab, step: c_int) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_select_extend_to(&*t, ipynb_fold_step(&*t, (*t).current.get(), step));
}

/// A click on a cell's head (not on its buttons) focuses the cell;
/// Shift+click selects the cells from the current one to it
unsafe extern "C" fn on_head_pressed(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                     _y: c_double, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let head = gtk::gtk_event_controller_get_widget(gesture.cast());
    let index = get_data(head.cast(), HEAD_INDEX_KEY) as usize as c_uint;
    let state = gtk::gtk_event_controller_get_current_event_state(gesture.cast());
    if state & gdk::GDK_SHIFT_MASK != 0 {
        ipynb_select_extend_to(&*t, index);
    } else {
        ipynb_tab_focus_cell(&*t, index);
    }
}

/// A click on head (of the cell at index) focuses its cell, Shift+click
/// selects up to it
///
/// # Safety
/// `t` is a notebook tab, `head` a widget.
pub unsafe fn ipynb_select_add_head(t: &IpynbTab, index: c_uint, head: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    set_data(head.cast(), HEAD_INDEX_KEY, index as usize as *mut c_void);
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
    connect(click.cast(), c"pressed", on_head_pressed as Pressed, t.cast());
    gtk::gtk_widget_add_controller(head, click.cast());
}

// --- Actions on the selected run ---

/// Move the cells of index's range up (by -1) or down (1)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_move(t: &IpynbTab, index: c_uint, by: c_int) {
    let t = std::ptr::from_ref(t).cast_mut();
    let n = (*t).doc.borrow().n_cells() as c_uint;
    let (first, last) = range(&*t, index);
    if last >= n || (by < 0 && first == 0) || (by > 0 && last.wrapping_add(1) >= n) {
        return;
    }
    // The cell next to the run goes to its other side
    if by < 0 {
        (*t).doc.borrow_mut().move_cell(first - 1, last);
    } else {
        (*t).doc.borrow_mut().move_cell(last + 1, first);
    }
    ipynb_tab_mark_changed(&*t);
    let focus = if first < last { (*t).current.get() } else { index }; // the run kept as it is
    ipynb_tab_queue_rebuild(&*t, if by < 0 { focus.wrapping_sub(1) } else { focus.wrapping_add(1) });
}

/// Free the cells kept by the last delete
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_drop_deleted(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let d = deleted(&*t);
    for i in 0..(*d).len {
        ipynb_cell_free(*(*d).pdata.add(i as usize) as *mut IpynbCell);
    }
    gl::g_ptr_array_set_size(d, 0);
}

/// Delete the cells of index's range, kept for ipynb_select_undo_delete()
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_delete(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (first, last) = range(&*t, index);
    if last >= ((*t).doc.borrow().n_cells() as c_uint) {
        return;
    }
    ipynb_select_drop_deleted(&*t);
    for _ in first..=last {
        let cell = ipynb_doc_take_cell(doc(&*t), first);
        if !cell.is_null() {
            gl::g_ptr_array_add(deleted(&*t), cell.cast());
        }
    }
    (*t).deleted_at.set(first);
    (*t).deleted_merged.set(0);
    (*t).anchor.set(0);
    gtk::gtk_widget_set_visible((*t).undo_button.get(), 1);
    // A notebook keeps one cell to type in
    if ((*t).doc.borrow().n_cells() as c_uint) == 0 {
        (*t).doc.borrow_mut().insert_cell(0, IPYNB_CELL_CODE);
    }
    ipynb_tab_mark_changed(&*t);
    let n = (*t).doc.borrow().n_cells() as c_uint;
    ipynb_tab_queue_rebuild(&*t, if first > 0 && first >= n { first - 1 } else { first });
}

/// Put back the cells deleted, cut or merged last and hide t->undo_button
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_undo_delete(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let d = deleted(&*t);
    if (*d).len == 0 {
        return;
    }
    let mut at = (*t).deleted_at.get();
    if (*t).deleted_merged.get() != 0 {
        // The merged cell gives way to the cells it was made of
        let merged = (*t).doc.borrow().find_cell((*t).deleted_merged.get());
        if merged >= 0 {
            at = merged as c_uint;
            (*t).doc.borrow_mut().remove_cell(at);
        }
        (*t).deleted_merged.set(0);
    }
    let mut focus = at;
    for i in 0..(*d).len {
        let put = ipynb_doc_put_cell(doc(&*t), at.wrapping_add(i), *(*d).pdata.add(i as usize) as *mut IpynbCell);
        if i == 0 {
            focus = put;
        }
    }
    gl::g_ptr_array_set_size(d, 0); // the notebook's again
    gtk::gtk_widget_set_visible((*t).undo_button.get(), 0);
    ipynb_tab_mark_changed(&*t);
    ipynb_tab_queue_rebuild(&*t, focus);
}

/// Give the cells of index's range that type
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_set_type(t: &IpynbTab, index: c_uint, kind: c_int) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (first, last) = range(&*t, index);
    let mut changed = false;
    let mut i = first;
    while i <= last && i < ((*t).doc.borrow().n_cells() as c_uint) {
        if (*t).doc.borrow().cell_type(i) != kind {
            (*t).doc.borrow_mut().set_type(i, kind);
            // Made Markdown: still edited until run
            (*t).editing.add((*t).doc.borrow().cell_key(i));
            changed = true;
        }
        i += 1;
    }
    if !changed {
        return;
    }
    ipynb_tab_mark_changed(&*t);
    ipynb_tab_queue_rebuild(&*t, if first < last { (*t).current.get() } else { index });
}

// --- Copy, cut, paste, merge ---

thread_local! {
    /// The cells copied last (IpynbCell*, owned), for every notebook tab
    static CLIPBOARD: std::cell::Cell<*mut gl::GPtrArray> = const { std::cell::Cell::new(null_mut()) };
}

unsafe extern "C" fn free_cell(cell: *mut c_void) {
    ipynb_cell_free(cell.cast());
}

unsafe fn status_count(t: &IpynbTab, one: &str, more: &str, n: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let format = ntr(one, more, n as u64);
    let text = CString::new(crate::glib::printf_u(&format, &[n])).unwrap_or_default();
    ipynb_tab_set_status(&*t, text.as_ptr(), 0);
}

/// Copy the cells of index's range (for every notebook tab)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_copy(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (first, last) = range(&*t, index);
    if last >= ((*t).doc.borrow().n_cells() as c_uint) {
        return;
    }
    if CLIPBOARD.get().is_null() {
        CLIPBOARD.set(gl::g_ptr_array_new_with_free_func(Some(free_cell)));
    }
    let clipboard = CLIPBOARD.get();
    gl::g_ptr_array_set_size(clipboard, 0);
    for i in first..=last {
        gl::g_ptr_array_add(clipboard, ipynb_doc_copy_cell(doc(&*t), i).cast());
    }
    status_count(&*t, "%u cell copied", "%u cells copied", (*clipboard).len);
}

/// Copy and delete the cells of index's range
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_cut(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    ipynb_select_copy(&*t, index);
    ipynb_select_delete(&*t, index);
}

/// Paste the cells copied below index's range (then selected)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_paste(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let clipboard = CLIPBOARD.get();
    if clipboard.is_null() || (*clipboard).len == 0 {
        ipynb_tab_set_status(&*t, tr_static("No cells to paste: copy some first"), 0);
        return;
    }
    let (_, last) = range(&*t, index);
    let at = last.wrapping_add(1).min((*t).doc.borrow().n_cells() as c_uint);
    for i in 0..(*clipboard).len {
        ipynb_doc_paste_cell(doc(&*t), at.wrapping_add(i), *(*clipboard).pdata.add(i as usize) as *const IpynbCell);
    }
    // The pasted cells selected, the focus on the last
    (*t).anchor.set((*t).doc.borrow().cell_key(at));
    ipynb_tab_mark_changed(&*t);
    ipynb_tab_queue_rebuild(&*t, at.wrapping_add((*clipboard).len).wrapping_sub(1));
}

/// Merge index's range into its first cell (a cell alone: with the next
/// one; Undo splits them again)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_merge(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (first, mut last) = range(&*t, index);
    if first == last {
        last = first.wrapping_add(1); // a cell alone: with the next one
    }
    if last >= ((*t).doc.borrow().n_cells() as c_uint) {
        ipynb_tab_set_status(&*t, tr_static("No cell below to merge with"), 0);
        return;
    }
    // Kept for Undo, which puts them back in place of the merged cell
    ipynb_select_drop_deleted(&*t);
    for i in first..=last {
        gl::g_ptr_array_add(deleted(&*t), ipynb_doc_copy_cell(doc(&*t), i).cast());
    }
    (*t).deleted_at.set(first);
    (*t).deleted_merged.set((*t).doc.borrow().cell_key(first));
    (*t).doc.borrow_mut().merge_cells(first, last);
    gtk::gtk_widget_set_visible((*t).undo_button.get(), 1);
    (*t).anchor.set(0);
    status_count(&*t, "%u cell merged", "%u cells merged", last - first + 1);
    ipynb_tab_mark_changed(&*t);
    ipynb_tab_queue_rebuild(&*t, first);
}

/// The selection keys (Ctrl+Shift+Up / Down, Esc) and those of the actions
/// (Ctrl+Shift+C / X / V / M); TRUE when key is one of them
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_select_key(t: &IpynbTab, keyval: c_uint, mods: gdk::GdkModifierType) -> Gboolean {
    let t = std::ptr::from_ref(t).cast_mut();
    if keyval == gdk::GDK_KEY_Escape as c_uint && mods == 0 && ipynb_select_count(&*t) > 1 {
        ipynb_select_clear(&*t);
        return 1;
    }
    if mods != gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK {
        return 0;
    }
    match gdk::gdk_keyval_to_lower(keyval) as c_int {
        gdk::GDK_KEY_Up | gdk::GDK_KEY_Down => {
            ipynb_select_extend(&*t, if keyval == gdk::GDK_KEY_Up as c_uint { -1 } else { 1 });
        }
        gdk::GDK_KEY_c => ipynb_select_copy(&*t, (*t).current.get()),
        gdk::GDK_KEY_x => ipynb_select_cut(&*t, (*t).current.get()),
        gdk::GDK_KEY_v => ipynb_select_paste(&*t, (*t).current.get()),
        gdk::GDK_KEY_m => ipynb_select_merge(&*t, (*t).current.get()),
        _ => return 0,
    }
    1
}
