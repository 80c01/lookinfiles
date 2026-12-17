//! treemap_layout: areas proportional to the weights, the area tiled
//! without overlap, squares where they can be.

use crate::support::Suite;
use lookin::core::treemap_layout::{treemap_rect_contains, treemap_squarify, TreemapRect};

pub const SUITE: Suite = Suite {
    name: "treemap_layout",
    display: false,
    cases: &[
        ("single", single),
        ("equal_squares", equal_squares),
        ("tiling", tiling),
        ("squarified", squarified),
        ("empty", empty),
        ("contains", contains),
    ],
    ..Suite::BASE
};

const EPS: f64 = 1e-6;

fn rect(x: f64, y: f64, w: f64, h: f64) -> TreemapRect {
    TreemapRect { x, y, w, h }
}

fn squarify(weights: &[f64], area: TreemapRect) -> Vec<TreemapRect> {
    let mut out: Vec<TreemapRect> = (0..weights.len()).map(|_| rect(-1.0, -1.0, -1.0, -1.0)).collect();
    // SAFETY: n weights, room for n rectangles
    unsafe { treemap_squarify(weights.as_ptr(), weights.len() as u32, area, out.as_mut_ptr()) };
    out
}

fn check_tiling(weights: &[f64], area: TreemapRect) {
    let out = squarify(weights, rect(area.x, area.y, area.w, area.h));
    let total: f64 = weights.iter().map(|&w| if w > 0.0 { w } else { 0.0 }).sum();
    let mut covered = 0.0;
    for (i, r) in out.iter().enumerate() {
        assert!(r.w >= -EPS);
        assert!(r.h >= -EPS);
        assert!(r.x >= area.x - EPS);
        assert!(r.y >= area.y - EPS);
        assert!(r.x + r.w <= area.x + area.w + EPS);
        assert!(r.y + r.h <= area.y + area.h + EPS);
        let want = if weights[i] > 0.0 { weights[i] / total * area.w * area.h } else { 0.0 };
        assert!((r.w * r.h - want).abs() < 1e-3 * area.w * area.h + EPS);
        covered += r.w * r.h;
        for q in &out[i + 1..] {
            let ox = (r.x + r.w).min(q.x + q.w) - r.x.max(q.x);
            let oy = (r.y + r.h).min(q.y + q.h) - r.y.max(q.y);
            assert!(ox <= EPS || oy <= EPS); // no overlap
        }
    }
    assert!((covered - area.w * area.h).abs() < 1e-3 * area.w * area.h);
}

fn single() {
    let out = squarify(&[5.0], rect(10.0, 20.0, 300.0, 100.0));
    assert_eq!(out[0].x, 10.0);
    assert_eq!(out[0].y, 20.0);
    assert_eq!(out[0].w, 300.0);
    assert_eq!(out[0].h, 100.0);
}

/// Four equal weights in a square: four squares
fn equal_squares() {
    let out = squarify(&[1.0, 1.0, 1.0, 1.0], rect(0.0, 0.0, 200.0, 200.0));
    for r in &out {
        assert!((r.w - 100.0).abs() < EPS);
        assert!((r.h - 100.0).abs() < EPS);
    }
}

fn tiling() {
    let a = [6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0]; // the example of the paper
    check_tiling(&a, rect(0.0, 0.0, 600.0, 400.0));
    check_tiling(&a, rect(5.0, 7.0, 90.0, 700.0));
    let b = [1000.0, 1.0, 1.0, 1.0, 0.5];
    check_tiling(&b, rect(0.0, 0.0, 640.0, 480.0));
    let c: Vec<f64> = (0..50).map(|i| (50 - i) as f64).collect();
    check_tiling(&c, rect(0.0, 0.0, 1000.0, 300.0));
}

/// The paper's example in 6x4: the two largest side by side on the left
fn squarified() {
    let out = squarify(&[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0], rect(0.0, 0.0, 6.0, 4.0));
    assert!((out[0].w - 3.0).abs() < EPS);
    assert!((out[0].h - 2.0).abs() < EPS);
    assert!((out[1].y - 2.0).abs() < EPS);
    for r in &out {
        let ratio = (r.w / r.h).max(r.h / r.w);
        assert!(ratio < 3.0);
    }
}

fn empty() {
    let w = [3.0, 0.0, 1.0];
    let out = squarify(&w, rect(0.0, 0.0, 40.0, 10.0));
    assert_eq!(out[1].w * out[1].h, 0.0);
    assert!((out[0].w * out[0].h - 300.0).abs() < EPS);
    assert!((out[2].w * out[2].h - 100.0).abs() < EPS);
    let out = squarify(&w, rect(0.0, 0.0, 0.0, 10.0));
    for r in &out {
        assert_eq!(r.w * r.h, 0.0);
    }
    let out = squarify(&[0.0, 0.0], rect(0.0, 0.0, 10.0, 10.0));
    assert_eq!(out[0].w, 0.0);
}

fn contains() {
    let r = rect(10.0, 10.0, 5.0, 5.0);
    // SAFETY: a valid rectangle or NULL
    unsafe {
        assert!(treemap_rect_contains(&r, 10.0, 10.0) != 0);
        assert!(treemap_rect_contains(&r, 14.9, 14.9) != 0);
        assert!(treemap_rect_contains(&r, 15.0, 12.0) == 0);
        assert!(treemap_rect_contains(&r, 9.9, 12.0) == 0);
        assert!(treemap_rect_contains(std::ptr::null(), 0.0, 0.0) == 0);
    }
}
