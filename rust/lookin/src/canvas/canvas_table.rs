//! The table of a Canvas page block (src/canvas/canvas_table.h): a grid of
//! entries over the cells of its CanvasBlock, the first row a header; the
//! row and column changes of the table bar at the current cell.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_doc::{canvas_table_delete_col, canvas_table_delete_row, canvas_table_get_cell,
                                canvas_table_get_col_width, canvas_table_insert_col, canvas_table_insert_row,
                                canvas_table_set_cell, CanvasBlock};
use crate::gtk_glue::adopt;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_int, c_ulong, c_void, CStr};
use std::ptr::null_mut;

/// CanvasTableAction
pub const CANVAS_TABLE_ROW_ABOVE: c_int = 0;
pub const CANVAS_TABLE_ROW_BELOW: c_int = 1;
pub const CANVAS_TABLE_ROW_DELETE: c_int = 2;
pub const CANVAS_TABLE_COL_LEFT: c_int = 3;
pub const CANVAS_TABLE_COL_RIGHT: c_int = 4;
pub const CANVAS_TABLE_COL_DELETE: c_int = 5;

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const TABLE_STATE_KEY: &CStr = c"canvas-table-state";

// CanvasTableAction
const ROW_ABOVE: c_int = 0;
const ROW_BELOW: c_int = 1;
const ROW_DELETE: c_int = 2;
const COL_LEFT: c_int = 3;
const COL_RIGHT: c_int = 4;
const COL_DELETE: c_int = 5;

pub type CanvasTableChangeNotify = Option<unsafe extern "C" fn(*mut CanvasBlock, *mut c_void)>;

struct CanvasTableState {
    block: *mut CanvasBlock,
    on_change: CanvasTableChangeNotify,
    user_data: *mut c_void,
    box_: *mut Widget,
    grid: *mut Widget,
    rebuilding: bool,
    cur_row: c_int, // current cell; -1: none yet
    cur_col: c_int,
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(
            c".canvas-table-box { background-color: @bg_view; border-radius: 4px; }.canvas-table-grid { border: 1px solid @border; border-radius: 2px; }.canvas-table-cell { background-color: transparent; color: @fg_text; border: 1px solid @rule; border-radius: 0; min-height: 24px; padding: 2px 6px; font-family: @font_ui; }.canvas-table-cell:focus { border-color: @accent; background-color: @bg_block; }.canvas-table-header { font-weight: bold; background-color: @bg_block; }"
                .as_ptr(),
        );
    }
}

unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0)
}

unsafe fn get_int(object: *mut c_void, key: &CStr) -> c_int {
    gobject::g_object_get_data(object.cast(), key.as_ptr()) as isize as c_int
}

unsafe fn state_of(w: *mut c_void) -> *mut CanvasTableState {
    gobject::g_object_get_data(w.cast(), TABLE_STATE_KEY.as_ptr()) as *mut CanvasTableState
}

unsafe extern "C" fn on_cell_changed(editable: *mut gtk::GtkEditable, _user_data: *mut c_void) {
    let st = state_of(editable.cast());
    if st.is_null() || (*st).rebuilding {
        return;
    }
    let row = get_int(editable.cast(), c"row");
    let col = get_int(editable.cast(), c"col");
    let text = gtk::gtk_editable_get_text(editable);
    canvas_table_set_cell((*st).block, row, col, text);
    if let Some(f) = (*st).on_change {
        f((*st).block, (*st).user_data);
    }
}

unsafe extern "C" fn on_cell_focus(ctrl: *mut gtk::GtkEventController, user_data: *mut c_void) {
    let st = user_data as *mut CanvasTableState;
    let entry = gtk::gtk_event_controller_get_widget(ctrl);
    (*st).cur_row = get_int(entry.cast(), c"row");
    (*st).cur_col = get_int(entry.cast(), c"col");
}

/// Rebuilds the cells grid after row/col additions or removals
///
/// # Safety
/// `table_widget` is a widget.
pub unsafe extern "C" fn canvas_table_widget_rebuild(table_widget: *mut Widget) {
    let st = state_of(table_widget.cast());
    if st.is_null() {
        return;
    }
    (*st).rebuilding = true;

    // Remove old grid child and make a new one
    if !(*st).grid.is_null() {
        gtk::gtk_box_remove((*st).box_.cast(), (*st).grid);
    }
    (*st).grid = gtk::gtk_grid_new();
    gtk::gtk_widget_add_css_class((*st).grid, c"canvas-table-grid".as_ptr());
    gtk::gtk_grid_set_row_spacing((*st).grid.cast(), 0);
    gtk::gtk_grid_set_column_spacing((*st).grid.cast(), 0);
    gtk::gtk_box_append((*st).box_.cast(), (*st).grid);

    let b = (*st).block;
    for r in 0..(*b).table_rows {
        for c in 0..(*b).table_cols {
            let entry = gtk::gtk_entry_new();
            gtk::gtk_widget_add_css_class(entry, c"canvas-table-cell".as_ptr());
            if r == 0 {
                gtk::gtk_widget_add_css_class(entry, c"canvas-table-header".as_ptr());
            }
            let col_w = canvas_table_get_col_width(b, c);
            gtk::gtk_widget_set_size_request(entry, col_w.max(60), 28);
            gtk::gtk_widget_set_hexpand(entry, TRUE); // widened by the resize corner
            let txt = canvas_table_get_cell(b, r, c);
            gtk::gtk_editable_set_text(entry.cast(), if txt.is_null() { c"".as_ptr() } else { txt });

            gobject::g_object_set_data(entry.cast(), TABLE_STATE_KEY.as_ptr(), st.cast());
            gobject::g_object_set_data(entry.cast(), c"row".as_ptr(), r as isize as *mut c_void);
            gobject::g_object_set_data(entry.cast(), c"col".as_ptr(), c as isize as *mut c_void);
            type Changed = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
            connect(entry.cast(), c"changed", on_cell_changed as Changed, st.cast());
            let focus = gtk::gtk_event_controller_focus_new();
            type Enter = unsafe extern "C" fn(*mut gtk::GtkEventController, *mut c_void);
            connect(focus.cast(), c"enter", on_cell_focus as Enter, st.cast());
            gtk::gtk_widget_add_controller(entry, focus);

            gtk::gtk_grid_attach((*st).grid.cast(), entry, c, r, 1, 1);
        }
    }
    (*st).rebuilding = false;
}

