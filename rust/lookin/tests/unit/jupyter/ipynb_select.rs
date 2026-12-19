//! ipynb_select: the cells selected together over a tab made by hand
//! (support/ipynb_test_tab.rs, the effects of the tab's functions logged):
//! the run from the anchor to the current cell (counts, ranges, an action
//! on another cell dropping it, the cells' class), extending it, Escape;
//! delete and Undo, move, set the type, copy / cut / paste, merge and its
//! Undo; the keys; a click on a head. Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{tab, take_calls};
use crate::support::{owned, setenv, Suite};
use gio::ffi as gi;
use glib::gobject_ffi as go;
use gtk4::gdk::ffi as gd;
use gtk4::ffi as g;
use lookin::jupyter::ipynb_doc::{ipynb_doc_cell_key, ipynb_doc_cell_source, ipynb_doc_cell_type, ipynb_doc_n_cells};
use lookin::jupyter::ipynb_select::*;
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::ffi::c_uint;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ipynb_select",
    display: true,
    init: Some(init),
    cases: &[
        ("run", run),
        ("extend", extend),
        ("delete_undo", delete_undo),
        ("move_type", move_type),
        ("clipboard", clipboard),
        ("merge", merge),
        ("head", head),
    ],
    ..Suite::BASE
};

// IpynbCellType of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN};

const CTRL_SHIFT: gd::GdkModifierType = gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK;

/// ipynb_select_key() of a raw key and modifiers
fn select_key(t: *mut IpynbTab, keyval: c_uint, mods: gd::GdkModifierType) -> bool {
    // SAFETY: the tab of the test, alive; a key value
    unsafe { ipynb_select_key(&*t, glib::translate::from_glib(keyval), gtk4::gdk::ModifierType::from_bits_truncate(mods)) }
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

/// The sources of the cells, joined by |
unsafe fn sources(t: *mut IpynbTab) -> String {
    unsafe {
        (0..ipynb_doc_n_cells((*t).doc.get().cast()))
            .map(|i| owned(ipynb_doc_cell_source((*t).doc.get().cast(), i)).unwrap_or_else(|| "(null)".into()))
            .collect::<Vec<_>>()
            .join("|")
    }
}

unsafe fn assert_sources(t: *mut IpynbTab, expected: &str) {
    unsafe { assert_eq!(sources(t), expected) };
}

unsafe fn view_of(t: *mut IpynbTab, i: c_uint) -> *mut g::GtkWidget {
    unsafe {
        assert!(i < (*t).views.len());
        (*t).views.raw(i as usize)
    }
}

/// Which cells have the class ipynb-selected, as 0 / 1
unsafe fn selected(t: *mut IpynbTab) -> String {
    unsafe {
        (0..(*t).views.len())
            .map(|i| {
                let cell = g::gtk_widget_get_parent(view_of(t, i));
                if g::gtk_widget_has_css_class(cell, c"ipynb-selected".as_ptr()) != 0 {
                    '1'
                } else {
                    '0'
                }
            })
            .collect()
    }
}

unsafe fn assert_selected(t: *mut IpynbTab, expected: &str) {
    unsafe { assert_eq!(selected(t), expected) };
}

const FOUR: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"a\"]},",
    " {\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"b\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"c\"]},",
    " {\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"d\"]}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

unsafe fn select_tab() -> (*mut IpynbTab, *mut g::GtkWidget) {
    unsafe {
        let r = tab(Some(FOUR));
        take_calls();
        r
    }
}

unsafe fn done(t: *mut IpynbTab, win: *mut g::GtkWidget) {
    unsafe {
        if (*t).save_source.get() != 0 {
            (*t).save_source.remove();
        }
        ipynb_select_drop_deleted(&*t);
        g::gtk_window_destroy(win.cast());
    }
}

unsafe fn key(t: *mut IpynbTab, i: c_uint) -> c_uint {
    unsafe { ipynb_doc_cell_key((*t).doc.get().cast(), i) }
}

fn run() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win) = select_tab();
        assert_eq!(ipynb_select_count(&*t), 1);
        assert_eq!(ipynb_select_count_at(&*t, 2), 1);
        // From cell 3 (the anchor) up to cell 1 (the current one)
        (*t).anchor.set(key(t, 3));
        (*t).current.set(1);
        assert_eq!(ipynb_select_count(&*t), 3);
        assert_eq!(ipynb_select_count_at(&*t, 2), 3);
        assert_eq!(ipynb_select_count_at(&*t, 0), 1);
        ipynb_select_show(&*t);
        assert_calls("info");
        assert_selected(t, "0111");
        let (first, last) = ipynb_select_range(&*t, 3);
        assert_eq!(first, 1);
        assert_eq!(last, 3);
        assert_calls("");
        // An action on another cell: the selection dropped
        let (first, last) = ipynb_select_range(&*t, 0);
        assert_eq!(first, 0);
        assert_eq!(last, 0);
        assert_eq!((*t).anchor.get(), 0);
        assert_calls("info");
        assert_selected(t, "0000");
        ipynb_select_clear(&*t);
        assert_calls("");
        // The anchor's cell gone: no run
        (*t).anchor.set(123456);
        assert_eq!(ipynb_select_count(&*t), 1);
        assert_eq!((*t).anchor.get(), 0);
        // One cell selected: not shown as a run
        (*t).anchor.set(key(t, 1));
        ipynb_select_show(&*t);
        assert_selected(t, "0000");
        take_calls();
        done(t, win);
    }
}

