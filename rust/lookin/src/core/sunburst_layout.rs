//! Geometry of a sunburst (src/core/sunburst_layout.h)

use crate::cmacros::{max, min};
use crate::glib::{Gboolean, FALSE, TRUE};
use std::f64::consts::PI;
use std::ffi::c_int;

/// SunburstFrame
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SunburstFrame {
    pub cx: f64,
    pub cy: f64,
    pub hole: f64,
    pub ring: f64,
    pub rings: u32,
}

#[no_mangle]
pub extern "C" fn sunburst_frame(width: f64, height: f64, rings: u32, margin: f64) -> SunburstFrame {
    let rings = max(rings, 1);
    let radius = max(min(width, height) / 2.0 - margin, 1.0);
    // The hole takes as much as one ring and a half
    let ring = radius / (rings as f64 + 1.5);
    SunburstFrame { cx: width / 2.0, cy: height / 2.0, hole: radius - ring * rings as f64, ring, rings }
}

/// # Safety
/// `weights` holds `n` values, `starts` room for `n + 1`.
#[no_mangle]
pub unsafe extern "C" fn sunburst_split(weights: *const f64, n: u32, a0: f64, a1: f64, starts: *mut f64) {
    let n = n as usize;
    let weights = if n == 0 { &[][..] } else { std::slice::from_raw_parts(weights, n) };
    let starts = std::slice::from_raw_parts_mut(starts, n + 1);
    let total: f64 = weights.iter().map(|&w| if w > 0.0 { w } else { 0.0 }).sum();
    let mut a = a0;
    starts[0] = a0;
    for (i, &w) in weights.iter().enumerate() {
        if total > 0.0 && w > 0.0 {
            a += (a1 - a0) * w / total;
        }
        starts[i + 1] = if i + 1 == n && total > 0.0 { a1 } else { a };
    }
}

/// # Safety
/// `f` is valid; `ring` and `angle` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sunburst_locate(f: *const SunburstFrame, x: f64, y: f64, ring: *mut c_int, angle: *mut f64) -> Gboolean {
    let f = &*f;
    let (dx, dy) = (x - f.cx, y - f.cy);
    let r = (dx * dx + dy * dy).sqrt();
    let mut a = dx.atan2(-dy); // 0 at the top, clockwise
    if a < 0.0 {
        a += 2.0 * PI;
    }
    if !angle.is_null() {
        *angle = a;
    }
    if r < f.hole {
        if !ring.is_null() {
            *ring = -1;
        }
        return TRUE;
    }
    let k = ((r - f.hole) / f.ring) as c_int;
    if k >= f.rings as c_int {
        return FALSE;
    }
    if !ring.is_null() {
        *ring = k;
    }
    TRUE
}

/// # Safety
/// `f` is valid; `inner` and `outer` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sunburst_ring_radii(f: *const SunburstFrame, ring: u32, inner: *mut f64, outer: *mut f64) {
    let f = &*f;
    if !inner.is_null() {
        *inner = f.hole + f.ring * ring as f64;
    }
    if !outer.is_null() {
        *outer = f.hole + f.ring * (ring as f64 + 1.0);
    }
}
