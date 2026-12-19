//! The cell of the Graph column of the History view
//! (git/git_graph_cell.rs): the lanes and the dot of one commit's row
//! (git_graph), drawn in the palette colours.

#![forbid(unsafe_code)]

use crate::git::git_graph::GitGraphRow;
use crate::theme::palette::{palette_rgb, PAL_ACCENT_FG, PAL_DIFF_HUNK_FG, PAL_GIT_ADDED, PAL_GIT_MODIFIED,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_YELLOW};
use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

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

mod imp {
    use super::*;

    /// The drawing area with the row it draws
    #[derive(Default)]
    pub struct GitGraphCell {
        pub row: RefCell<Option<GitGraphRow>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GitGraphCell {
        const NAME: &'static str = "LookinGitGraphCell";
        type Type = super::GitGraphCell;
        type ParentType = gtk4::DrawingArea;
    }

    impl ObjectImpl for GitGraphCell {}
    impl WidgetImpl for GitGraphCell {}
    impl DrawingAreaImpl for GitGraphCell {}
}

glib::wrapper! {
    /// A cell of the Graph column
    pub struct GitGraphCell(ObjectSubclass<imp::GitGraphCell>)
        @extends gtk4::DrawingArea, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

fn set_lane_color(cr: &cairo::Context, color: c_uint) {
    let (r, g, b) = palette_rgb(LANE_COLORS[color as usize % LANE_COLORS.len()] as c_int);
    cr.set_source_rgb(r, g, b);
}

fn lane_x(col: c_uint) -> f64 {
    LANE_W * col as f64 + LANE_W / 2.0
}

/// A line from (x1, y1) down to (x2, y2): straight in one lane, else a
/// curve leaving and reaching its lanes upright
fn draw_line(cr: &cairo::Context, x1: f64, y1: f64, x2: f64, y2: f64) {
    cr.move_to(x1, y1);
    if x1 == x2 {
        cr.line_to(x2, y2);
    } else {
        let ym = (y1 + y2) / 2.0;
        cr.curve_to(x1, ym, x2, ym, x2, y2);
    }
    let _ = cr.stroke();
}

fn on_draw(cell: &GitGraphCell, cr: &cairo::Context, height: c_int) {
    let row = cell.imp().row.borrow();
    let Some(row) = row.as_ref() else {
        return;
    };
    let mid = height as f64 / 2.0;
    cr.set_line_width(LINE_W);
    cr.set_line_cap(cairo::LineCap::Butt);
    for l in &row.lines {
        set_lane_color(cr, l.color as c_uint);
        if l.bottom {
            draw_line(cr, lane_x(l.from as c_uint), mid, lane_x(l.to as c_uint), height as f64);
        } else {
            draw_line(cr, lane_x(l.from as c_uint), 0.0, lane_x(l.to as c_uint), mid);
        }
    }
    set_lane_color(cr, row.node_color);
    cr.arc(lane_x(row.node), mid, DOT_R, 0.0, 2.0 * std::f64::consts::PI);
    let _ = cr.fill();
}

/// A new, empty cell
pub fn git_graph_cell_new() -> GitGraphCell {
    let cell: GitGraphCell = glib::Object::new();
    cell.set_hexpand(true);
    cell.set_vexpand(true);
    cell.set_draw_func(|area, cr, _width, height| {
        if let Some(cell) = area.downcast_ref::<GitGraphCell>() {
            on_draw(cell, cr, height);
        }
    });
    cell
}

/// Draw row in cell, a cell of git_graph_cell_new() (copied; None: nothing)
pub fn git_graph_cell_set_row(cell: &gtk4::Widget, row: Option<&GitGraphRow>) {
    let Some(cell) = cell.downcast_ref::<GitGraphCell>() else { return };
    cell.imp().row.replace(row.cloned());
    cell.queue_draw();
}

/// Width of the column for rows of lanes columns (with its padding)
pub fn git_graph_cell_column_width(lanes: c_uint) -> c_int {
    let lanes = lanes.clamp(1, MAX_LANES);
    (LANE_W * lanes as f64).ceil() as c_int + CELL_PAD_X
}
