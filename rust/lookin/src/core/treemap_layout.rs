//! Layout of a treemap, "squarified" (src/core/treemap_layout.h)

use crate::cmacros::{max, min};
use crate::glib::Gboolean;

/// TreemapRect
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct TreemapRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Worst aspect ratio of areas laid in a row along side
fn worst_ratio(areas: &[f64], side: f64) -> f64 {
    let (mut sum, mut hi, mut lo) = (0.0, 0.0, f64::MAX);
    for &a in areas {
        sum += a;
        hi = max(hi, a);
        lo = min(lo, a);
    }
    if sum <= 0.0 || lo <= 0.0 || side <= 0.0 {
        return f64::MAX;
    }
    let (s2, sum2) = (side * side, sum * sum);
    max(s2 * hi / sum2, sum2 / (s2 * lo))
}

/// out[i] gets the rectangle of weights[i]
pub fn squarify(weights: &[f64], area: TreemapRect, out: &mut [TreemapRect]) {
    let mut total = 0.0;
    for (o, &w) in out.iter_mut().zip(weights) {
        *o = TreemapRect { x: area.x, y: area.y, w: 0.0, h: 0.0 };
        if w > 0.0 {
            total += w;
        }
    }
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return;
    }
    // The weights as areas, the empty ones left out
    let scale = area.w * area.h / total;
    let (areas, index): (Vec<f64>, Vec<usize>) =
        weights.iter().enumerate().filter(|(_, &w)| w > 0.0).map(|(i, &w)| (w * scale, i)).unzip();
    let m = areas.len();
    let mut r = area;
    let mut i = 0;
    while i < m {
        // A row along the shorter side grows while its worst ratio improves
        let side = min(r.w, r.h);
        let mut end = i + 1;
        while end < m && worst_ratio(&areas[i..end + 1], side) <= worst_ratio(&areas[i..end], side) {
            end += 1;
        }
        let mut sum: f64 = areas[i..end].iter().sum();
        if end == m {
            sum = r.w * r.h; // the last row takes what is left (rounding)
        }
        if r.w >= r.h {
            // A column on the left
            let cw = if r.h > 0.0 { sum / r.h } else { 0.0 };
            let mut y = r.y;
            for k in i..end {
                let h = if k + 1 == end { r.y + r.h - y } else if cw > 0.0 { areas[k] / cw } else { 0.0 };
                out[index[k]] = TreemapRect { x: r.x, y, w: cw, h };
                y += h;
            }
            r.x += cw;
            r.w -= cw;
        } else {
            // A row on the top
            let rh = if r.w > 0.0 { sum / r.w } else { 0.0 };
            let mut x = r.x;
            for k in i..end {
                let w = if k + 1 == end { r.x + r.w - x } else if rh > 0.0 { areas[k] / rh } else { 0.0 };
                out[index[k]] = TreemapRect { x, y: r.y, w, h: rh };
                x += w;
            }
            r.y += rh;
            r.h -= rh;
        }
        i = end;
    }
}

/// # Safety
/// `weights` holds `n` values and `out` room for `n` rectangles (or out is NULL).
#[no_mangle]
pub unsafe extern "C" fn treemap_squarify(weights: *const f64, n: u32, area: TreemapRect, out: *mut TreemapRect) {
    if n == 0 || out.is_null() {
        return;
    }
    let n = n as usize;
    squarify(std::slice::from_raw_parts(weights, n), area, std::slice::from_raw_parts_mut(out, n));
}

/// # Safety
/// `r` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn treemap_rect_contains(r: *const TreemapRect, x: f64, y: f64) -> Gboolean {
    match r.as_ref() {
        Some(r) => (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) as Gboolean,
        None => 0,
    }
}
