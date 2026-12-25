//! Neighbouring panes and drop zones (widgets/pane_geometry.rs)

#![forbid(unsafe_code)]

use std::ffi::c_int;

/// A direction from a pane
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneDir {
    Right,
    Left,
    Up,
    Down,
}

/// Where a dragged tab is dropped in a pane
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaneZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// A pane's rectangle
#[derive(Clone, Copy, PartialEq)]
pub struct PaneRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// PANE_ZONE_EDGE_FRACTION
const EDGE_FRACTION: f64 = 0.25;
/// Tolerance for edges that touch (paned handles, rounding)
const EDGE_EPSILON: f64 = 2.0;

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    a1.min(b1) - a0.max(b0)
}

/// The index in cands of the nearest pane in direction dir (PANE_DIR_*)
/// from cur, -1 when none
pub fn pane_find_neighbor(cur: &PaneRect, cands: &[PaneRect], dir: PaneDir) -> c_int {
    let horizontal = dir == PaneDir::Right || dir == PaneDir::Left;
    let cur_cx = cur.x + cur.width / 2.0;
    let cur_cy = cur.y + cur.height / 2.0;
    let mut best: c_int = -1;
    let (mut best_gap, mut best_offset) = (0.0f64, 0.0f64);
    for (i, c) in cands.iter().enumerate() {
        if c == cur {
            continue;
        }
        let gap = match dir {
            PaneDir::Right => c.x - (cur.x + cur.width),
            PaneDir::Left => cur.x - (c.x + c.width),
            PaneDir::Down => c.y - (cur.y + cur.height),
            _ => cur.y - (c.y + c.height),
        };
        if gap < -EDGE_EPSILON {
            continue;
        }
        let gap = if gap > 0.0 { gap } else { 0.0 }; // MAX(gap, 0.0)
        let (ov, offset) = if horizontal {
            (overlap(cur.y, cur.y + cur.height, c.y, c.y + c.height), ((c.y + c.height / 2.0) - cur_cy).abs())
        } else {
            (overlap(cur.x, cur.x + cur.width, c.x, c.x + c.width), ((c.x + c.width / 2.0) - cur_cx).abs())
        };
        if ov <= EDGE_EPSILON {
            continue;
        }
        let better = if best < 0 {
            true
        } else if (gap - best_gap).abs() > EDGE_EPSILON {
            gap < best_gap
        } else {
            offset < best_offset
        };
        if better {
            best = i as c_int;
            best_gap = gap;
            best_offset = offset;
        }
    }
    best
}

/// The drop zone (PANE_ZONE_*) of the point (x, y) in area
pub fn pane_drop_zone(a: &PaneRect, x: f64, y: f64) -> PaneZone {
    if a.width <= 0.0 || a.height <= 0.0 {
        return PaneZone::Center;
    }
    let fx = (x - a.x) / a.width;
    let fy = (y - a.y) / a.height;
    let mut zone = PaneZone::Center;
    let mut nearest = EDGE_FRACTION;
    for (z, dist) in
        [(PaneZone::Left, fx), (PaneZone::Right, 1.0 - fx), (PaneZone::Top, fy), (PaneZone::Bottom, 1.0 - fy)]
    {
        if dist < nearest {
            nearest = dist;
            zone = z;
        }
    }
    zone
}

/// The part of area a drop in zone covers
pub fn pane_zone_rect(area: &PaneRect, zone: PaneZone) -> PaneRect {
    let a = *area;
    let mut r = a;
    match zone {
        PaneZone::Left => r.width = a.width / 2.0,
        PaneZone::Right => {
            r.width = a.width / 2.0;
            r.x = a.x + r.width;
        }
        PaneZone::Top => r.height = a.height / 2.0,
        PaneZone::Bottom => {
            r.height = a.height / 2.0;
            r.y = a.y + r.height;
        }
        _ => {}
    }
    r
}
