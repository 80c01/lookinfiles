//! Canvas geometry: snapping, alignment, turned boxes, arrow ends and
//! curves (canvas/canvas_geometry.rs)

#![forbid(unsafe_code)]

use std::f64::consts::PI;
use std::ffi::{c_int, c_uint};

pub const CANVAS_DEFAULT_GRID: c_int = 16;

/// CanvasAlignOp
pub const CANVAS_ALIGN_LEFT: c_int = 0;
pub const CANVAS_ALIGN_CENTER_H: c_int = 1;
pub const CANVAS_ALIGN_RIGHT: c_int = 2;
pub const CANVAS_ALIGN_TOP: c_int = 3;
pub const CANVAS_ALIGN_MIDDLE_V: c_int = 4;
pub const CANVAS_ALIGN_BOTTOM: c_int = 5;
pub const CANVAS_DISTRIBUTE_H: c_int = 6;
pub const CANVAS_DISTRIBUTE_V: c_int = 7;

pub const CANVAS_LINE_PAD: c_int = 16;

/// Distance from a point or segment middle of a selected line that grabs it
pub const CANVAS_LINE_HANDLE: c_int = 8;

/// Segments shorter than this have no middle handle
pub const CANVAS_LINE_MID_MIN: c_int = 4 * CANVAS_LINE_HANDLE;

/// CanvasOutline
pub const CANVAS_OUTLINE_RECT: c_int = 0;
pub const CANVAS_OUTLINE_ELLIPSE: c_int = 1;
pub const CANVAS_OUTLINE_DIAMOND: c_int = 2;

const SNAP_THRESHOLD: c_int = 6;
const CURVE_SAMPLES: c_int = 24; // per segment, for bounds and distances

// CanvasAlignOp
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER_H: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
const ALIGN_TOP: c_int = 3;
const ALIGN_MIDDLE_V: c_int = 4;
const ALIGN_BOTTOM: c_int = 5;
const DISTRIBUTE_H: c_int = 6;
const DISTRIBUTE_V: c_int = 7;

// CanvasOutline
const OUTLINE_ELLIPSE: c_int = 1;
const OUTLINE_DIAMOND: c_int = 2;

/// CanvasRect
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CanvasRect {
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
}

/// The guides a snapped box shows: the edge or centre each axis snapped to
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CanvasGuides {
    pub active_x: bool,
    pub guide_x: c_int,
    pub active_y: bool,
    pub guide_y: c_int,
}

