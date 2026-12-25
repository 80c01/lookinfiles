//! pane_geometry: choosing the pane next to another one.

use crate::support::Suite;
use lookin::widgets::pane_geometry::PaneDir;
use lookin::widgets::pane_geometry::PaneZone;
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

// PaneDirection, PaneZone (widgets/pane_geometry.rs)

const fn r(x: f64, y: f64, width: f64, height: f64) -> PaneRect {
    PaneRect { x, y, width, height }
}

/// 2x2 grid of 100x100 panes: 0 top-left, 1 top-right, 2 bottom-left,
/// 3 bottom-right
const GRID: [PaneRect; 4] =
    [r(0., 0., 100., 100.), r(100., 0., 100., 100.), r(0., 100., 100., 100.), r(100., 100., 100., 100.)];

fn neighbor(cur: &PaneRect, panes: &[PaneRect], dir: PaneDir) -> c_int {
    pane_find_neighbor(cur, panes, dir)
}

fn zone(area: &PaneRect, x: f64, y: f64) -> PaneZone {
    pane_drop_zone(area, x, y)
}

fn grid_stays_in_row_or_column() {
    assert_eq!(neighbor(&GRID[2], &GRID, PaneDir::Right), 3);
    assert_eq!(neighbor(&GRID[0], &GRID, PaneDir::Right), 1);
    assert_eq!(neighbor(&GRID[3], &GRID, PaneDir::Left), 2);
    assert_eq!(neighbor(&GRID[1], &GRID, PaneDir::Down), 3);
    assert_eq!(neighbor(&GRID[2], &GRID, PaneDir::Up), 0);
}

fn grid_edges() {
    assert_eq!(neighbor(&GRID[3], &GRID, PaneDir::Right), -1);
    assert_eq!(neighbor(&GRID[0], &GRID, PaneDir::Up), -1);
    assert_eq!(neighbor(&GRID[0], &GRID, PaneDir::Left), -1);
}

fn prefers_same_row_over_nearer_center() {
    // Top row: narrow left pane, wide right pane; bottom row: wide left
    // pane, narrow right pane. From the bottom left, the top right pane's
    // center is nearer horizontally but the bottom right one is in the row.
    let panes = [r(0., 0., 50., 100.), r(50., 0., 150., 100.), r(0., 100., 150., 100.), r(150., 100., 50., 100.)];
    assert_eq!(neighbor(&panes[2], &panes, PaneDir::Right), 3);
}

fn ignores_other_rows() {
    // Bottom row has a single pane; only the top row has a right pane.
    let panes = [r(0., 0., 100., 100.), r(100., 0., 100., 100.), r(0., 100., 200., 100.), r(0., 200., 100., 100.)];
    assert_eq!(neighbor(&panes[3], &panes, PaneDir::Right), -1);
    // A full-width pane below both top panes is below each of them.
    assert_eq!(neighbor(&panes[1], &panes, PaneDir::Down), 2);
}

fn touching_edges_with_handle() {
    // A 1 px paned handle sits between the panes.
    let panes = [r(0., 0., 100., 100.), r(101., 0., 100., 100.)];
    assert_eq!(neighbor(&panes[0], &panes, PaneDir::Right), 1);
    assert_eq!(neighbor(&panes[1], &panes, PaneDir::Left), 0);
}

fn drop_zone() {
    let area = r(100., 50., 400., 200.);
    assert_eq!(zone(&area, 300., 150.), PaneZone::Center);
    assert_eq!(zone(&area, 110., 150.), PaneZone::Left);
    assert_eq!(zone(&area, 490., 150.), PaneZone::Right);
    assert_eq!(zone(&area, 300., 55.), PaneZone::Top);
    assert_eq!(zone(&area, 300., 245.), PaneZone::Bottom);
    // Near a corner the nearest edge wins (relative to the pane size).
    assert_eq!(zone(&area, 104., 60.), PaneZone::Left);
    assert_eq!(zone(&area, 140., 52.), PaneZone::Top);
    // Just inside the edge band, then just outside it.
    assert_eq!(zone(&area, 199., 150.), PaneZone::Left);
    assert_eq!(zone(&area, 201., 150.), PaneZone::Center);
    let empty = r(0., 0., 0., 0.);
    assert_eq!(zone(&empty, 0., 0.), PaneZone::Center);
}

fn zone_rect() {
    let area = r(100., 50., 400., 200.);
    let rect = |z| pane_zone_rect(&area, z);
    let z = rect(PaneZone::Right);
    assert_eq!(z.x, 300.);
    assert_eq!(z.width, 200.);
    assert_eq!(z.height, 200.);
    let z = rect(PaneZone::Bottom);
    assert_eq!(z.y, 150.);
    assert_eq!(z.height, 100.);
    let z = rect(PaneZone::Left);
    assert_eq!(z.x, 100.);
    assert_eq!(z.width, 200.);
    let z = rect(PaneZone::Center);
    assert_eq!(z.width, 400.);
}
