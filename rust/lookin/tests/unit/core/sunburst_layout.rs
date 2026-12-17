//! sunburst_layout: the frame, the arcs proportional to the weights, a point
//! found in its ring and angle.

use crate::support::Suite;
use lookin::core::sunburst_layout::{sunburst_frame, sunburst_locate, sunburst_ring_radii, sunburst_split, SunburstFrame};
use std::f64::consts::PI;

pub const SUITE: Suite = Suite {
    name: "sunburst_layout",
    display: false,
    cases: &[("frame", frame), ("split", split), ("locate", locate)],
    ..Suite::BASE
};

const EPS: f64 = 1e-9;

fn split_into(w: &[f64], a0: f64, a1: f64, s: &mut [f64]) {
    assert!(s.len() > w.len());
    // SAFETY: w holds n values, s room for n + 1
    unsafe { sunburst_split(w.as_ptr(), w.len() as u32, a0, a1, s.as_mut_ptr()) };
}

/// sunburst_locate(): Some((ring, angle)) when inside
fn locate_at(f: &SunburstFrame, x: f64, y: f64) -> Option<(i32, f64)> {
    let (mut ring, mut a) = (0, 0.0);
    // SAFETY: valid pointers
    (unsafe { sunburst_locate(f, x, y, &mut ring, &mut a) } != 0).then_some((ring, a))
}

fn frame() {
    let f = sunburst_frame(400.0, 300.0, 4, 10.0);
    assert_eq!(f.cx, 200.0);
    assert_eq!(f.cy, 150.0);
    assert_eq!(f.rings, 4);
    // hole + rings = the radius (140)
    assert!((f.hole + 4.0 * f.ring - 140.0).abs() < EPS);
    assert!(f.hole > f.ring);
    let (mut inner, mut outer) = (0.0, 0.0);
    // SAFETY: valid pointers
    unsafe { sunburst_ring_radii(&f, 0, &mut inner, &mut outer) };
    assert!((inner - f.hole).abs() < EPS);
    assert!((outer - inner - f.ring).abs() < EPS);
}

fn split() {
    let w = [1.0, 0.0, 3.0, -2.0];
    let mut s = [0.0; 5];
    split_into(&w, 0.0, 2.0 * PI, &mut s);
    assert_eq!(s[0], 0.0);
    assert!((s[1] - PI / 2.0).abs() < EPS);
    assert_eq!(s[2], s[1]); // 0: nothing
    assert!((s[3] - 2.0 * PI).abs() < EPS);
    assert_eq!(s[4], 2.0 * PI);
    let z = [0.0, 0.0];
    split_into(&z, 1.0, 2.0, &mut s);
    assert_eq!(s[2], 1.0); // no weight: empty arcs
}

fn locate() {
    let f = sunburst_frame(200.0, 200.0, 2, 0.0); // radius 100, ring 100/3.5
    let (ring, _) = locate_at(&f, 100.0, 100.0).unwrap();
    assert_eq!(ring, -1);
    let (ring, a) = locate_at(&f, 100.0, 100.0 - f.hole - 1.0).unwrap(); // above the centre
    assert_eq!(ring, 0);
    assert!(a.abs() < 1e-6);
    let (ring, a) = locate_at(&f, 100.0 + f.hole + f.ring + 1.0, 100.0).unwrap(); // right
    assert_eq!(ring, 1);
    assert!((a - PI / 2.0).abs() < 1e-6);
    let (_, a) = locate_at(&f, 100.0 - f.hole - 1.0, 100.0).unwrap(); // left
    assert!((a - 3.0 * PI / 2.0).abs() < 1e-6);
    assert!(locate_at(&f, 199.9, 199.9).is_none()); // a corner, outside
}
