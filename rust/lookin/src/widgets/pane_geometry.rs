//! Neighbouring panes and drop zones (src/widgets/pane_geometry.h)

use std::ffi::c_int;

/// PaneDirection
pub const PANE_DIR_RIGHT: c_int = 0;
pub const PANE_DIR_LEFT: c_int = 1;
pub const PANE_DIR_UP: c_int = 2;
pub const PANE_DIR_DOWN: c_int = 3;

/// PaneZone
pub const PANE_ZONE_CENTER: c_int = 0;
pub const PANE_ZONE_LEFT: c_int = 1;
pub const PANE_ZONE_RIGHT: c_int = 2;
pub const PANE_ZONE_TOP: c_int = 3;
pub const PANE_ZONE_BOTTOM: c_int = 4;

/// PaneRect
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct PaneRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// PaneDirection
const DIR_RIGHT: c_int = 0;
const DIR_LEFT: c_int = 1;
const DIR_DOWN: c_int = 3;

/// PaneZone
const ZONE_CENTER: c_int = 0;
const ZONE_LEFT: c_int = 1;
const ZONE_RIGHT: c_int = 2;
const ZONE_TOP: c_int = 3;
const ZONE_BOTTOM: c_int = 4;

/// PANE_ZONE_EDGE_FRACTION
const EDGE_FRACTION: f64 = 0.25;
/// Tolerance for edges that touch (paned handles, rounding)
const EDGE_EPSILON: f64 = 2.0;

fn overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    a1.min(b1) - a0.max(b0)
}

/// # Safety
/// `cur` is NULL or valid; `cands` is NULL or holds `n_cands` rectangles.
pub unsafe extern "C" fn pane_find_neighbor(cur: *const PaneRect, cands: *const PaneRect, n_cands: u32, dir: c_int) -> c_int {
    if cur.is_null() || cands.is_null() {
        return -1;
    }
    let cur = &*cur;
    let cands = std::slice::from_raw_parts(cands, n_cands as usize);
    let horizontal = dir == DIR_RIGHT || dir == DIR_LEFT;
    let cur_cx = cur.x + cur.width / 2.0;
    let cur_cy = cur.y + cur.height / 2.0;
    let mut best: c_int = -1;
    let (mut best_gap, mut best_offset) = (0.0f64, 0.0f64);
    for (i, c) in cands.iter().enumerate() {
        if c == cur {
            continue;
        }
        let gap = match dir {
            DIR_RIGHT => c.x - (cur.x + cur.width),
            DIR_LEFT => cur.x - (c.x + c.width),
            DIR_DOWN => c.y - (cur.y + cur.height),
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

/// # Safety
/// `area` is NULL or valid.
pub unsafe extern "C" fn pane_drop_zone(area: *const PaneRect, x: f64, y: f64) -> c_int {
    if area.is_null() || (*area).width <= 0.0 || (*area).height <= 0.0 {
        return ZONE_CENTER;
    }
    let a = &*area;
    let fx = (x - a.x) / a.width;
    let fy = (y - a.y) / a.height;
    let mut zone = ZONE_CENTER;
    let mut nearest = EDGE_FRACTION;
    for (z, dist) in [(ZONE_LEFT, fx), (ZONE_RIGHT, 1.0 - fx), (ZONE_TOP, fy), (ZONE_BOTTOM, 1.0 - fy)] {
        if dist < nearest {
            nearest = dist;
            zone = z;
        }
    }
    zone
}

/// # Safety
/// `area` is valid (the C function dereferences it unchecked too).
pub unsafe extern "C" fn pane_zone_rect(area: *const PaneRect, zone: c_int) -> PaneRect {
    let a = *area;
    let mut r = a;
    match zone {
        ZONE_LEFT => r.width = a.width / 2.0,
        ZONE_RIGHT => {
            r.width = a.width / 2.0;
            r.x = a.x + r.width;
        }
        ZONE_TOP => r.height = a.height / 2.0,
        ZONE_BOTTOM => {
            r.height = a.height / 2.0;
            r.y = a.y + r.height;
        }
        _ => {}
    }
    r
}
