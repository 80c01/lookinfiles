//! The table of a Canvas page block (canvas/canvas_table.rs): a grid of
//! entries over the cells of its CanvasBlock, the first row a header; the
//! row and column changes of the table bar at the current cell.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::CanvasBlock;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::theme::theme_add_css_str;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// CanvasTableAction
pub const CANVAS_TABLE_ROW_ABOVE: i32 = 0;
pub const CANVAS_TABLE_ROW_BELOW: i32 = 1;
pub const CANVAS_TABLE_ROW_DELETE: i32 = 2;
pub const CANVAS_TABLE_COL_LEFT: i32 = 3;
pub const CANVAS_TABLE_COL_RIGHT: i32 = 4;
pub const CANVAS_TABLE_COL_DELETE: i32 = 5;

const TABLE_STATE_KEY: &str = "canvas-table-state";

/// Called after the cells or their rows and columns changed
pub type CanvasTableChangeNotify = Rc<dyn Fn()>;

struct CanvasTableState {
    block: RefCell<CanvasBlock>,
    on_change: Option<CanvasTableChangeNotify>,
    grid: RefCell<Option<gtk4::Grid>>,
    rebuilding: Cell<bool>,
    cur: Cell<(i32, i32)>, // current cell; -1: none yet
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c".canvas-table-box { background-color: @bg_view; border-radius: 4px; }.canvas-table-grid { border: 1px solid @border; border-radius: 2px; }.canvas-table-cell { background-color: transparent; color: @fg_text; border: 1px solid @rule; border-radius: 0; min-height: 24px; padding: 2px 6px; font-family: @font_ui; }.canvas-table-cell:focus { border-color: @accent; background-color: @bg_block; }.canvas-table-header { font-weight: bold; background-color: @bg_block; }");
}

fn state_of(w: &impl IsA<gtk4::Widget>) -> Option<Rc<CanvasTableState>> {
    rust_data::<gtk4::Widget, CanvasTableState>(w.as_ref(), TABLE_STATE_KEY)
}

fn notify(st: &CanvasTableState) {
    if let Some(f) = st.on_change.clone() {
        f();
    }
}

/// A copy of the table's block (None: not a table widget)
pub fn canvas_table_block(table_widget: &impl IsA<gtk4::Widget>) -> Option<CanvasBlock> {
    state_of(table_widget).map(|st| st.block.borrow().clone())
}

/// Rebuilds the cells grid after row/col additions or removals
pub fn canvas_table_widget_rebuild(table_widget: &impl IsA<gtk4::Widget>) {
    let Some(st) = state_of(table_widget) else {
        return;
    };
    let Some(box_) = table_widget.as_ref().downcast_ref::<gtk4::Box>() else {
        return;
    };
    st.rebuilding.set(true);

    // Remove old grid child and make a new one
    if let Some(old) = st.grid.take() {
        box_.remove(&old);
    }
    let grid = gtk4::Grid::new();
    grid.add_css_class("canvas-table-grid");
    grid.set_row_spacing(0);
    grid.set_column_spacing(0);
    box_.append(&grid);
    st.grid.replace(Some(grid.clone()));

    let (rows, cols) = {
        let b = st.block.borrow();
        (b.table_rows, b.table_cols)
    };
    for r in 0..rows {
        for c in 0..cols {
            let entry = gtk4::Entry::new();
            entry.add_css_class("canvas-table-cell");
            if r == 0 {
                entry.add_css_class("canvas-table-header");
            }
            let (col_w, text) = {
                let b = st.block.borrow();
                (b.col_width(c), b.cell(r, c).to_string())
            };
            entry.set_size_request(col_w.max(60), 28);
            entry.set_hexpand(true); // widened by the resize corner
            entry.set_text(&text);

            let weak = Rc::downgrade(&st);
            entry.connect_changed(move |e| {
                let Some(st) = weak.upgrade() else {
                    return;
                };
                if st.rebuilding.get() {
                    return;
                }
                st.block.borrow_mut().set_cell(r, c, &e.text());
                notify(&st);
            });
            let focus = gtk4::EventControllerFocus::new();
            let weak = Rc::downgrade(&st);
            focus.connect_enter(move |_| {
                if let Some(st) = weak.upgrade() {
                    st.cur.set((r, c));
                }
            });
            entry.add_controller(focus);

            grid.attach(&entry, c, r, 1, 1);
        }
    }
    st.rebuilding.set(false);
}