fn extend() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win) = select_tab();
        (*t).current.set(1);
        ipynb_select_extend(&*t, 1);
        assert_calls("focus(2,1) info");
        assert_eq!((*t).extending.get(), 0);
        assert_eq!((*t).anchor.get(), key(t, 1));
        assert_selected(t, "0110");
        ipynb_select_extend_to(&*t, 0);
        assert_calls("focus(0,1) info");
        assert_selected(t, "1100");
        ipynb_select_extend_to(&*t, 4); // past the end
        assert_calls("");
        // Escape drops a run, else is not taken
        assert!(select_key(t, gd::GDK_KEY_Escape as c_uint, 0));
        assert_calls("info");
        assert_selected(t, "0000");
        assert!(!select_key(t, gd::GDK_KEY_Escape as c_uint, 0));
        // Ctrl+Shift+Up / Down
        (*t).current.set(2);
        assert!(select_key(t, gd::GDK_KEY_Up as c_uint, CTRL_SHIFT));
        assert_calls("focus(1,1) info");
        assert!(select_key(t, gd::GDK_KEY_Down as c_uint, CTRL_SHIFT));
        assert_calls("focus(2,1) info");
        assert!(!select_key(t, gd::GDK_KEY_Down as c_uint, gd::GDK_CONTROL_MASK));
        assert!(!select_key(t, gd::GDK_KEY_a as c_uint, CTRL_SHIFT));
        assert_calls("");
        done(t, win);
    }
}

fn delete_undo() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win) = select_tab();
        ipynb_select_undo_delete(&*t); // nothing deleted
        assert_calls("");
        ipynb_select_delete(&*t, 1);
        assert_calls("status(Modified,0) rebuild(1)");
        assert_sources(t, "a|c|d");
        assert!((*t).dirty.get() != 0);
        assert!(g::gtk_widget_get_visible((*t).undo_button.get()) != 0);
        assert_eq!((*t).deleted.borrow().len(), 1);
        ipynb_select_undo_delete(&*t);
        assert_calls("status(Modified,0) rebuild(1)");
        assert_sources(t, "a|b|c|d");
        assert_eq!(g::gtk_widget_get_visible((*t).undo_button.get()), 0);
        assert_eq!((*t).deleted.borrow().len(), 0);
        // A run deleted: the last cells, the focus on the cell before
        (*t).anchor.set(key(t, 2));
        (*t).current.set(3);
        ipynb_select_delete(&*t, 3);
        assert_calls("status(Modified,0) rebuild(1)");
        assert_sources(t, "a|b");
        assert_eq!((*t).anchor.get(), 0);
        // Every cell deleted: one empty cell left
        (*t).anchor.set(key(t, 0));
        (*t).current.set(1);
        ipynb_select_delete(&*t, 0);
        assert_calls("status(Modified,0) rebuild(0)");
        assert_sources(t, "");
        assert_eq!((*t).deleted.borrow().len(), 2);
        ipynb_select_delete(&*t, 5); // no such cell
        assert_calls("");
        ipynb_select_undo_delete(&*t);
        take_calls();
        assert_sources(t, "a|b|");
        done(t, win);
    }
}

