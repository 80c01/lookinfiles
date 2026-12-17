//! canvas_table: the grid of entries over the cells (header row, sizes,
//! texts), typing in a cell changing the block and calling back, can /
//! apply at the current cell (the last one before any is focused), a cell
//! being typed in keeping the focus on its new place, no change leaving no
//! row or column.

use crate::support::app::spin;
use crate::support::display::{no_display, window};
use crate::support::widget_tree::{has_class, is_type, sink, unref};
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_table::*;
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "canvas_table",
    display: true,
    cases: &[("build", build), ("actions", actions)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CHANGES: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_change(_b: *mut CanvasBlock, _data: *mut c_void) {
    CHANGES.set(CHANGES.get() + 1);
}

fn grid_of(table: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_last_child(table) }
}

fn cell(table: *mut GtkWidget, row: i32, col: i32) -> *mut GtkWidget {
    // SAFETY: the table's last child is its grid
    unsafe { g::gtk_grid_get_child_at(grid_of(table).cast(), col, row) }
}

fn new_table(doc: *mut CanvasDoc, rows: i32, cols: i32) -> *mut CanvasBlock {
    // SAFETY: a live document
    unsafe {
        let b = canvas_doc_add_table(doc, 0, 0, rows, cols);
        for r in 0..rows {
            for c in 0..cols {
                let t = cstr(&format!("{r}.{c}"));
                canvas_table_set_cell(b, r, c, t.as_ptr());
            }
        }
        canvas_table_set_col_width(b, 0, 150);
        canvas_table_set_col_width(b, 1, 45); // under the entries' minimum
        b
    }
}

fn get_cell(b: *mut CanvasBlock, r: i32, c: i32) -> Option<String> {
    // SAFETY: a live table block
    unsafe { borrowed(canvas_table_get_cell(b, r, c)).map(str::to_string) }
}

fn can(t: *mut GtkWidget, action: i32) -> bool {
    // SAFETY: a live widget
    unsafe { canvas_table_widget_can(t.cast(), action) != 0 }
}

fn apply(t: *mut GtkWidget, action: i32) {
    // SAFETY: a live table widget
    unsafe { canvas_table_widget_apply(t.cast(), action) };
}

fn build() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the objects live until the end of the case
    unsafe {
        let doc = canvas_doc_new();
        let b = new_table(doc, 2, 3);
        let t: *mut GtkWidget = sink(canvas_table_widget_new(b, Some(on_change), null_mut()).cast());
        assert!(has_class(t, "canvas-table-box"));
        let grid = grid_of(t);
        assert!(is_type(grid, g::gtk_grid_get_type()));
        assert!(has_class(grid, "canvas-table-grid"));
        for r in 0..2 {
            for c in 0..3 {
                let e = cell(t, r, c);
                assert!(is_type(e, g::gtk_entry_get_type()));
                let want = format!("{r}.{c}");
                assert_eq!(borrowed(g::gtk_editable_get_text(e.cast())), Some(want.as_str()));
                assert!(has_class(e, "canvas-table-cell"));
                assert_eq!(has_class(e, "canvas-table-header"), r == 0);
                let (mut w, mut h) = (0, 0);
                g::gtk_widget_get_size_request(e, &mut w, &mut h);
                assert_eq!(w, canvas_table_get_col_width(b, c).max(60));
                assert_eq!(h, 28);
                assert_ne!(g::gtk_widget_get_hexpand(e), 0);
            }
        }
        // Typed in: the block changes, the callback runs (on the delete and on
        // the insert)
        CHANGES.set(0);
        g::gtk_editable_set_text(cell(t, 1, 2).cast(), c"new".as_ptr());
        assert_eq!(get_cell(b, 1, 2).as_deref(), Some("new"));
        assert!(CHANGES.get() >= 1);
        unref(t);
        canvas_doc_free(doc);
    }
}

fn focus_on(win: *mut GtkWidget, target: *mut GtkWidget) -> bool {
    // SAFETY: a live window and widget
    unsafe {
        let focus = g::gtk_root_get_focus(win.cast());
        !focus.is_null() && (focus == target || g::gtk_widget_is_ancestor(focus, target) != 0)
    }
}

fn actions() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the objects live until the end of the case
    unsafe {
        let doc = canvas_doc_new();
        let b = new_table(doc, 2, 2);
        let t: *mut GtkWidget = canvas_table_widget_new(b, Some(on_change), null_mut()).cast();
        assert!(can(t, CANVAS_TABLE_ROW_DELETE));
        assert!(can(t, CANVAS_TABLE_COL_DELETE));
        assert!(can(t, CANVAS_TABLE_ROW_ABOVE));
        assert!(!can(g::gtk_label_new(c"x".as_ptr()), CANVAS_TABLE_ROW_ABOVE));
        CHANGES.set(0);
        // No cell yet (no window, nothing focused): the last row and column
        apply(t, CANVAS_TABLE_ROW_BELOW);
        assert_eq!((*b).table_rows, 3);
        assert_eq!(get_cell(b, 2, 0).as_deref(), Some(""));
        assert_eq!(CHANGES.get(), 1);
        assert!(!cell(t, 2, 1).is_null());
        let win = window(t);
        // Typing in cell (0, 0): a column left of it, the focus kept on it
        g::gtk_widget_grab_focus(cell(t, 0, 0));
        spin(50);
        apply(t, CANVAS_TABLE_COL_LEFT);
        spin(50);
        assert_eq!((*b).table_cols, 3);
        assert_eq!(get_cell(b, 0, 1).as_deref(), Some("0.0"));
        assert!(focus_on(win, cell(t, 0, 0)));
        // Typing in cell (1, 1): a column right of it, the focus on the new one
        g::gtk_widget_grab_focus(cell(t, 1, 1));
        spin(50);
        apply(t, CANVAS_TABLE_COL_RIGHT);
        spin(50);
        assert_eq!((*b).table_cols, 4);
        assert!(!g::gtk_root_get_focus(win.cast()).is_null());
        assert!(focus_on(win, cell(t, 1, 2)));
        apply(t, CANVAS_TABLE_ROW_DELETE);
        apply(t, CANVAS_TABLE_ROW_DELETE);
        assert_eq!((*b).table_rows, 1);
        assert!(!can(t, CANVAS_TABLE_ROW_DELETE));
        let before = CHANGES.get();
        apply(t, CANVAS_TABLE_ROW_DELETE);
        assert_eq!((*b).table_rows, 1);
        assert_eq!(CHANGES.get(), before);
        for _ in 0..3 {
            apply(t, CANVAS_TABLE_COL_DELETE);
        }
        assert_eq!((*b).table_cols, 1);
        assert!(!can(t, CANVAS_TABLE_COL_DELETE));
        apply(t, CANVAS_TABLE_COL_RIGHT);
        apply(t, CANVAS_TABLE_ROW_ABOVE);
        assert_eq!((*b).table_cols, 2);
        assert_eq!((*b).table_rows, 2);
        g::gtk_window_destroy(win.cast());
        spin(30);
        canvas_doc_free(doc);
    }
}
