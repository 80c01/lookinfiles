//! A Canvas shape block drawn with cairo (canvas/canvas_rough_draw.rs):
//! hand-drawn sketch or clean style; lines, arrows and pencil strokes
//! through their points; the handles of a selected line or arrow.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::CanvasPoint;
use crate::canvas::canvas_geometry::{
    canvas_curve_bounds, canvas_curve_controls, canvas_curve_point, canvas_map_coord,
};
use crate::theme::palette::{
    palette_lookup, palette_rgb, PAL_ACCENT, PAL_BG_VIEW, PAL_ERROR, PAL_FG, PAL_FG_SUBTLE, PAL_FOCUS_RING,
    PAL_SUCCESS, PAL_WARNING,
};
use gtk4::cairo;
use std::f64::consts::PI;
use std::ffi::c_int;

const BLOCK_SHAPE: c_int = 2;
const SHAPE_RECT: c_int = 0;
const SHAPE_ROUND_RECT: c_int = 1;
const SHAPE_ELLIPSE: c_int = 2;
const SHAPE_DIAMOND: c_int = 3;
const SHAPE_LINE: c_int = 4;
const SHAPE_ARROW: c_int = 5;
const SHAPE_FREEHAND: c_int = 6;
const FILL_SOLID: c_int = 1;
const FILL_SKETCH: c_int = 2;
use crate::canvas::canvas_geometry::{CANVAS_LINE_MID_MIN, CANVAS_LINE_PAD};

/// What a shape block draws: its kind (CanvasBlockKind: nothing but for a
/// shape), its shape and style, and its points
pub struct RoughShape<'a> {
    pub kind: c_int,
    pub shape_type: c_int,
    pub stroke_color: &'a [u8], // a role name (empty: the foreground)
    pub fill_style: c_int,
    pub stroke_width: c_int,
    pub rough: bool,
    pub points: &'a [CanvasPoint],
}

/// Resolve color string (e.g. "accent", "danger", "muted", "fg") to RGB
fn resolve_color(name: &[u8]) -> (f64, f64, f64) {
    let mut role = PAL_FG as c_int;
    if !name.is_empty() {
        let key = name.strip_prefix(b"@").unwrap_or(name);
        if let Some(r) = palette_lookup(key) {
            role = r as c_int;
        } else {
            role = match key {
                b"accent" => PAL_ACCENT,
                b"danger" | b"error" => PAL_ERROR,
                b"warning" => PAL_WARNING,
                b"success" => PAL_SUCCESS,
                b"muted" => PAL_FG_SUBTLE,
                _ => PAL_FG,
            } as c_int;
        }
    }
    rgb(role)
}

fn rgb(role: c_int) -> (f64, f64, f64) {
    palette_rgb(role)
}

/// Pseudo-random jitter based on coordinates
fn jitter(seed: f64, amount: f64) -> f64 {
    let mut val = (seed * 12.9898 + 78.233).sin() * 43758.5453;
    val -= val.floor();
    (val - 0.5) * 2.0 * amount
}

fn draw_rough_line(cr: &cairo::Context, x1: f64, y1: f64, x2: f64, y2: f64, amount: f64) {
    let mx = (x1 + x2) / 2.0 + jitter(x1 + y1, amount);
    let my = (y1 + y2) / 2.0 + jitter(x2 + y2, amount);
    cr.move_to(x1, y1);
    cr.curve_to((x1 + mx) / 2.0, (y1 + my) / 2.0, (mx + x2) / 2.0, (my + y2) / 2.0, x2, y2);

    // Second subtle overlapping pass
    let ox1 = x1 + jitter(y1, amount * 0.7);
    let oy1 = y1 + jitter(x1, amount * 0.7);
    let ox2 = x2 + jitter(y2, amount * 0.7);
    let oy2 = y2 + jitter(x2, amount * 0.7);
    cr.move_to(ox1, oy1);
    cr.curve_to(
        mx + jitter(my, amount * 0.5),
        my + jitter(mx, amount * 0.5),
        (ox1 + ox2) / 2.0,
        (oy1 + oy2) / 2.0,
        ox2,
        oy2,
    );
}

fn ellipse_path(cr: &cairo::Context, cx: f64, cy: f64, sx: f64, sy: f64, a0: f64, a1: f64) {
    let _ = cr.save();
    cr.translate(cx, cy);
    cr.scale(sx, sy);
    cr.arc(0.0, 0.0, 1.0, a0, a1);
    let _ = cr.restore();
}

