//! Canvas geometry: snapping, alignment, turned boxes, arrow ends and
//! curves (src/canvas/canvas_geometry.h)

use crate::glib::Gboolean;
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

/// CanvasGuides
#[repr(C)]
pub struct CanvasGuides {
    active_x: Gboolean,
    guide_x: c_int,
    active_y: Gboolean,
    guide_y: c_int,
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

pub extern "C" fn canvas_snap_coord(val: c_int, grid: c_int) -> c_int {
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

/// # Safety
/// `x`, `y` and `guides` are NULL or locations; `others` holds count rects.
pub unsafe extern "C" fn canvas_snap_box(x: *mut c_int, y: *mut c_int, w: c_int, h: c_int, others: *const CanvasRect, count: c_uint, snap_grid: Gboolean, grid: c_int, guides: *mut CanvasGuides) {
    let guides = guides.as_mut();
    let guides = guides.map(|g| {
        *g = CanvasGuides { active_x: 0, guide_x: 0, active_y: 0, guide_y: 0 };
        g
    });
    if x.is_null() || y.is_null() {
        return;
    }
    let mut sx = Snap { best: SNAP_THRESHOLD + 1, pos: *x, guide: 0 };
    let mut sy = Snap { best: SNAP_THRESHOLD + 1, pos: *y, guide: 0 };
    // Smart alignment against other blocks
    let others = if count == 0 { &[][..] } else { std::slice::from_raw_parts(others, count as usize) };
    for o in others {
        sx.edges(*x, w, o.x, o.w);
        sy.edges(*y, h, o.y, o.h);
    }
    let mut guides = guides;
    if sx.best <= SNAP_THRESHOLD {
        *x = sx.pos;
        if let Some(g) = guides.as_deref_mut() {
            g.active_x = 1;
            g.guide_x = sx.guide;
        }
    } else if snap_grid != 0 && grid > 1 {
        *x = canvas_snap_coord(*x, grid);
    }
    if sy.best <= SNAP_THRESHOLD {
        *y = sy.pos;
        if let Some(g) = guides {
            g.active_y = 1;
            g.guide_y = sy.guide;
        }
    } else if snap_grid != 0 && grid > 1 {
        *y = canvas_snap_coord(*y, grid);
    }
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

/// # Safety
/// `rects` is NULL or holds count rects.
pub unsafe extern "C" fn canvas_align_boxes(rects: *mut CanvasRect, count: c_uint, op: c_int) {
    if rects.is_null() || count < 2 {
        return;
    }
    align(std::slice::from_raw_parts_mut(rects, count as usize), op);
}

/// # Safety
/// `rects` and `groups` are NULL or hold count items.
pub unsafe extern "C" fn canvas_align_grouped(rects: *mut CanvasRect, groups: *const c_int, count: c_uint, op: c_int) {
    if rects.is_null() || groups.is_null() || count < 2 {
        return;
    }
    let rects = std::slice::from_raw_parts_mut(rects, count as usize);
    let groups = std::slice::from_raw_parts(groups, count as usize);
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

/// # Safety
/// `out` is NULL or a CanvasRect.
pub unsafe extern "C" fn canvas_drag_box(x0: f64, y0: f64, x1: f64, y1: f64, square: Gboolean, out: *mut CanvasRect) {
    let Some(out) = out.as_mut() else { return };
    let (mut dx, mut dy) = (x1 - x0, y1 - y0);
    if square != 0 {
        let side = mx(dx.abs(), dy.abs());
        dx = if dx < 0.0 { -side } else { side };
        dy = if dy < 0.0 { -side } else { side };
    }
    *out = CanvasRect { x: lround(mn(x0, x0 + dx)), y: lround(mn(y0, y0 + dy)), w: lround(dx.abs()), h: lround(dy.abs()) };
}

/// # Safety
/// `x1` and `y1` are NULL or locations.
pub unsafe extern "C" fn canvas_snap_angle(x0: f64, y0: f64, x1: *mut f64, y1: *mut f64) {
    if x1.is_null() || y1.is_null() {
        return;
    }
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

pub extern "C" fn canvas_angle_normalize(a: f64) -> f64 {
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

/// # Safety
/// `x` and `y` are NULL or locations.
pub unsafe extern "C" fn canvas_rotate_point(cx: f64, cy: f64, angle: f64, x: *mut f64, y: *mut f64) {
    if let (Some(x), Some(y)) = (x.as_mut(), y.as_mut()) {
        rotate(cx, cy, angle, x, y);
    }
}

/// # Safety
/// `box_` and `out` are NULL or CanvasRects.
pub unsafe extern "C" fn canvas_rotated_bounds(box_: *const CanvasRect, angle: f64, out: *mut CanvasRect) {
    let (Some(b), Some(out)) = (box_.as_ref(), out.as_mut()) else { return };
    if canvas_angle_normalize(angle) == 0.0 {
        *out = *b;
        return;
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
    out.x = (x0 + 1e-6).floor() as c_int;
    out.y = (y0 + 1e-6).floor() as c_int;
    out.w = ((x1 - 1e-6).ceil() as c_int).wrapping_sub(out.x);
    out.h = ((y1 - 1e-6).ceil() as c_int).wrapping_sub(out.y);
}

pub extern "C" fn canvas_handle_angle(cx: f64, cy: f64, x: f64, y: f64, snap: Gboolean) -> f64 {
    let (dx, dy) = (x - cx, y - cy);
    if dx == 0.0 && dy == 0.0 {
        return 0.0;
    }
    // The handle is straight above the centre at angle 0
    let mut a = dx.atan2(-dy) * 180.0 / PI;
    if snap != 0 {
        a = (a / 15.0).round() * 15.0;
    }
    canvas_angle_normalize(a)
}

/// # Safety
/// `box_` and `out` are NULL or CanvasRects.
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn canvas_resize_box(box_: *const CanvasRect, angle: f64, sx: c_int, sy: c_int, dx: f64, dy: f64, min: c_int, keep: Gboolean, out: *mut CanvasRect) {
    let (Some(b), Some(out)) = (box_.as_ref(), out.as_mut()) else { return };
    let (sx, sy) = (sx.clamp(-1, 1), sy.clamp(-1, 1));
    // The pointer move along the sides of the turned box
    let (mut lx, mut ly) = (dx, dy);
    rotate(0.0, 0.0, -angle, &mut lx, &mut ly);
    let mut w = b.w.wrapping_add(sx.wrapping_mul(lround(lx))).max(min);
    let mut h = b.h.wrapping_add(sy.wrapping_mul(lround(ly))).max(min);
    if keep != 0 && b.w > 0 && b.h > 0 {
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
    *out = CanvasRect { x: lround(ax + ox - w as f64 / 2.0), y: lround(ay + oy - h as f64 / 2.0), w, h };
}

pub extern "C" fn canvas_map_coord(v: f64, from: f64, from_len: f64, to: f64, to_len: f64) -> f64 {
    if from_len <= 0.0 {
        return to + to_len / 2.0;
    }
    to + (v - from) * to_len / from_len
}

/// # Safety
/// `box_` is a CanvasRect; `x` and `y` are locations.
pub unsafe extern "C" fn canvas_edge_point(outline: c_int, box_: *const CanvasRect, tx: f64, ty: f64, gap: f64, x: *mut f64, y: *mut f64) -> Gboolean {
    let b = &*box_;
    let (hw, hh) = (mx(b.w as f64 / 2.0, 1.0), mx(b.h as f64 / 2.0, 1.0));
    let (cx, cy) = (b.x as f64 + b.w as f64 / 2.0, b.y as f64 + b.h as f64 / 2.0);
    let (dx, dy) = (tx - cx, ty - cy);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-9 {
        return 0;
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
    *x = cx + dx * t + dx / len * gap;
    *y = cy + dy * t + dy / len * gap;
    1
}

/// Point i of xy, i clamped to the n points
unsafe fn curve_pt(xy: *const f64, n: c_uint, i: c_int) -> (f64, f64) {
    let last = n as c_int - 1;
    let i = if i > last { last } else { i.max(0) };
    (*xy.offset(2 * i as isize), *xy.offset(2 * i as isize + 1))
}

/// # Safety
/// `xy` holds 2n doubles (n > 0); `c` 4 doubles.
pub unsafe extern "C" fn canvas_curve_controls(xy: *const f64, n: c_uint, i: c_uint, c: *mut f64) {
    let i = i as c_int;
    let (x0, y0) = curve_pt(xy, n, i - 1);
    let (x1, y1) = curve_pt(xy, n, i);
    let (x2, y2) = curve_pt(xy, n, i + 1);
    let (x3, y3) = curve_pt(xy, n, i + 2);
    let c = std::slice::from_raw_parts_mut(c, 4);
    if n <= 2 {
        // A straight segment
        c[0] = x1 + (x2 - x1) / 3.0;
        c[1] = y1 + (y2 - y1) / 3.0;
        c[2] = x1 + 2.0 * (x2 - x1) / 3.0;
        c[3] = y1 + 2.0 * (y2 - y1) / 3.0;
        return;
    }
    c[0] = x1 + (x2 - x0) / 6.0;
    c[1] = y1 + (y2 - y0) / 6.0;
    c[2] = x2 - (x3 - x1) / 6.0;
    c[3] = y2 - (y3 - y1) / 6.0;
}

/// # Safety
/// `xy` holds 2n doubles; `x` and `y` are locations.
pub unsafe extern "C" fn canvas_curve_point(xy: *const f64, n: c_uint, i: c_uint, t: f64, x: *mut f64, y: *mut f64) {
    if n == 0 {
        return;
    }
    if n == 1 || i + 1 >= n {
        (*x, *y) = curve_pt(xy, n, i.min(n - 1) as c_int);
        return;
    }
    let mut c = [0.0; 4];
    canvas_curve_controls(xy, n, i, c.as_mut_ptr());
    let p = std::slice::from_raw_parts(xy.add(2 * i as usize), 4);
    let u = 1.0 - t;
    let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    *x = k0 * p[0] + k1 * c[0] + k2 * c[2] + k3 * p[2];
    *y = k0 * p[1] + k1 * c[1] + k2 * c[3] + k3 * p[3];
}

/// The sampled points of segment i (t = 1/24 .. 1)
unsafe fn samples(xy: *const f64, n: c_uint, i: c_uint) -> impl Iterator<Item = (f64, f64)> {
    (1..=CURVE_SAMPLES).map(move |s| {
        let (mut x, mut y) = (0.0, 0.0);
        canvas_curve_point(xy, n, i, s as f64 / CURVE_SAMPLES as f64, &mut x, &mut y);
        (x, y)
    })
}

/// # Safety
/// `xy` holds 2n doubles; the four others are locations.
pub unsafe extern "C" fn canvas_curve_bounds(xy: *const f64, n: c_uint, x0: *mut f64, y0: *mut f64, x1: *mut f64, y1: *mut f64) {
    if n == 0 {
        (*x0, *y0, *x1, *y1) = (0.0, 0.0, 0.0, 0.0);
        return;
    }
    let (mut ax, mut ay) = (*xy, *xy.add(1));
    let (mut bx, mut by) = (ax, ay);
    for i in 0..n - 1 {
        for (x, y) in samples(xy, n, i) {
            ax = mn(ax, x);
            ay = mn(ay, y);
            bx = mx(bx, x);
            by = mx(by, y);
        }
    }
    (*x0, *y0, *x1, *y1) = (ax, ay, bx, by);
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

/// # Safety
/// `xy` holds 2n doubles.
pub unsafe extern "C" fn canvas_curve_distance(xy: *const f64, n: c_uint, px: f64, py: f64) -> f64 {
    if n == 0 {
        return f64::MAX;
    }
    let mut best = (px - *xy).hypot(py - *xy.add(1));
    for i in 0..n - 1 {
        let (mut ax, mut ay) = (*xy.add(2 * i as usize), *xy.add(2 * i as usize + 1));
        for (x, y) in samples(xy, n, i) {
            best = mn(best, segment_distance(ax, ay, x, y, px, py));
            (ax, ay) = (x, y);
        }
    }
    best
}

/// # Safety
/// `w` and `h` are NULL or locations.
pub unsafe extern "C" fn canvas_keep_ratio(w0: c_int, h0: c_int, min: c_int, w: *mut c_int, h: *mut c_int) {
    let (Some(w), Some(h)) = (w.as_mut(), h.as_mut()) else { return };
    if w0 <= 0 || h0 <= 0 {
        return;
    }
    let scale = mx(*w as f64 / w0 as f64, *h as f64 / h0 as f64);
    let scale = mx(scale, min as f64 / w0.min(h0) as f64);
    *w = lround(w0 as f64 * scale).max(min);
    *h = lround(h0 as f64 * scale).max(min);
}
