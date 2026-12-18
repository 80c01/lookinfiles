//! canvas_geometry: grid snap and object alignment.

use crate::support::Suite;
use lookin::canvas::canvas_geometry::*;
use lookin::canvas::canvas_page_private::*;
use std::ffi::c_int;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "canvas_geometry",
    display: false,
    cases: &[
        ("snap_coord", snap_coord),
        ("snap_box", snap_box),
        ("align_boxes", align_boxes),
        ("align_grouped", align_grouped),
        ("drag_box", drag_box),
        ("keep_ratio", keep_ratio),
        ("resize_box", resize_box),
        ("snap_angle", snap_angle),
        ("map_coord", map_coord),
        ("edge_point", edge_point),
        ("curve", curve),
        ("rotation", rotation),
    ],
    ..Suite::BASE
};

/// CanvasGuides (src/canvas/canvas_geometry.h): its fields are private in
/// the Rust
#[repr(C)]
#[derive(Default)]
#[allow(dead_code)] // guide_x and guide_y: the layout of the C
struct Guides {
    active_x: c_int,
    guide_x: c_int,
    active_y: c_int,
    guide_y: c_int,
}

fn r(x: i32, y: i32, w: i32, h: i32) -> CanvasRect {
    CanvasRect { x, y, w, h }
}