fn build_shape_path(cr: &cairo::Context, shape: c_int, x: f64, y: f64, w: f64, h: f64) {
    match shape {
        SHAPE_RECT | SHAPE_ROUND_RECT => cr.rectangle(x, y, w, h),
        SHAPE_ELLIPSE => ellipse_path(cr, x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0, 0.0, 2.0 * PI),
        SHAPE_DIAMOND => {
            cr.move_to(x + w / 2.0, y);
            cr.line_to(x + w, y + h / 2.0);
            cr.line_to(x + w / 2.0, y + h);
            cr.line_to(x, y + h / 2.0);
            cr.close_path();
        }
        _ => {}
    }
}

fn draw_sketch_fill(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    let _ = cr.save();
    cr.clip();
    let step = 8.0;
    let max_dim = (w + h) * 1.5;
    let mut d = -max_dim;
    while d <= max_dim {
        cr.move_to(x + d, y);
        cr.line_to(x + d + h, y + h);
        d += step;
    }
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Points of a line, arrow or pencil stroke, placed in the block: their
/// bounding box (for a line or an arrow, the box of the curve through
/// them) fills it, CANVAS_LINE_PAD from its sides
struct PointMap<'a> {
    pts: &'a [CanvasPoint],
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64, // bounding box of the points
    width: f64,
    height: f64, // block
}

fn point_map_init(points: &[CanvasPoint], curve: bool, width: c_int, height: c_int) -> Option<PointMap<'_>> {
    if points.len() < 2 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1);
    if curve {
        (x0, y0, x1, y1) = canvas_curve_bounds(&points.iter().flat_map(|p| [p.x, p.y]).collect::<Vec<f64>>());
    } else {
        x0 = points[0].x;
        x1 = x0;
        y0 = points[0].y;
        y1 = y0;
        for p in &points[1..] {
            x0 = if x0 < p.x { x0 } else { p.x };
            y0 = if y0 < p.y { y0 } else { p.y };
            x1 = if x1 > p.x { x1 } else { p.x };
            y1 = if y1 > p.y { y1 } else { p.y };
        }
    }
    Some(PointMap { pts: points, bx: x0, by: y0, bw: x1 - x0, bh: y1 - y0, width: width as f64, height: height as f64 })
}

fn max0(v: f64) -> f64 {
    if v > 0.0 {
        v
    } else {
        0.0
    }
}

fn point_map_get(m: &PointMap, i: usize) -> (f64, f64) {
    let p = &m.pts[i];
    let pad = CANVAS_LINE_PAD as f64;
    (
        canvas_map_coord(p.x, m.bx, m.bw, pad, max0(m.width - 2.0 * pad)),
        canvas_map_coord(p.y, m.by, m.bh, pad, max0(m.height - 2.0 * pad)),
    )
}

/// The points placed in the block, x0, y0, x1, y1...
fn point_map_all(m: &PointMap) -> Vec<f64> {
    let mut xy = Vec::with_capacity(2 * m.pts.len());
    for i in 0..m.pts.len() {
        let (x, y) = point_map_get(m, i);
        xy.push(x);
        xy.push(y);
    }
    xy
}

fn draw_arrow_head(cr: &cairo::Context, fx: f64, fy: f64, tx: f64, ty: f64, stroke_w: f64, rough: bool, j_amt: f64) {
    let angle = (ty - fy).atan2(tx - fx);
    let hl = stroke_w * 6.0;
    let head_len = if hl > 24.0 {
        24.0
    } else if hl < 10.0 {
        10.0
    } else {
        hl
    };
    let a1 = angle + PI * 0.85;
    let a2 = angle - PI * 0.85;
    if rough {
        draw_rough_line(cr, tx, ty, tx + head_len * a1.cos(), ty + head_len * a1.sin(), j_amt);
        draw_rough_line(cr, tx, ty, tx + head_len * a2.cos(), ty + head_len * a2.sin(), j_amt);
    } else {
        cr.move_to(tx, ty);
        cr.line_to(tx + head_len * a1.cos(), ty + head_len * a1.sin());
        cr.move_to(tx, ty);
        cr.line_to(tx + head_len * a2.cos(), ty + head_len * a2.sin());
    }
}

/// The curve through the points xy, from its first point
fn curve_path(cr: &cairo::Context, xy: &[f64], n: u32, dx: f64, dy: f64) {
    cr.move_to(xy[0] + dx, xy[1] + dy);
    for i in 0..n.saturating_sub(1) {
        let c = canvas_curve_controls(&xy[..2 * n as usize], i);
        let i = i as usize;
        cr.curve_to(c[0] + dx, c[1] + dy, c[2] + dx, c[3] + dy, xy[2 * i + 2] + dx, xy[2 * i + 3] + dy);
    }
}