/// MIN() and MAX() of GLib (not f64::min: NaN and -0 as in C)
fn mn(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn mx(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// (gint)lround(v)
fn lround(v: f64) -> c_int {
    v.round() as i64 as c_int
}

pub fn canvas_snap_coord(val: c_int, grid: c_int) -> c_int {
    if grid <= 1 {
        return val;
    }
    let shifted = if val >= 0 { val.wrapping_add(grid / 2) } else { val.wrapping_sub(grid / 2) };
    (shifted / grid).wrapping_mul(grid)
}

/// The best snap of one axis: (distance, position, guide)
struct Snap {
    best: c_int,
    pos: c_int,
    guide: c_int,
}

impl Snap {
    fn offer(&mut self, d: c_int, pos: c_int, guide: c_int) {
        let d = d.wrapping_abs();
        if d < self.best {
            *self = Snap { best: d, pos, guide };
        }
    }

    /// Snap the edges at v (size len) against an edge at o (size olen)
    fn edges(&mut self, v: c_int, len: c_int, o: c_int, olen: c_int) {
        let w = c_int::wrapping_add;
        let s = c_int::wrapping_sub;
        self.offer(s(v, o), o, o);
        self.offer(s(v, w(o, olen)), w(o, olen), w(o, olen));
        let oc = w(o, olen / 2);
        self.offer(s(w(v, len / 2), oc), s(oc, len / 2), oc);
        self.offer(s(w(v, len), o), s(o, len), o);
        self.offer(s(w(v, len), w(o, olen)), s(w(o, olen), len), w(o, olen));
    }
}

/// Snap the box at x, y (w x h) to the edges and centres of others, else to
/// the grid when snap_grid; the guides to show
#[allow(clippy::too_many_arguments)]
pub fn canvas_snap_box(
    x: &mut c_int,
    y: &mut c_int,
    w: c_int,
    h: c_int,
    others: &[CanvasRect],
    snap_grid: bool,
    grid: c_int,
) -> CanvasGuides {
    let mut guides = CanvasGuides::default();
    let mut sx = Snap { best: SNAP_THRESHOLD + 1, pos: *x, guide: 0 };
    let mut sy = Snap { best: SNAP_THRESHOLD + 1, pos: *y, guide: 0 };
    // Smart alignment against other blocks
    for o in others {
        sx.edges(*x, w, o.x, o.w);
        sy.edges(*y, h, o.y, o.h);
    }
    if sx.best <= SNAP_THRESHOLD {
        *x = sx.pos;
        guides.active_x = true;
        guides.guide_x = sx.guide;
    } else if snap_grid && grid > 1 {
        *x = canvas_snap_coord(*x, grid);
    }
    if sy.best <= SNAP_THRESHOLD {
        *y = sy.pos;
        guides.active_y = true;
        guides.guide_y = sy.guide;
    } else if snap_grid && grid > 1 {
        *y = canvas_snap_coord(*y, grid);
    }
    guides
}

/// Spread the rects between the leftmost and rightmost edges (vertical: top
/// and bottom) with equal gaps, keeping their order (ties: input order)
fn distribute(rects: &mut [CanvasRect], vertical: bool, start: c_int, end: c_int) {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by_key(|&i| if vertical { rects[i].y } else { rects[i].x });
    let total = rects.iter().fold(0, |t: c_int, r| t.wrapping_add(if vertical { r.h } else { r.w }));
    let free = end.wrapping_sub(start).wrapping_sub(total);
    let last = (rects.len() - 1) as c_int as i64;
    let mut used: c_int = 0;
    for (k, &i) in order.iter().enumerate() {
        let r = &mut rects[i];
        let pos = start.wrapping_add(used).wrapping_add((free as i64 * k as i64 / last) as c_int);
        if vertical {
            r.y = pos;
            used = used.wrapping_add(r.h);
        } else {
            r.x = pos;
            used = used.wrapping_add(r.w);
        }
    }
}

fn align(rects: &mut [CanvasRect], op: c_int) {
    if rects.len() < 2 {
        return;
    }
    let (mut min_x, mut max_r) = (rects[0].x, rects[0].x.wrapping_add(rects[0].w));
    let (mut min_y, mut max_b) = (rects[0].y, rects[0].y.wrapping_add(rects[0].h));
    for r in &rects[1..] {
        min_x = min_x.min(r.x);
        max_r = max_r.max(r.x.wrapping_add(r.w));
        min_y = min_y.min(r.y);
        max_b = max_b.max(r.y.wrapping_add(r.h));
    }
    match op {
        ALIGN_LEFT => rects.iter_mut().for_each(|r| r.x = min_x),
        ALIGN_CENTER_H => {
            let center = min_x.wrapping_add(max_r) / 2;
            rects.iter_mut().for_each(|r| r.x = center.wrapping_sub(r.w / 2));
        }
        ALIGN_RIGHT => rects.iter_mut().for_each(|r| r.x = max_r.wrapping_sub(r.w)),
        ALIGN_TOP => rects.iter_mut().for_each(|r| r.y = min_y),
        ALIGN_MIDDLE_V => {
            let middle = min_y.wrapping_add(max_b) / 2;
            rects.iter_mut().for_each(|r| r.y = middle.wrapping_sub(r.h / 2));
        }
        ALIGN_BOTTOM => rects.iter_mut().for_each(|r| r.y = max_b.wrapping_sub(r.h)),
        DISTRIBUTE_H => distribute(rects, false, min_x, max_r),
        DISTRIBUTE_V => distribute(rects, true, min_y, max_b),
        _ => {}
    }
}

/// Align (or distribute) the rects by op (CanvasAlignOp)
pub fn canvas_align_boxes(rects: &mut [CanvasRect], op: c_int) {
    align(rects, op);
}

/// Align the rects by op, those of a group (groups[i] > 0) moved as one box
pub fn canvas_align_grouped(rects: &mut [CanvasRect], groups: &[c_int], op: c_int) {
    let count = rects.len().min(groups.len());
    if count < 2 {
        return;
    }
    let (rects, groups) = (&mut rects[..count], &groups[..count]);
    // unit[i]: the box of rects[i] among the boxes aligned
    let mut unit = vec![0usize; rects.len()];
    let mut boxes: Vec<CanvasRect> = Vec::new();
    for i in 0..rects.len() {
        let shared = if groups[i] > 0 { (0..i).find(|&j| groups[j] == groups[i]).map(|j| unit[j]) } else { None };
        let Some(u) = shared else {
            unit[i] = boxes.len();
            boxes.push(rects[i]);
            continue;
        };
        unit[i] = u;
        let (b, r) = (&mut boxes[u], rects[i]);
        let right = b.x.wrapping_add(b.w).max(r.x.wrapping_add(r.w));
        let bottom = b.y.wrapping_add(b.h).max(r.y.wrapping_add(r.h));
        b.x = b.x.min(r.x);
        b.y = b.y.min(r.y);
        b.w = right.wrapping_sub(b.x);
        b.h = bottom.wrapping_sub(b.y);
    }
    if boxes.len() >= 2 {
        let before = boxes.clone();
        align(&mut boxes, op);
        for (r, &u) in rects.iter_mut().zip(&unit) {
            r.x = r.x.wrapping_add(boxes[u].x.wrapping_sub(before[u].x));
            r.y = r.y.wrapping_add(boxes[u].y.wrapping_sub(before[u].y));
        }
    }
}

/// The box dragged from (x0, y0) to (x1, y1), a square when square
pub fn canvas_drag_box(x0: f64, y0: f64, x1: f64, y1: f64, square: bool) -> CanvasRect {
    let (mut dx, mut dy) = (x1 - x0, y1 - y0);
    if square {
        let side = mx(dx.abs(), dy.abs());
        dx = if dx < 0.0 { -side } else { side };
        dy = if dy < 0.0 { -side } else { side };
    }
    CanvasRect { x: lround(mn(x0, x0 + dx)), y: lround(mn(y0, y0 + dy)), w: lround(dx.abs()), h: lround(dy.abs()) }
}

/// (x1, y1) turned around (x0, y0) to the nearest multiple of 45 degrees
pub fn canvas_snap_angle(x0: f64, y0: f64, x1: &mut f64, y1: &mut f64) {
    let (dx, dy) = (*x1 - x0, *y1 - y0);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return;
    }
    let step = PI / 4.0;
    let angle = (dy.atan2(dx) / step).round() * step;
    let (mut c, mut s) = (angle.cos(), angle.sin());
    // Exact zeros: a horizontal line stays exactly horizontal
    if c.abs() < 1e-9 {
        c = 0.0;
    }
    if s.abs() < 1e-9 {
        s = 0.0;
    }
    *x1 = x0 + len * c;
    *y1 = y0 + len * s;
}

pub fn canvas_angle_normalize(a: f64) -> f64 {
    let mut a = a % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    if a >= 360.0 {
        0.0
    } else {
        a
    }
}

fn rotate(cx: f64, cy: f64, angle: f64, x: &mut f64, y: &mut f64) {
    if angle == 0.0 {
        return;
    }
    let r = angle * PI / 180.0;
    let (c, s) = (r.cos(), r.sin());
    let (dx, dy) = (*x - cx, *y - cy);
    *x = cx + dx * c - dy * s;
    *y = cy + dx * s + dy * c;
}

/// (x, y) turned by angle degrees around (cx, cy)
pub fn canvas_rotate_point(cx: f64, cy: f64, angle: f64, x: &mut f64, y: &mut f64) {
    rotate(cx, cy, angle, x, y);
}

/// The bounding box of b turned by angle degrees around its centre
pub fn canvas_rotated_bounds(b: &CanvasRect, angle: f64) -> CanvasRect {
    if canvas_angle_normalize(angle) == 0.0 {
        return *b;
    }
    let (cx, cy) = (b.x as f64 + b.w as f64 / 2.0, b.y as f64 + b.h as f64 / 2.0);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, -f64::MAX, -f64::MAX);
    for k in 0..4 {
        let mut x = b.x.wrapping_add(if k & 1 != 0 { b.w } else { 0 }) as f64;
        let mut y = b.y.wrapping_add(if k & 2 != 0 { b.h } else { 0 }) as f64;
        rotate(cx, cy, angle, &mut x, &mut y);
        x0 = mn(x0, x);
        y0 = mn(y0, y);
        x1 = mx(x1, x);
        y1 = mx(y1, y);
    }
    // Rounding errors (1e-12) do not grow the box by a pixel
    let (x, y) = ((x0 + 1e-6).floor() as c_int, (y0 + 1e-6).floor() as c_int);
    CanvasRect {
        x,
        y,
        w: ((x1 - 1e-6).ceil() as c_int).wrapping_sub(x),
        h: ((y1 - 1e-6).ceil() as c_int).wrapping_sub(y),
    }
}