fn approx(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

fn snap_coord() {
    assert_eq!(canvas_snap_coord(0, 16), 0);
    assert_eq!(canvas_snap_coord(7, 16), 0);
    assert_eq!(canvas_snap_coord(8, 16), 16);
    assert_eq!(canvas_snap_coord(15, 16), 16);
    assert_eq!(canvas_snap_coord(16, 16), 16);
    assert_eq!(canvas_snap_coord(25, 16), 32);
    // Disabled grid
    assert_eq!(canvas_snap_coord(25, 0), 25);
    assert_eq!(canvas_snap_coord(25, 1), 25);
}

fn snap(x: &mut i32, y: &mut i32, w: i32, h: i32, targets: &[CanvasRect], grid_on: bool, grid: i32, g: &mut Guides) {
    // SAFETY: valid locations, an array of targets.len() rects
    unsafe {
        canvas_snap_box(x, y, w, h, targets.as_ptr(), targets.len() as u32, grid_on.into(), grid, (g as *mut Guides).cast())
    };
}

fn snap_box() {
    let targets = [r(100, 100, 50, 50), r(300, 200, 100, 100)];
    let (mut x, mut y) = (102, 10);
    let mut guides = Guides::default();

    // Near target 0's left edge (100)
    snap(&mut x, &mut y, 50, 50, &targets, false, 0, &mut guides);
    assert_eq!(x, 100);
    assert_ne!(guides.active_x, 0);

    // Grid snap fallback when no guide
    x = 17;
    y = 33;
    snap(&mut x, &mut y, 50, 50, &targets, true, 16, &mut guides);
    assert_eq!(x, 16);
    assert_eq!(y, 32);
    assert_eq!(guides.active_x, 0);
    assert_eq!(guides.active_y, 0);
}

fn align(boxes: &mut [CanvasRect], op: c_int) {
    // SAFETY: an array of boxes.len() rects
    unsafe { canvas_align_boxes(boxes.as_mut_ptr(), boxes.len() as u32, op) };
}

fn align_boxes() {
    let mut boxes = [r(10, 20, 100, 50), r(60, 80, 80, 40), r(30, 150, 50, 30)];

    // Left align: min x is 10
    align(&mut boxes, CANVAS_ALIGN_LEFT);
    assert_eq!(boxes[0].x, 10);
    assert_eq!(boxes[1].x, 10);
    assert_eq!(boxes[2].x, 10);

    // Top align: min y is 20
    align(&mut boxes, CANVAS_ALIGN_TOP);
    assert_eq!(boxes[0].y, 20);
    assert_eq!(boxes[1].y, 20);
    assert_eq!(boxes[2].y, 20);

    // Reset positions for distribute
    boxes[0].x = 0;
    boxes[0].w = 20;
    boxes[1].x = 100;
    boxes[1].w = 20;
    boxes[2].x = 40;
    boxes[2].w = 20;
    // Sorted by x: box 0 (0..20), box 2 (40..60), box 1 (100..120).
    // Total span = 120 - 0 = 120. Total width = 60. Remaining space = 60.
    // Between 3 boxes, 2 gaps of 30.
    // Box 0 at 0, box 2 at 50, box 1 at 100: each box keeps its slot in
    // the array, so the caller maps the positions back to the right items.
    align(&mut boxes, CANVAS_DISTRIBUTE_H);
    assert_eq!(boxes[0].x, 0);
    assert_eq!(boxes[1].x, 100);
    assert_eq!(boxes[2].x, 50);
}

fn grouped(boxes: &mut [CanvasRect], groups: &[c_int], op: c_int) {
    assert_eq!(boxes.len(), groups.len());
    // SAFETY: arrays of boxes.len() items
    unsafe { canvas_align_grouped(boxes.as_mut_ptr(), groups.as_ptr(), boxes.len() as u32, op) };
}

fn align_grouped() {
    // Blocks 0 and 2 grouped (box 10..90 x 0..60), block 1 on its own
    let mut boxes = [r(10, 0, 30, 20), r(200, 100, 40, 40), r(50, 40, 40, 20)];
    grouped(&mut boxes, &[1, 0, 1], CANVAS_ALIGN_RIGHT);
    // The group's right edge goes to 240: both its blocks move by 150
    assert_eq!(boxes[0].x, 160);
    assert_eq!(boxes[2].x, 200);
    assert_eq!(boxes[1].x, 200);
    assert_eq!(boxes[0].y, 0);
    assert_eq!(boxes[2].y, 40);

    // One group alone: nothing moves
    let mut one = [r(10, 0, 30, 20), r(50, 40, 40, 20)];
    grouped(&mut one, &[3, 3], CANVAS_ALIGN_LEFT);
    assert_eq!(one[0].x, 10);
    assert_eq!(one[1].x, 50);
}

fn drag(x0: f64, y0: f64, x1: f64, y1: f64, square: bool) -> CanvasRect {
    let mut out = CanvasRect::default();
    // SAFETY: a writable rect
    unsafe { canvas_drag_box(x0, y0, x1, y1, square.into(), &mut out) };
    out
}

fn drag_box() {
    let b = drag(100.0, 100.0, 40.0, 160.0, false);
    assert_eq!((b.x, b.y, b.w, b.h), (40, 100, 60, 60));
    // Square: the shorter side grows, towards the drag
    let b = drag(100.0, 100.0, 70.0, 180.0, true);
    assert_eq!(b.x, 20);
    assert_eq!(b.y, 100);
    assert_eq!(b.w, 80);
    assert_eq!(b.h, 80);
}

fn snap_ang(x0: f64, y0: f64, x: &mut f64, y: &mut f64) {
    // SAFETY: valid locations
    unsafe { canvas_snap_angle(x0, y0, x, y) };
}

fn snap_angle() {
    let (mut x, mut y) = (100.0, 7.0);
    snap_ang(0.0, 0.0, &mut x, &mut y);
    approx(y, 0.0, 1e-9);
    approx(x, (100.0f64 * 100.0 + 49.0).sqrt(), 1e-9);
    x = -50.0;
    y = -45.0;
    snap_ang(0.0, 0.0, &mut x, &mut y);
    approx(x, y, 1e-9);
    assert!(x < 0.0);
    // No length: unchanged
    x = 3.0;
    y = 4.0;
    snap_ang(3.0, 4.0, &mut x, &mut y);
    assert_eq!(x, 3.0);
    assert_eq!(y, 4.0);
}

fn map_coord() {
    assert_eq!(canvas_map_coord(15.0, 10.0, 10.0, 100.0, 40.0), 120.0);
    assert_eq!(canvas_map_coord(5.0, 5.0, 0.0, 100.0, 40.0), 120.0);
}

fn edge(o: c_int, b: &CanvasRect, tx: f64, ty: f64, gap: f64, x: &mut f64, y: &mut f64) -> bool {
    // SAFETY: a rect, valid locations
    unsafe { canvas_edge_point(o, b, tx, ty, gap, x, y) != 0 }
}

fn edge_point() {
    let b = r(0, 0, 100, 50);
    let (mut x, mut y) = (0.0, 0.0);
    // Right: the middle of the right side, for every outline, gap away
    for o in CANVAS_OUTLINE_RECT..=CANVAS_OUTLINE_DIAMOND {
        assert!(edge(o, &b, 300.0, 25.0, 4.0, &mut x, &mut y));
        approx(x, 104.0, 1e-6);
        approx(y, 25.0, 1e-6);
    }
    // Rectangle: towards the bottom-right corner, the corner
    assert!(edge(CANVAS_OUTLINE_RECT, &b, 150.0, 75.0, 0.0, &mut x, &mut y));
    approx(x, 100.0, 1e-6);
    approx(y, 50.0, 1e-6);
    // Diamond: towards the same corner, half-way along the side
    assert!(edge(CANVAS_OUTLINE_DIAMOND, &b, 150.0, 75.0, 0.0, &mut x, &mut y));
    approx(x, 75.0, 1e-6);
    approx(y, 37.5, 1e-6);
    // Ellipse: on the curve
    assert!(edge(CANVAS_OUTLINE_ELLIPSE, &b, 150.0, 75.0, 0.0, &mut x, &mut y));
    let (ex, ey) = ((x - 50.0) / 50.0, (y - 25.0) / 25.0);
    approx(ex * ex + ey * ey, 1.0, 1e-6);
    // Above: the top side
    assert!(edge(CANVAS_OUTLINE_RECT, &b, 50.0, -100.0, 0.0, &mut x, &mut y));
    approx(x, 50.0, 1e-6);
    approx(y, 0.0, 1e-6);
    // The centre itself: no direction
    x = -1.0;
    y = -1.0;
    assert!(!edge(CANVAS_OUTLINE_RECT, &b, 50.0, 25.0, 4.0, &mut x, &mut y));
    assert_eq!(x, -1.0);
}

fn curve_point(xy: &[f64], i: u32, t: f64) -> (f64, f64) {
    let (mut x, mut y) = (0.0, 0.0);
    // SAFETY: xy holds xy.len() / 2 points
    unsafe { canvas_curve_point(xy.as_ptr(), (xy.len() / 2) as u32, i, t, &mut x, &mut y) };
    (x, y)
}

fn curve_distance(xy: &[f64], px: f64, py: f64) -> f64 {
    // SAFETY: xy holds xy.len() / 2 points
    unsafe { canvas_curve_distance(xy.as_ptr(), (xy.len() / 2) as u32, px, py) }
}

fn curve() {
    // Two points: a straight segment
    let line = [0.0, 0.0, 100.0, 0.0];
    let (x, y) = curve_point(&line, 0, 0.5);
    approx(x, 50.0, 1e-9);
    approx(y, 0.0, 1e-9);
    approx(curve_distance(&line, 30.0, 10.0), 10.0, 1e-6);
    approx(curve_distance(&line, -3.0, -4.0), 5.0, 1e-6);

    // Three points: the curve goes through each of them
    let bend = [0.0, 0.0, 50.0, 50.0, 100.0, 0.0];
    let (x, y) = curve_point(&bend, 0, 1.0);
    approx(x, 50.0, 1e-9);
    approx(y, 50.0, 1e-9);
    let (x, _) = curve_point(&bend, 1, 1.0);
    approx(x, 100.0, 1e-9);
    approx(curve_distance(&bend, 50.0, 50.0), 0.0, 1e-6);

    // The bounds hold the points; a sharp bend goes a little past them
    let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, 0.0, 0.0);
    // SAFETY: 3 points, valid locations
    unsafe { canvas_curve_bounds(bend.as_ptr(), 3, &mut x0, &mut y0, &mut x1, &mut y1) };
    assert!(x0 <= 0.0);
    assert!(x1 >= 100.0);
    approx(y0, 0.0, 1e-9);
    assert!(y1 >= 50.0);
    assert!(y1 < 60.0);
    // SAFETY: no points
    assert_eq!(unsafe { canvas_curve_distance(null(), 0, 0.0, 0.0) }, f64::MAX);
}