fn clamp(x: c_int, lo: c_int, hi: c_int) -> c_int {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// The current cell, kept inside the table
unsafe fn current_cell(st: *const CanvasTableState) -> (c_int, c_int) {
    let rows = (*(*st).block).table_rows;
    let cols = (*(*st).block).table_cols;
    let row = if (*st).cur_row >= 0 { clamp((*st).cur_row, 0, rows - 1) } else { rows - 1 };
    let col = if (*st).cur_col >= 0 { clamp((*st).cur_col, 0, cols - 1) } else { cols - 1 };
    (row, col)
}

/// FALSE when the action would leave no row or no column
///
/// # Safety
/// `table_widget` is a widget.
pub unsafe extern "C" fn canvas_table_widget_can(table_widget: *mut Widget, action: c_int) -> Gboolean {
    let st = state_of(table_widget.cast());
    if st.is_null() {
        return FALSE;
    }
    if action == ROW_DELETE {
        return ((*(*st).block).table_rows > 1) as Gboolean;
    }
    if action == COL_DELETE {
        return ((*(*st).block).table_cols > 1) as Gboolean;
    }
    TRUE
}

/// Apply it; a cell being typed in keeps the focus, on its new place
///
/// # Safety
/// `table_widget` is a widget.
pub unsafe extern "C" fn canvas_table_widget_apply(table_widget: *mut Widget, action: c_int) {
    let st = state_of(table_widget.cast());
    if st.is_null() || canvas_table_widget_can(table_widget, action) == FALSE {
        return;
    }
    let root = gtk::gtk_widget_get_root(table_widget);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    let typing = !focus.is_null() && !(*st).grid.is_null() && gtk::gtk_widget_is_ancestor(focus, (*st).grid) != FALSE;
    let (mut row, mut col) = current_cell(st);
    let b = (*st).block;
    match action {
        ROW_ABOVE => canvas_table_insert_row(b, row),
        ROW_BELOW => {
            row += 1;
            canvas_table_insert_row(b, row)
        }
        ROW_DELETE => canvas_table_delete_row(b, row),
        COL_LEFT => canvas_table_insert_col(b, col),
        COL_RIGHT => {
            col += 1;
            canvas_table_insert_col(b, col)
        }
        COL_DELETE => canvas_table_delete_col(b, col),
        _ => {}
    }
    row = row.min((*b).table_rows - 1);
    col = col.min((*b).table_cols - 1);
    (*st).cur_row = row;
    (*st).cur_col = col;
    canvas_table_widget_rebuild((*st).box_);
    if typing {
        let cell = gtk::gtk_grid_get_child_at((*st).grid.cast(), col, row);
        if !cell.is_null() {
            gtk::gtk_widget_grab_focus(cell);
        }
    }
    if let Some(f) = (*st).on_change {
        f(b, (*st).user_data);
    }
}

unsafe extern "C" fn on_state_destroy(data: *mut c_void) {
    drop(Box::from_raw(data as *mut CanvasTableState));
}

/// Creates the table container widget displaying editable cells
///
/// # Safety
/// `b` is a table block alive as long as the widget.
pub unsafe extern "C" fn canvas_table_widget_new(b: *mut CanvasBlock, on_change: CanvasTableChangeNotify,
                                                 user_data: *mut c_void) -> *mut Widget {
    adopt();
    ensure_css();
    let st = Box::into_raw(Box::new(CanvasTableState { block: b, on_change, user_data, box_: null_mut(),
                                                       grid: null_mut(), rebuilding: false, cur_row: -1,
                                                       cur_col: -1 }));
    (*st).box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class((*st).box_, c"canvas-table-box".as_ptr());
    gobject::g_object_set_data_full((*st).box_.cast(), TABLE_STATE_KEY.as_ptr(), st.cast(), Some(on_state_destroy));

    canvas_table_widget_rebuild((*st).box_);
    (*st).box_
}