pub fn canvas_handle_angle(cx: f64, cy: f64, x: f64, y: f64, snap: bool) -> f64 {
    let (dx, dy) = (x - cx, y - cy);
    if dx == 0.0 && dy == 0.0 {
        return 0.0;
    }
    // The handle is straight above the centre at angle 0
    let mut a = dx.atan2(-dy) * 180.0 / PI;
    if snap {
        a = (a / 15.0).round() * 15.0;
    }
    canvas_angle_normalize(a)
}

/// The box b (turned by angle) resized by the handle on side (sx, sy)
/// moved by (dx, dy), at least min, its ratio kept when keep
#[allow(clippy::too_many_arguments)]
pub fn canvas_resize_box(
    b: &CanvasRect,
    angle: f64,
    sx: c_int,
    sy: c_int,
    dx: f64,
    dy: f64,
    min: c_int,
    keep: bool,
) -> CanvasRect {
    let (sx, sy) = (sx.clamp(-1, 1), sy.clamp(-1, 1));
    // The pointer move along the sides of the turned box
    let (mut lx, mut ly) = (dx, dy);
    rotate(0.0, 0.0, -angle, &mut lx, &mut ly);
    let mut w = b.w.wrapping_add(sx.wrapping_mul(lround(lx))).max(min);
    let mut h = b.h.wrapping_add(sy.wrapping_mul(lround(ly))).max(min);
    if keep && b.w > 0 && b.h > 0 {
        // A side handle stretches the other side along
        if sx == 0 {
            w = lround(b.w as f64 * h as f64 / b.h as f64);
        }
        if sy == 0 {
            h = lround(b.h as f64 * w as f64 / b.w as f64);
        }
        canvas_keep_ratio(b.w, b.h, min, &mut w, &mut h);
    }
    // The opposite handle stays put on the page: the new centre from it
    let (cx, cy) = (b.x as f64 + b.w as f64 / 2.0, b.y as f64 + b.h as f64 / 2.0);
    let (mut ax, mut ay) = (cx - sx.wrapping_mul(b.w) as f64 / 2.0, cy - sy.wrapping_mul(b.h) as f64 / 2.0);
    rotate(cx, cy, angle, &mut ax, &mut ay);
    let (mut ox, mut oy) = (sx.wrapping_mul(w) as f64 / 2.0, sy.wrapping_mul(h) as f64 / 2.0);
    rotate(0.0, 0.0, angle, &mut ox, &mut oy);
    CanvasRect { x: lround(ax + ox - w as f64 / 2.0), y: lround(ay + oy - h as f64 / 2.0), w, h }
}