fn rotate(cx: f64, cy: f64, a: f64, x: &mut f64, y: &mut f64) {
    // SAFETY: valid locations
    unsafe { canvas_rotate_point(cx, cy, a, x, y) };
}

fn resize(b: &CanvasRect, a: f64, sx: i32, sy: i32, dx: f64, dy: f64, min: i32, keep: bool) -> CanvasRect {
    let mut out = CanvasRect::default();
    // SAFETY: a rect, a writable rect
    unsafe { canvas_resize_box(b, a, sx, sy, dx, dy, min, keep.into(), &mut out) };
    out
}

fn rotation() {
    approx(canvas_angle_normalize(-90.0), 270.0, 1e-9);
    approx(canvas_angle_normalize(720.0), 0.0, 1e-9);
    // Clockwise on the page: right of the centre goes below it
    let (mut x, mut y) = (10.0, 0.0);
    rotate(0.0, 0.0, 90.0, &mut x, &mut y);
    approx(x, 0.0, 1e-9);
    approx(y, 10.0, 1e-9);

    let b = r(0, 0, 100, 40);
    let mut out = CanvasRect::default();
    // SAFETY: rects
    unsafe { canvas_rotated_bounds(&b, 90.0, &mut out) };
    assert_eq!(out.x, 30);
    assert_eq!(out.y, -30);
    assert_eq!(out.w, 40);
    assert_eq!(out.h, 100);
    // SAFETY: rects
    unsafe { canvas_rotated_bounds(&b, 0.0, &mut out) };
    assert_eq!(out.w, 100);

    // The handle above, to the right, below; Shift snaps to 15 degrees
    approx(canvas_handle_angle(0.0, 0.0, 0.0, -10.0, 0), 0.0, 1e-9);
    approx(canvas_handle_angle(0.0, 0.0, 10.0, 0.0, 0), 90.0, 1e-9);
    approx(canvas_handle_angle(0.0, 0.0, 0.0, 10.0, 0), 180.0, 1e-9);
    approx(canvas_handle_angle(0.0, 0.0, -10.0, -10.0, 1), 315.0, 1e-9);
    approx(canvas_handle_angle(0.0, 0.0, 10.0, -9.0, 1), 45.0, 1e-9);

    // Resized at 90 degrees by the bottom-right handle: the turned
    // top-left corner stays put
    let rr = resize(&b, 90.0, 1, 1, 0.0, 0.0, 1, false);
    assert_eq!(rr.x, 0);
    assert_eq!(rr.y, 0);
    let (mut mx, mut my) = (40.0, 0.0);
    rotate(0.0, 0.0, 90.0, &mut mx, &mut my);
    let rr = resize(&b, 90.0, 1, 1, mx, my, 1, false);
    assert_eq!(rr.w, 140);
    assert_eq!(rr.h, 40);
    let (mut px, mut py, mut qx, mut qy) = (0.0, 0.0, rr.x as f64, rr.y as f64);
    rotate(50.0, 20.0, 90.0, &mut px, &mut py);
    rotate((rr.x + 70) as f64, (rr.y + 20) as f64, 90.0, &mut qx, &mut qy);
    approx(px, qx, 0.5);
    approx(py, qy, 0.5);
}

