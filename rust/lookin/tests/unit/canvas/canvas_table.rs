//! canvas_table: the grid of entries over the cells (header row, sizes,
//! texts), typing in a cell changing the block and calling back, can /
//! apply at the current cell (the last one before any is focused), a cell
//! being typed in keeping the focus on its new place, no change leaving no
//! row or column.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{focus, focus_in, has_class, last, to, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Entry, Grid, Label, Widget};
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_table::*;
use std::cell::Cell;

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

fn on_change() -> Option<CanvasTableChangeNotify> {
    Some(std::rc::Rc::new(|| CHANGES.set(CHANGES.get() + 1)))
}

fn grid_of(table: &Widget) -> Grid {
    to(last(table))
}

#[track_caller]
fn cell(table: &Widget, row: i32, col: i32) -> Entry {
    to(grid_of(table).child_at(col, row).expect("a cell"))
}

/// A table block
fn new_table(rows: i32, cols: i32) -> CanvasBlock {
    let mut doc = CanvasDoc::new();
    let b = doc.add_table(0, 0, rows, cols);
    for r in 0..rows {
        for c in 0..cols {
            b.set_cell(r, c, &format!("{r}.{c}"));
        }
    }
    b.set_col_width(0, 150);
    b.set_col_width(1, 45); // under the entries' minimum
    b.clone()
}

/// The table widget's block
fn block(t: &Widget) -> CanvasBlock {
    canvas_table_block(t).unwrap()
}

fn get_cell(t: &Widget, r: i32, c: i32) -> String {
    block(t).cell(r, c).to_string()
}

fn build() {
    if no_display() {
        return;
    }
    let b = new_table(2, 3);
    let t = &canvas_table_widget_new(&b, on_change());
    assert!(has_class(t, "canvas-table-box"));
    assert!(has_class(grid_of(t), "canvas-table-grid"));
    for r in 0..2 {
        for c in 0..3 {
            let e = cell(t, r, c);
            assert_eq!(e.text(), format!("{r}.{c}"));
            assert!(has_class(&e, "canvas-table-cell"));
            assert_eq!(has_class(&e, "canvas-table-header"), r == 0);
            assert_eq!(e.size_request(), (b.col_width(c).max(60), 28));
            assert!(e.hexpands());
        }
    }
    // Typed in: the block changes, the callback runs (on the delete and on
    // the insert)
    CHANGES.set(0);
    cell(t, 1, 2).set_text("new");
    assert_eq!(get_cell(t, 1, 2), "new");
    assert!(CHANGES.get() >= 1);
}

fn actions() {
    if no_display() {
        return;
    }
    let b = new_table(2, 2);
    let t = &canvas_table_widget_new(&b, on_change());
    assert!(canvas_table_widget_can(t, CANVAS_TABLE_ROW_DELETE));
    assert!(canvas_table_widget_can(t, CANVAS_TABLE_COL_DELETE));
    assert!(canvas_table_widget_can(t, CANVAS_TABLE_ROW_ABOVE));
    assert!(!canvas_table_widget_can(&Label::new(Some("x")), CANVAS_TABLE_ROW_ABOVE));
    CHANGES.set(0);
    // No cell yet (no window, nothing focused): the last row and column
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_BELOW);
    assert_eq!(block(t).table_rows, 3);
    assert_eq!(get_cell(t, 2, 0), "");
    assert_eq!(CHANGES.get(), 1);
    cell(t, 2, 1);
    let win = &window(t);
    // Typing in cell (0, 0): a column left of it, the focus kept on it
    cell(t, 0, 0).grab_focus();
    spin(50);
    canvas_table_widget_apply(t, CANVAS_TABLE_COL_LEFT);
    spin(50);
    assert_eq!(block(t).table_cols, 3);
    assert_eq!(get_cell(t, 0, 1), "0.0");
    assert!(focus_in(win, cell(t, 0, 0)));
    // Typing in cell (1, 1): a column right of it, the focus on the new one
    cell(t, 1, 1).grab_focus();
    spin(50);
    canvas_table_widget_apply(t, CANVAS_TABLE_COL_RIGHT);
    spin(50);
    assert_eq!(block(t).table_cols, 4);
    assert!(focus(win).is_some());
    assert!(focus_in(win, cell(t, 1, 2)));
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_DELETE);
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_DELETE);
    assert_eq!(block(t).table_rows, 1);
    assert!(!canvas_table_widget_can(t, CANVAS_TABLE_ROW_DELETE));
    let before = CHANGES.get();
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_DELETE);
    assert_eq!(block(t).table_rows, 1);
    assert_eq!(CHANGES.get(), before);
    for _ in 0..3 {
        canvas_table_widget_apply(t, CANVAS_TABLE_COL_DELETE);
    }
    assert_eq!(block(t).table_cols, 1);
    assert!(!canvas_table_widget_can(t, CANVAS_TABLE_COL_DELETE));
    canvas_table_widget_apply(t, CANVAS_TABLE_COL_RIGHT);
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_ABOVE);
    assert_eq!(block(t).table_cols, 2);
    assert_eq!(block(t).table_rows, 2);
    win.destroy();
    spin(30);
}