pub fn canvas_map_coord(v: f64, from: f64, from_len: f64, to: f64, to_len: f64) -> f64 {
    if from_len <= 0.0 {
        return to + to_len / 2.0;
    }
    to + (v - from) * to_len / from_len
}

/// Where the line from the centre of b to (tx, ty) leaves its outline
/// (CanvasOutline), gap further; None when (tx, ty) is the centre
pub fn canvas_edge_point(outline: c_int, b: &CanvasRect, tx: f64, ty: f64, gap: f64) -> Option<(f64, f64)> {
    let (hw, hh) = (mx(b.w as f64 / 2.0, 1.0), mx(b.h as f64 / 2.0, 1.0));
    let (cx, cy) = (b.x as f64 + b.w as f64 / 2.0, b.y as f64 + b.h as f64 / 2.0);
    let (dx, dy) = (tx - cx, ty - cy);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        return None;
    }
    // t: the part of (dx, dy) from the centre to the outline
    let t = match outline {
        OUTLINE_ELLIPSE => 1.0 / ((dx / hw) * (dx / hw) + (dy / hh) * (dy / hh)).sqrt(),
        OUTLINE_DIAMOND => 1.0 / (dx.abs() / hw + dy.abs() / hh),
        _ => {
            let tx_ = if dx.abs() > 1e-9 { hw / dx.abs() } else { f64::MAX };
            let ty_ = if dy.abs() > 1e-9 { hh / dy.abs() } else { f64::MAX };
            mn(tx_, ty_)
        }
    };
    Some((cx + dx * t + dx / len * gap, cy + dy * t + dy / len * gap))
}

/// Points of xy (x0, y0, x1, y1...)
fn n_points(xy: &[f64]) -> c_uint {
    (xy.len() / 2) as c_uint
}

/// Point i of xy, i clamped to the n points
fn curve_pt(xy: &[f64], n: c_uint, i: c_int) -> (f64, f64) {
    let last = n as c_int - 1;
    let i = if i > last { last } else { i.max(0) } as usize;
    (xy[2 * i], xy[2 * i + 1])
}