/// Line or arrow through its points: a straight segment for two, a smooth
/// curve for more; the arrowhead follows the end of the curve
fn draw_point_line(cr: &cairo::Context, m: &PointMap, arrow: bool, stroke_w: f64, rough: bool, j_amt: f64) {
    let n = m.pts.len();
    let xy = point_map_all(m);
    let x1 = xy[2 * n - 2];
    let y1 = xy[2 * n - 1];
    if n == 2 && rough {
        draw_rough_line(cr, xy[0], xy[1], x1, y1, j_amt);
    } else {
        curve_path(cr, &xy, n as u32, 0.0, 0.0);
        if rough {
            curve_path(cr, &xy, n as u32, jitter(xy[0], j_amt * 0.7), jitter(xy[1], j_amt * 0.7));
        }
    }
    if arrow {
        // Aimed along the last control (the point before when they meet)
        let c = canvas_curve_controls(&xy, n as u32 - 2);
        let (mut fx, mut fy) = (c[2], c[3]);
        if (x1 - fx).hypot(y1 - fy) < 1e-6 {
            fx = xy[2 * n - 4];
            fy = xy[2 * n - 3];
        }
        draw_arrow_head(cr, fx, fy, x1, y1, stroke_w, rough, j_amt);
    }
    let _ = cr.stroke();
}

/// Pencil stroke, smoothed: quadratic curves through the middles of its
/// segments
fn draw_point_stroke(cr: &cairo::Context, m: &PointMap) {
    let (mut px, mut py) = point_map_get(m, 0);
    cr.move_to(px, py);
    let (mut cx, mut cy) = (px, py);
    for i in 1..m.pts.len() {
        let (x, y) = point_map_get(m, i);
        let mx = (px + x) / 2.0;
        let my = (py + y) / 2.0;
        cr.curve_to(
            cx + 2.0 / 3.0 * (px - cx),
            cy + 2.0 / 3.0 * (py - cy),
            mx + 2.0 / 3.0 * (px - mx),
            my + 2.0 / 3.0 * (py - my),
            mx,
            my,
        );
        cx = mx;
        cy = my;
        px = x;
        py = y;
    }
    cr.line_to(px, py);
    let _ = cr.stroke();
}

