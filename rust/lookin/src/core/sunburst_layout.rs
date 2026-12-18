//! Geometry of a sunburst (core/sunburst_layout.rs)

#![forbid(unsafe_code)]

use crate::cmacros::{max, min};
use std::f64::consts::PI;
use std::ffi::c_int;

/// The centre, the hole and the rings of a sunburst
#[derive(Clone, Copy)]
pub struct SunburstFrame {
    pub cx: f64,
    pub cy: f64,
    pub hole: f64,
    pub ring: f64,
    pub rings: u32,
}

/// The frame of rings rings in a width x height area
pub fn sunburst_frame(width: f64, height: f64, rings: u32, margin: f64) -> SunburstFrame {
    let rings = max(rings, 1);
    let radius = max(min(width, height) / 2.0 - margin, 1.0);
    // The hole takes as much as one ring and a half
    let ring = radius / (rings as f64 + 1.5);
    SunburstFrame { cx: width / 2.0, cy: height / 2.0, hole: radius - ring * rings as f64, ring, rings }
}

/// The start angles of arcs proportional to weights from a0 to a1, and
/// the end of the last one: weights.len() + 1 angles
pub fn sunburst_split(weights: &[f64], a0: f64, a1: f64) -> Vec<f64> {
    let n = weights.len();
    let mut starts = vec![0.0; n + 1];
    let total: f64 = weights.iter().map(|&w| if w > 0.0 { w } else { 0.0 }).sum();
    let mut a = a0;
    starts[0] = a0;
    for (i, &w) in weights.iter().enumerate() {
        if total > 0.0 && w > 0.0 {
            a += (a1 - a0) * w / total;
        }
        starts[i + 1] = if i + 1 == n && total > 0.0 { a1 } else { a };
    }
    starts
}

/// The ring (-1 in the hole) and the angle (0 at the top, clockwise) of
/// the point (x, y); None outside the rings
pub fn sunburst_locate(f: &SunburstFrame, x: f64, y: f64) -> Option<(c_int, f64)> {
    let (dx, dy) = (x - f.cx, y - f.cy);
    let r = (dx * dx + dy * dy).sqrt();
    let mut a = dx.atan2(-dy); // 0 at the top, clockwise
    if a < 0.0 {
        a += 2.0 * PI;
    }
    if r < f.hole {
        return Some((-1, a));
    }
    let k = ((r - f.hole) / f.ring) as c_int;
    if k >= f.rings as c_int {
        return None;
    }
    Some((k, a))
}

/// The inner and outer radii of a ring
pub fn sunburst_ring_radii(f: &SunburstFrame, ring: u32) -> (f64, f64) {
    (f.hole + f.ring * ring as f64, f.hole + f.ring * (ring as f64 + 1.0))
}
