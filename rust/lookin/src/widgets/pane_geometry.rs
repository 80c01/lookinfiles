//! Neighbouring panes and drop zones (widgets/pane_geometry.rs)

#![forbid(unsafe_code)]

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

impl PaneRect {
    /// The index in cands of the nearest pane in direction dir (PANE_DIR_*)
    /// from cur, -1 when none
    pub fn find_neighbor(&self, cands: &[PaneRect], dir: PaneDir) -> i32 {
        let horizontal = dir == PaneDir::Right || dir == PaneDir::Left;
        let cur_cx = self.x + self.width / 2.0;
        let cur_cy = self.y + self.height / 2.0;
        let mut best: i32 = -1;
        let (mut best_gap, mut best_offset) = (0.0f64, 0.0f64);
        for (i, c) in cands.iter().enumerate() {
            if c == self {
                continue;
            }
            let gap = match dir {
                PaneDir::Right => c.x - (self.x + self.width),
                PaneDir::Left => self.x - (c.x + c.width),
                PaneDir::Down => c.y - (self.y + self.height),
                _ => self.y - (c.y + c.height),
            };
            if gap < -EDGE_EPSILON {
                continue;
            }
            let gap = if gap > 0.0 { gap } else { 0.0 }; // MAX(gap, 0.0)
            let (ov, offset) = if horizontal {
                (overlap(self.y, self.y + self.height, c.y, c.y + c.height), ((c.y + c.height / 2.0) - cur_cy).abs())
            } else {
                (overlap(self.x, self.x + self.width, c.x, c.x + c.width), ((c.x + c.width / 2.0) - cur_cx).abs())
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
                best = i as i32;
                best_gap = gap;
                best_offset = offset;
            }
        }
        best
    }

    /// The drop zone (PANE_ZONE_*) of the point (x, y) in area
    pub fn drop_zone(&self, x: f64, y: f64) -> PaneZone {
        if self.width <= 0.0 || self.height <= 0.0 {
            return PaneZone::Center;
        }
        let fx = (x - self.x) / self.width;
        let fy = (y - self.y) / self.height;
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
    pub fn zone_rect(&self, zone: PaneZone) -> PaneRect {
        let a = *self;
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
}