/// Render a Canvas shape block with Cairo (hand-drawn sketch or clean style)
pub fn canvas_rough_draw_shape(cr: &cairo::Context, b: &RoughShape, width: c_int, height: c_int) {
    if b.kind != BLOCK_SHAPE {
        return;
    }
    let pad = 6.0;
    let x = pad;
    let y = pad;
    let w = width as f64 - 2.0 * pad;
    let h = height as f64 - 2.0 * pad;
    if w <= 2.0 || h <= 2.0 {
        return;
    }
    let (r, g, bl) = resolve_color(b.stroke_color);
    let stroke_w = if b.stroke_width > 0 { b.stroke_width as f64 } else { 2.0 };
    let rough = b.rough;
    let j_amt = if rough { 1.8 } else { 0.0 };
    let shape = b.shape_type;

    // Lines, arrows and pencil strokes drawn on the page follow their points
    if shape == SHAPE_LINE || shape == SHAPE_ARROW || shape == SHAPE_FREEHAND {
        if let Some(map) = point_map_init(b.points, shape != SHAPE_FREEHAND, width, height) {
            cr.set_source_rgba(r, g, bl, 0.95);
            cr.set_line_width(stroke_w);
            cr.set_line_cap(cairo::LineCap::Round);
            cr.set_line_join(cairo::LineJoin::Round);
            if shape == SHAPE_FREEHAND {
                draw_point_stroke(cr, &map);
            } else {
                draw_point_line(cr, &map, shape == SHAPE_ARROW, stroke_w, rough, j_amt);
            }
            return;
        }
    }

    // Fill
    if b.fill_style == FILL_SOLID {
        build_shape_path(cr, shape, x, y, w, h);
        cr.set_source_rgba(r, g, bl, 0.20);
        let _ = cr.fill();
    } else if b.fill_style == FILL_SKETCH {
        build_shape_path(cr, shape, x, y, w, h);
        cr.set_source_rgba(r, g, bl, 0.45);
        draw_sketch_fill(cr, x, y, w, h);
    }

    // Stroke
    cr.set_source_rgba(r, g, bl, 0.95);
    cr.set_line_width(stroke_w);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);

    match shape {
        SHAPE_RECT | SHAPE_ROUND_RECT => {
            if rough {
                draw_rough_line(cr, x, y, x + w, y, j_amt);
                draw_rough_line(cr, x + w, y, x + w, y + h, j_amt);
                draw_rough_line(cr, x + w, y + h, x, y + h, j_amt);
                draw_rough_line(cr, x, y + h, x, y, j_amt);
            } else {
                cr.rectangle(x, y, w, h);
            }
            let _ = cr.stroke();
        }
        SHAPE_ELLIPSE => {
            if rough {
                ellipse_path(
                    cr,
                    x + w / 2.0,
                    y + h / 2.0,
                    (w / 2.0) + jitter(x, j_amt),
                    (h / 2.0) + jitter(y, j_amt),
                    0.0,
                    2.0 * PI,
                );
                ellipse_path(
                    cr,
                    x + w / 2.0 + jitter(y, j_amt * 0.5),
                    y + h / 2.0 + jitter(x, j_amt * 0.5),
                    (w / 2.0) - jitter(y, j_amt * 0.6),
                    (h / 2.0) - jitter(x, j_amt * 0.6),
                    0.1,
                    2.0 * PI + 0.2,
                );
            } else {
                ellipse_path(cr, x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0, 0.0, 2.0 * PI);
            }
            let _ = cr.stroke();
        }
        SHAPE_DIAMOND => {
            if rough {
                draw_rough_line(cr, x + w / 2.0, y, x + w, y + h / 2.0, j_amt);
                draw_rough_line(cr, x + w, y + h / 2.0, x + w / 2.0, y + h, j_amt);
                draw_rough_line(cr, x + w / 2.0, y + h, x, y + h / 2.0, j_amt);
                draw_rough_line(cr, x, y + h / 2.0, x + w / 2.0, y, j_amt);
            } else {
                cr.move_to(x + w / 2.0, y);
                cr.line_to(x + w, y + h / 2.0);
                cr.line_to(x + w / 2.0, y + h);
                cr.line_to(x, y + h / 2.0);
                cr.close_path();
            }
            let _ = cr.stroke();
        }
        SHAPE_LINE => {
            if rough {
                draw_rough_line(cr, x, y, x + w, y + h, j_amt);
            } else {
                cr.move_to(x, y);
                cr.line_to(x + w, y + h);
            }
            let _ = cr.stroke();
        }
        SHAPE_ARROW => {
            let ax2 = x + w;
            let ay2 = y + h;
            if rough {
                draw_rough_line(cr, x, y, ax2, ay2, j_amt);
            } else {
                cr.move_to(x, y);
                cr.line_to(ax2, ay2);
            }
            draw_arrow_head(cr, x, y, ax2, ay2, stroke_w, rough, j_amt);
            let _ = cr.stroke();
        }
        _ => {}
    }
}

/// Handles of a selected line or arrow: a dot on each point (filled: the
/// point active, clicked last), a fainter one in the middle of each segment
/// (dragged: a new point)
const HANDLE_R: f64 = 5.0;
const MID_HANDLE_R: f64 = 3.5;

pub fn canvas_rough_draw_line_handles(
    cr: &cairo::Context,
    points: &[CanvasPoint],
    width: c_int,
    height: c_int,
    active: c_int,
) {
    let Some(map) = point_map_init(points, true, width, height) else { return };
    let n = map.pts.len();
    let xy = point_map_all(&map);
    let (fr, fg, fb) = rgb(PAL_FOCUS_RING as c_int);
    let (br, bg, bb) = rgb(PAL_BG_VIEW as c_int);
    cr.set_line_width(1.5);
    for i in 0..n - 1 {
        if (xy[2 * i + 2] - xy[2 * i]).hypot(xy[2 * i + 3] - xy[2 * i + 1]) < CANVAS_LINE_MID_MIN as f64 {
            continue;
        }
        let (x, y) = canvas_curve_point(&xy, i as u32, 0.5).unwrap_or((0.0, 0.0));
        cr.new_sub_path();
        cr.arc(x, y, MID_HANDLE_R, 0.0, 2.0 * PI);
        cr.set_source_rgba(fr, fg, fb, 0.45);
        let _ = cr.fill();
    }
    for i in 0..n {
        cr.new_sub_path();
        cr.arc(xy[2 * i], xy[2 * i + 1], HANDLE_R, 0.0, 2.0 * PI);
        if i as c_int == active {
            cr.set_source_rgb(fr, fg, fb);
        } else {
            cr.set_source_rgb(br, bg, bb);
        }
        let _ = cr.fill_preserve();
        cr.set_source_rgb(fr, fg, fb);
        let _ = cr.stroke();
    }
}
