//! The cell of the Graph column of the History view
//! (src/git/git_graph_cell.h): the lanes and the dot of one commit's row
//! (git_graph), drawn in the palette colours.
//!
//! Written on the C API of GTK, as the C was.

use crate::git::git_graph::{GitGraphLine, GitGraphRow};
use crate::theme::palette::{palette_rgb, PAL_ACCENT_FG, PAL_DIFF_HUNK_FG, PAL_GIT_ADDED, PAL_GIT_MODIFIED,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_YELLOW};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const ROW_KEY: &CStr = c"lookin-git-graph-row";
/// room of a lane
const LANE_W: f64 = 14.0;
/// thickness of its line
const LINE_W: f64 = 1.6;
/// radius of a commit's dot
const DOT_R: f64 = 3.6;
/// the horizontal padding of the table's cells (theme.c)
const CELL_PAD_X: c_int = 12;
/// GIT_GRAPH_CELL_MAX_LANES: columns drawn at most, the lanes past them are cut
const MAX_LANES: c_uint = 12;

/// The colours of the lanes, in turn
const LANE_COLORS: [usize; 8] = [PAL_ACCENT_FG, PAL_GIT_ADDED, PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_GIT_MODIFIED,
                                 PAL_ICON_PINK, PAL_DIFF_HUNK_FG, PAL_ICON_YELLOW];

unsafe fn set_lane_color(cr: *mut cairo::cairo_t, color: c_uint) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(LANE_COLORS[color as usize % LANE_COLORS.len()] as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
}

fn lane_x(col: c_uint) -> f64 {
    LANE_W * col as f64 + LANE_W / 2.0
}

/// A line from (x1, y1) down to (x2, y2): straight in one lane, else a
/// curve leaving and reaching its lanes upright
unsafe fn draw_line(cr: *mut cairo::cairo_t, x1: f64, y1: f64, x2: f64, y2: f64) {
    cairo::cairo_move_to(cr, x1, y1);
    if x1 == x2 {
        cairo::cairo_line_to(cr, x2, y2);
    } else {
        let ym = (y1 + y2) / 2.0;
        cairo::cairo_curve_to(cr, x1, ym, x2, ym, x2, y2);
    }
    cairo::cairo_stroke(cr);
}

/// The lines of a row, which follow it in the same block
unsafe fn lines_of<'a>(row: *const GitGraphRow) -> &'a [GitGraphLine] {
    let first = (row as *const u8).add(std::mem::size_of::<GitGraphRow>()) as *const GitGraphLine;
    std::slice::from_raw_parts(first, (*row).n_lines as usize)
}

unsafe extern "C" fn on_draw(area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, _width: c_int, height: c_int,
                             _data: *mut c_void) {
    let row = gobject::g_object_get_data(area.cast(), ROW_KEY.as_ptr()) as *const GitGraphRow;
    if row.is_null() {
        return;
    }
    let mid = height as f64 / 2.0;
    cairo::cairo_set_line_width(cr, LINE_W);
    cairo::cairo_set_line_cap(cr, cairo::LINE_CAP_BUTT);
    for l in lines_of(row) {
        set_lane_color(cr, l.color as c_uint);
        if l.bottom != 0 {
            draw_line(cr, lane_x(l.from as c_uint), mid, lane_x(l.to as c_uint), height as f64);
        } else {
            draw_line(cr, lane_x(l.from as c_uint), 0.0, lane_x(l.to as c_uint), mid);
        }
    }
    set_lane_color(cr, (*row).node_color);
    cairo::cairo_arc(cr, lane_x((*row).node), mid, DOT_R, 0.0, 2.0 * std::f64::consts::PI);
    cairo::cairo_fill(cr);
}

/// A new, empty cell
#[no_mangle]
pub extern "C" fn git_graph_cell_new() -> *mut Widget {
    // SAFETY: GTK calls on a new widget
    unsafe {
        let area = gtk::gtk_drawing_area_new();
        gtk::gtk_widget_set_hexpand(area, 1);
        gtk::gtk_widget_set_vexpand(area, 1);
        gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_draw), null_mut(), None);
        area
    }
}

/// Draw row in cell (copied; NULL: nothing)
///
/// # Safety
/// `cell` is a cell of git_graph_cell_new(), `row` NULL or a row of
/// git_graph_add() (its lines after it).
#[no_mangle]
pub unsafe extern "C" fn git_graph_cell_set_row(cell: *mut Widget, row: *const GitGraphRow) {
    let mut copy: *mut c_void = null_mut();
    if !row.is_null() {
        let size = std::mem::size_of::<GitGraphRow>() + (*row).n_lines as usize * std::mem::size_of::<GitGraphLine>();
        copy = glib::g_malloc(size);
        std::ptr::copy_nonoverlapping(row as *const u8, copy as *mut u8, size);
    }
    gobject::g_object_set_data_full(cell.cast(), ROW_KEY.as_ptr(), copy, Some(glib::g_free));
    gtk::gtk_widget_queue_draw(cell);
}

/// Width of the column for rows of lanes columns (with its padding)
#[no_mangle]
pub extern "C" fn git_graph_cell_column_width(lanes: c_uint) -> c_int {
    let lanes = lanes.clamp(1, MAX_LANES);
    (LANE_W * lanes as f64).ceil() as c_int + CELL_PAD_X
}