fn resize_box() {
    let b = r(10, 10, 100, 40);
    // The top-left handle: the bottom-right corner stays
    let rr = resize(&b, 0.0, -1, -1, -20.0, -10.0, 16, false);
    assert_eq!((rr.x, rr.y, rr.w, rr.h), (-10, 0, 120, 50));
    // The left side: the height does not follow the pointer
    let rr = resize(&b, 0.0, -1, 0, 30.0, 99.0, 16, false);
    assert_eq!((rr.x, rr.y, rr.w, rr.h), (40, 10, 70, 40));
    // Past the right side: the minimum, against the right side
    let rr = resize(&b, 0.0, -1, 0, 200.0, 0.0, 16, false);
    assert_eq!(rr.x, 94);
    assert_eq!(rr.w, 16);
    // The right side with Shift: the height grows around the middle
    let rr = resize(&b, 0.0, 1, 0, 100.0, 0.0, 16, true);
    assert_eq!((rr.x, rr.y, rr.w, rr.h), (10, -10, 200, 80));
    // The bottom-right corner, no move: the same box
    let rr = resize(&b, 0.0, 1, 1, 0.0, 0.0, 16, false);
    assert_eq!((rr.x, rr.y, rr.w, rr.h), (10, 10, 100, 40));
}

fn ratio(w0: i32, h0: i32, min: i32, w: &mut i32, h: &mut i32) {
    // SAFETY: valid locations
    unsafe { canvas_keep_ratio(w0, h0, min, w, h) };
}

fn keep_ratio() {
    let (mut w, mut h) = (300, 120);
    ratio(200, 100, 10, &mut w, &mut h);
    assert_eq!(w, 300);
    assert_eq!(h, 150);
    w = 210;
    h = 400;
    ratio(200, 100, 10, &mut w, &mut h);
    assert_eq!(w, 800);
    assert_eq!(h, 400);
    // Shrunk under the minimum: the shorter side stops at it
    w = 10;
    h = 10;
    ratio(200, 100, 20, &mut w, &mut h);
    assert_eq!(w, 40);
    assert_eq!(h, 20);
}