fn clamp(x: i32, lo: i32, hi: i32) -> i32 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// The current cell, kept inside the table
fn current_cell(st: &CanvasTableState) -> (i32, i32) {
    let b = st.block.borrow();
    let (cur_row, cur_col) = st.cur.get();
    let row = if cur_row >= 0 { clamp(cur_row, 0, b.table_rows - 1) } else { b.table_rows - 1 };
    let col = if cur_col >= 0 { clamp(cur_col, 0, b.table_cols - 1) } else { b.table_cols - 1 };
    (row, col)
}

/// false when the action would leave no row or no column (or for a widget
/// that is no table)
pub fn canvas_table_widget_can(table_widget: &impl IsA<gtk4::Widget>, action: i32) -> bool {
    let Some(st) = state_of(table_widget) else {
        return false;
    };
    let b = st.block.borrow();
    match action {
        CANVAS_TABLE_ROW_DELETE => b.table_rows > 1,
        CANVAS_TABLE_COL_DELETE => b.table_cols > 1,
        _ => true,
    }
}

/// Apply it; a cell being typed in keeps the focus, on its new place
pub fn canvas_table_widget_apply(table_widget: &impl IsA<gtk4::Widget>, action: i32) {
    let Some(st) = state_of(table_widget) else {
        return;
    };
    if !canvas_table_widget_can(table_widget, action) {
        return;
    }
    let focus = table_widget.as_ref().root().and_then(|r| r.focus());
    let grid = st.grid.borrow().clone();
    let typing = matches!((&focus, &grid), (Some(f), Some(g)) if f.is_ancestor(g));
    let (mut row, mut col) = current_cell(&st);
    {
        let mut b = st.block.borrow_mut();
        match action {
            CANVAS_TABLE_ROW_ABOVE => b.insert_row(row),
            CANVAS_TABLE_ROW_BELOW => {
                row += 1;
                b.insert_row(row)
            }
            CANVAS_TABLE_ROW_DELETE => b.delete_row(row),
            CANVAS_TABLE_COL_LEFT => b.insert_col(col),
            CANVAS_TABLE_COL_RIGHT => {
                col += 1;
                b.insert_col(col)
            }
            CANVAS_TABLE_COL_DELETE => b.delete_col(col),
            _ => {}
        }
        row = row.min(b.table_rows - 1);
        col = col.min(b.table_cols - 1);
    }
    st.cur.set((row, col));
    canvas_table_widget_rebuild(table_widget);
    if typing {
        let grid = st.grid.borrow().clone();
        if let Some(cell) = grid.and_then(|g| g.child_at(col, row)) {
            cell.grab_focus();
        }
    }
    notify(&st);
}

/// Creates the table container widget displaying editable cells over a
/// copy of b
pub fn canvas_table_widget_new(b: &CanvasBlock, on_change: Option<CanvasTableChangeNotify>) -> gtk4::Widget {
    crate::gtk_glue::adopt();
    ensure_css();
    let box_ = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    box_.add_css_class("canvas-table-box");
    let st = CanvasTableState {
        block: RefCell::new(b.clone()),
        on_change,
        grid: RefCell::new(None),
        rebuilding: Cell::new(false),
        cur: Cell::new((-1, -1)),
    };
    set_rust_data(&box_, TABLE_STATE_KEY, Rc::new(st));
    canvas_table_widget_rebuild(&box_);
    box_.upcast()
}
