//! pane_geometry: choosing the pane next to another one.

use crate::support::Suite;
use lookin::widgets::pane_geometry::{pane_drop_zone, pane_find_neighbor, pane_zone_rect, PaneRect};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "pane_geometry",
    display: false,
    cases: &[
        ("grid_row_column", grid_stays_in_row_or_column),
        ("grid_edges", grid_edges),
        ("same_row_first", prefers_same_row_over_nearer_center),
        ("other_rows_ignored", ignores_other_rows),
        ("touching_edges", touching_edges_with_handle),
        ("drop_zone", drop_zone),
        ("zone_rect", zone_rect),
    ],
    ..Suite::BASE
};

// PaneDirection, PaneZone (src/widgets/pane_geometry.h)
const PANE_DIR_RIGHT: c_int = 0;
const PANE_DIR_LEFT: c_int = 1;
const PANE_DIR_UP: c_int = 2;
const PANE_DIR_DOWN: c_int = 3;
const PANE_ZONE_CENTER: c_int = 0;
const PANE_ZONE_LEFT: c_int = 1;
const PANE_ZONE_RIGHT: c_int = 2;
const PANE_ZONE_TOP: c_int = 3;
const PANE_ZONE_BOTTOM: c_int = 4;

const fn r(x: f64, y: f64, width: f64, height: f64) -> PaneRect {
    PaneRect { x, y, width, height }
}

/// 2x2 grid of 100x100 panes: 0 top-left, 1 top-right, 2 bottom-left,
/// 3 bottom-right
const GRID: [PaneRect; 4] = [r(0., 0., 100., 100.), r(100., 0., 100., 100.), r(0., 100., 100., 100.), r(100., 100., 100., 100.)];

fn neighbor(cur: &PaneRect, panes: &[PaneRect], dir: c_int) -> c_int {
    // SAFETY: cur and the array of its length
    unsafe { pane_find_neighbor(cur, panes.as_ptr(), panes.len() as u32, dir) }
}

fn zone(area: &PaneRect, x: f64, y: f64) -> c_int {
    // SAFETY: a rectangle
    unsafe { pane_drop_zone(area, x, y) }
}

fn grid_stays_in_row_or_column() {
    assert_eq!(neighbor(&GRID[2], &GRID, PANE_DIR_RIGHT), 3);
    assert_eq!(neighbor(&GRID[0], &GRID, PANE_DIR_RIGHT), 1);
    assert_eq!(neighbor(&GRID[3], &GRID, PANE_DIR_LEFT), 2);
    assert_eq!(neighbor(&GRID[1], &GRID, PANE_DIR_DOWN), 3);
    assert_eq!(neighbor(&GRID[2], &GRID, PANE_DIR_UP), 0);
}

fn grid_edges() {
    assert_eq!(neighbor(&GRID[3], &GRID, PANE_DIR_RIGHT), -1);
    assert_eq!(neighbor(&GRID[0], &GRID, PANE_DIR_UP), -1);
    assert_eq!(neighbor(&GRID[0], &GRID, PANE_DIR_LEFT), -1);
}

fn prefers_same_row_over_nearer_center() {
    // Top row: narrow left pane, wide right pane; bottom row: wide left
    // pane, narrow right pane. From the bottom left, the top right pane's
    // center is nearer horizontally but the bottom right one is in the row.
    let panes = [r(0., 0., 50., 100.), r(50., 0., 150., 100.), r(0., 100., 150., 100.), r(150., 100., 50., 100.)];
    assert_eq!(neighbor(&panes[2], &panes, PANE_DIR_RIGHT), 3);
}

fn ignores_other_rows() {
    // Bottom row has a single pane; only the top row has a right pane.
    let panes = [r(0., 0., 100., 100.), r(100., 0., 100., 100.), r(0., 100., 200., 100.), r(0., 200., 100., 100.)];
    assert_eq!(neighbor(&panes[3], &panes, PANE_DIR_RIGHT), -1);
    // A full-width pane below both top panes is below each of them.
    assert_eq!(neighbor(&panes[1], &panes, PANE_DIR_DOWN), 2);
}

fn touching_edges_with_handle() {
    // A 1 px paned handle sits between the panes.
    let panes = [r(0., 0., 100., 100.), r(101., 0., 100., 100.)];
    assert_eq!(neighbor(&panes[0], &panes, PANE_DIR_RIGHT), 1);
    assert_eq!(neighbor(&panes[1], &panes, PANE_DIR_LEFT), 0);
}

fn drop_zone() {
    let area = r(100., 50., 400., 200.);
    assert_eq!(zone(&area, 300., 150.), PANE_ZONE_CENTER);
    assert_eq!(zone(&area, 110., 150.), PANE_ZONE_LEFT);
    assert_eq!(zone(&area, 490., 150.), PANE_ZONE_RIGHT);
    assert_eq!(zone(&area, 300., 55.), PANE_ZONE_TOP);
    assert_eq!(zone(&area, 300., 245.), PANE_ZONE_BOTTOM);
    // Near a corner the nearest edge wins (relative to the pane size).
    assert_eq!(zone(&area, 104., 60.), PANE_ZONE_LEFT);
    assert_eq!(zone(&area, 140., 52.), PANE_ZONE_TOP);
    // Just inside the edge band, then just outside it.
    assert_eq!(zone(&area, 199., 150.), PANE_ZONE_LEFT);
    assert_eq!(zone(&area, 201., 150.), PANE_ZONE_CENTER);
    let empty = r(0., 0., 0., 0.);
    assert_eq!(zone(&empty, 0., 0.), PANE_ZONE_CENTER);
}

fn zone_rect() {
    let area = r(100., 50., 400., 200.);
    let rect = |z| {
        // SAFETY: a rectangle
        unsafe { pane_zone_rect(&area, z) }
    };
    let z = rect(PANE_ZONE_RIGHT);
    assert_eq!(z.x, 300.);
    assert_eq!(z.width, 200.);
    assert_eq!(z.height, 200.);
    let z = rect(PANE_ZONE_BOTTOM);
    assert_eq!(z.y, 150.);
    assert_eq!(z.height, 100.);
    let z = rect(PANE_ZONE_LEFT);
    assert_eq!(z.x, 100.);
    assert_eq!(z.width, 200.);
    let z = rect(PANE_ZONE_CENTER);
    assert_eq!(z.width, 400.);
}