/// The two control points of the curve's segment i (from point i to point
/// i + 1) through the points xy (at least one), x, y, x, y
pub fn canvas_curve_controls(xy: &[f64], i: c_uint) -> [f64; 4] {
    let n = n_points(xy);
    let i = i as c_int;
    let (x0, y0) = curve_pt(xy, n, i - 1);
    let (x1, y1) = curve_pt(xy, n, i);
    let (x2, y2) = curve_pt(xy, n, i + 1);
    let (x3, y3) = curve_pt(xy, n, i + 2);
    if n <= 2 {
        // A straight segment
        return [x1 + (x2 - x1) / 3.0, y1 + (y2 - y1) / 3.0, x1 + 2.0 * (x2 - x1) / 3.0, y1 + 2.0 * (y2 - y1) / 3.0];
    }
    [x1 + (x2 - x0) / 6.0, y1 + (y2 - y0) / 6.0, x2 - (x3 - x1) / 6.0, y2 - (y3 - y1) / 6.0]
}

/// The point at t (0..1) of segment i of the curve through xy (the last
/// point past the end); None without points
pub fn canvas_curve_point(xy: &[f64], i: c_uint, t: f64) -> Option<(f64, f64)> {
    let n = n_points(xy);
    if n == 0 {
        return None;
    }
    if n == 1 || i + 1 >= n {
        return Some(curve_pt(xy, n, i.min(n - 1) as c_int));
    }
    let c = canvas_curve_controls(xy, i);
    let p = &xy[2 * i as usize..2 * i as usize + 4];
    let u = 1.0 - t;
    let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Some((k0 * p[0] + k1 * c[0] + k2 * c[2] + k3 * p[2], k0 * p[1] + k1 * c[1] + k2 * c[3] + k3 * p[3]))
}

/// The sampled points of segment i (t = 1/24 .. 1)
fn samples(xy: &[f64], i: c_uint) -> impl Iterator<Item = (f64, f64)> + '_ {
    (1..=CURVE_SAMPLES).map(move |s| canvas_curve_point(xy, i, s as f64 / CURVE_SAMPLES as f64).unwrap_or((0.0, 0.0)))
}

/// The bounding box of the curve through xy: x0, y0, x1, y1 (zeros without
/// points)
pub fn canvas_curve_bounds(xy: &[f64]) -> (f64, f64, f64, f64) {
    let n = n_points(xy);
    if n == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let (mut ax, mut ay) = (xy[0], xy[1]);
    let (mut bx, mut by) = (ax, ay);
    for i in 0..n - 1 {
        for (x, y) in samples(xy, i) {
            ax = mn(ax, x);
            ay = mn(ay, y);
            bx = mx(bx, x);
            by = mx(by, y);
        }
    }
    (ax, ay, bx, by)
}

/// Distance from (px, py) to the segment (ax, ay) - (bx, by)
fn segment_distance(ax: f64, ay: f64, bx: f64, by: f64, px: f64, py: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { ((px - ax) * dx + (py - ay) * dy) / len2 } else { 0.0 };
    let t = if t > 1.0 {
        1.0
    } else if t < 0.0 {
        0.0
    } else {
        t
    };
    (px - (ax + t * dx)).hypot(py - (ay + t * dy))
}

/// Distance from (px, py) to the curve through xy (f64::MAX without points)
pub fn canvas_curve_distance(xy: &[f64], px: f64, py: f64) -> f64 {
    let n = n_points(xy);
    if n == 0 {
        return f64::MAX;
    }
    let mut best = (px - xy[0]).hypot(py - xy[1]);
    for i in 0..n - 1 {
        let (mut ax, mut ay) = (xy[2 * i as usize], xy[2 * i as usize + 1]);
        for (x, y) in samples(xy, i) {
            best = mn(best, segment_distance(ax, ay, x, y, px, py));
            (ax, ay) = (x, y);
        }
    }
    best
}

/// w x h grown to the ratio of w0 x h0 (each at least min)
pub fn canvas_keep_ratio(w0: c_int, h0: c_int, min: c_int, w: &mut c_int, h: &mut c_int) {
    if w0 <= 0 || h0 <= 0 {
        return;
    }
    let scale = mx(*w as f64 / w0 as f64, *h as f64 / h0 as f64);
    let scale = mx(scale, min as f64 / w0.min(h0) as f64);
    *w = lround(w0 as f64 * scale).max(min);
    *h = lround(h0 as f64 * scale).max(min);
}