fn move_type() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win) = select_tab();
        ipynb_select_move(&*t, 0, -1);
        ipynb_select_move(&*t, 3, 1);
        assert_calls("");
        ipynb_select_move(&*t, 0, 1);
        assert_calls("status(Modified,0) rebuild(1)");
        assert_sources(t, "b|a|c|d");
        // A run moved up: kept as it is
        (*t).anchor.set(key(t, 2));
        (*t).current.set(3);
        ipynb_select_move(&*t, 2, -1);
        assert_calls("status(Modified,0) rebuild(2)");
        assert_sources(t, "b|c|d|a");
        // The type: only the cells of another type, made Markdown still edited
        (*t).anchor.set(0);
        ipynb_select_set_type(&*t, 0, IPYNB_CELL_CODE as i32);
        assert_calls("");
        ipynb_select_set_type(&*t, 0, IPYNB_CELL_MARKDOWN as i32);
        assert_calls("status(Modified,0) rebuild(0)");
        assert_eq!(ipynb_doc_cell_type((*t).doc.get().cast(), 0), (IPYNB_CELL_MARKDOWN as i32));
        assert!((*t).editing.contains(key(t, 0)));
        done(t, win);
    }
}

fn clipboard() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win) = select_tab();
        ipynb_select_paste(&*t, 0);
        assert_calls("status(No cells to paste: copy some first,0)");
        ipynb_select_copy(&*t, 1);
        assert_calls("status(1 cell copied,0)");
        ipynb_select_paste(&*t, 3);
        assert_calls("status(Modified,0) rebuild(4)");
        assert_sources(t, "a|b|c|d|b");
        // The pasted cells selected
        assert_eq!((*t).anchor.get(), key(t, 4));
        // Ctrl+Shift+C on a run of two, Ctrl+Shift+V
        (*t).anchor.set(key(t, 0));
        (*t).current.set(1);
        assert!(select_key(t, gd::GDK_KEY_C as c_uint, CTRL_SHIFT));
        assert_calls("status(2 cells copied,0)");
        assert!(select_key(t, gd::GDK_KEY_v as c_uint, CTRL_SHIFT));
        assert_calls("status(Modified,0) rebuild(3)");
        assert_sources(t, "a|b|a|b|c|d|b");
        // Cut: copied, then deleted
        (*t).anchor.set(0);
        assert!(select_key(t, gd::GDK_KEY_x as c_uint, CTRL_SHIFT));
        assert_calls("status(1 cell copied,0) status(Modified,0) rebuild(3)");
        assert_sources(t, "a|b|a|c|d|b");
        done(t, win);
    }
}

fn merge() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win) = select_tab();
        ipynb_select_merge(&*t, 3);
        assert_calls("status(No cell below to merge with,0)");
        assert!(select_key(t, gd::GDK_KEY_m as c_uint, CTRL_SHIFT)); // cell 0 with cell 1
        assert_calls("status(2 cells merged,0) status(Modified,0) rebuild(0)");
        assert_eq!(ipynb_doc_n_cells((*t).doc.get().cast()), 3);
        assert!(g::gtk_widget_get_visible((*t).undo_button.get()) != 0);
        // A run of three
        (*t).anchor.set(key(t, 0));
        (*t).current.set(2);
        ipynb_select_merge(&*t, 1);
        assert_calls("status(3 cells merged,0) status(Modified,0) rebuild(0)");
        assert_eq!(ipynb_doc_n_cells((*t).doc.get().cast()), 1);
        assert_eq!((*t).anchor.get(), 0);
        // Undo: the merged cell gives way to the cells it was made of
        ipynb_select_undo_delete(&*t);
        assert_calls("status(Modified,0) rebuild(0)");
        assert_eq!(ipynb_doc_n_cells((*t).doc.get().cast()), 3);
        assert_eq!(owned(ipynb_doc_cell_source((*t).doc.get().cast(), 2)).as_deref(), Some("d"));
        done(t, win);
    }
}

fn head() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win) = select_tab();
        let head = g::gtk_widget_get_first_child(g::gtk_widget_get_parent(view_of(t, 2)));
        ipynb_select_add_head(&*t, 2, &glib::translate::from_glib_borrow::<_, gtk4::Widget>(head));
        let ctl = g::gtk_widget_observe_controllers(head);
        let mut click: *mut g::GtkGesture = null_mut();
        for i in 0..gi::g_list_model_get_n_items(ctl) {
            let c = gi::g_list_model_get_item(ctl, i);
            if go::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                click = c.cast();
            }
            go::g_object_unref(c.cast());
        }
        go::g_object_unref(ctl.cast());
        assert!(!click.is_null());
        assert_eq!(g::gtk_gesture_single_get_button(click.cast()), gd::GDK_BUTTON_PRIMARY as c_uint);
        go::g_signal_emit_by_name(click.cast(), c"pressed".as_ptr(), 1i32, 2.0f64, 2.0f64);
        assert_calls("focus(2,0)");
        done(t, win);
    }
}
