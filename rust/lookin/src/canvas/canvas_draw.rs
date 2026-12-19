//! Shapes drawn with the mouse on the Canvas page (canvas/canvas_draw.rs):
//! the shape block follows the pointer while the button is held, then gets
//! its final geometry.

#![forbid(unsafe_code)]
use crate::canvas::canvas_doc::{canvas_points_xy, CanvasPoint};
use crate::canvas::canvas_geometry::{canvas_curve_bounds, canvas_drag_box, canvas_map_coord, canvas_snap_angle,
                                     CANVAS_LINE_PAD};
use crate::canvas::canvas_item::canvas_item_place_of;
use crate::canvas::canvas_page_private::{CanvasItem, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_ARROW, CANVAS_SHAPE_FREEHAND,
                                         CANVAS_SHAPE_LINE, MIN_SHAPE_SIZE};
use gtk4::prelude::*;

const DEFAULT_W: f64 = 160.0; // shape made by a click
const DEFAULT_W_INT: i32 = 160;
const DEFAULT_H: i32 = 100;
const CLICK_SIZE: i32 = 6; // a drag smaller than this is a click
const PENCIL_STEP: f64 = 2.0; // pencil points closer than this are dropped

fn uses_points(i: &CanvasItem) -> bool {
    matches!(i.shape_type, CANVAS_SHAPE_LINE | CANVAS_SHAPE_ARROW | CANVAS_SHAPE_FREEHAND)
}

fn redraw(i: &mut CanvasItem) {
    canvas_item_place_of(i);
    if let Some(content) = i.content_widget() {
        content.queue_draw();
    }
}

/// The block around the points (page coordinates), CANVAS_LINE_PAD away;
/// for a line or an arrow, around the curve through them
fn fit_points(i: &mut CanvasItem) {
    let Some(&p0) = i.points.first() else {
        return;
    };
    let (mut x0, mut y0, mut x1, mut y1);
    if i.shape_type != CANVAS_SHAPE_FREEHAND {
        (x0, y0, x1, y1) = canvas_curve_bounds(&canvas_points_xy(&i.points));
    } else {
        x0 = p0.x;
        x1 = p0.x;
        y0 = p0.y;
        y1 = p0.y;
        for p in &i.points[1..] {
            x0 = if x0 < p.x { x0 } else { p.x };
            y0 = if y0 < p.y { y0 } else { p.y };
            x1 = if x1 > p.x { x1 } else { p.x };
            y1 = if y1 > p.y { y1 } else { p.y };
        }
    }
    i.x = x0.floor() as i32 - CANVAS_LINE_PAD;
    i.y = y0.floor() as i32 - CANVAS_LINE_PAD;
    i.w = (x1 - x0.floor()).ceil() as i32 + 2 * CANVAS_LINE_PAD;
    i.h = (y1 - y0.floor()).ceil() as i32 + 2 * CANVAS_LINE_PAD;
}

/// Points made relative to the block, so the note does not depend on where
/// it was drawn
fn points_to_block(i: &mut CanvasItem) {
    let (x, y) = (i.x as f64, i.y as f64);
    for p in &mut i.points {
        p.x -= x;
        p.y -= y;
    }
}

/// Shape it dragged from (x0, y0) to (x1, y1), page coordinates. shift:
/// square / circle, or a line turned to a multiple of 45 degrees.
pub fn canvas_draw_update(it: Option<&mut CanvasItem>, x0: f64, y0: f64, mut x1: f64, mut y1: f64, shift: bool) {
    let Some(i) = it.filter(|i| i.kind == CANVAS_BLOCK_SHAPE) else {
        return;
    };
    if uses_points(i) {
        if shift {
            canvas_snap_angle(x0, y0, &mut x1, &mut y1);
        }
        i.points.clear();
        i.points.push(CanvasPoint { x: x0, y: y0 });
        i.points.push(CanvasPoint { x: x1, y: y1 });
        fit_points(i);
    } else {
        let r = canvas_drag_box(x0, y0, x1, y1, shift);
        i.x = r.x;
        i.y = r.y;
        i.w = r.w.max(1);
        i.h = r.h.max(1);
    }
    redraw(i);
}

/// Pencil stroke it: one more point (page coordinates)
pub fn canvas_draw_add_point(it: Option<&mut CanvasItem>, x: f64, y: f64) {
    let Some(i) = it.filter(|i| i.kind == CANVAS_BLOCK_SHAPE) else {
        return;
    };
    if let Some(last) = i.points.last() {
        if (x - last.x).hypot(y - last.y) < PENCIL_STEP {
            return;
        }
    }
    i.points.push(CanvasPoint { x, y });
    fit_points(i);
    redraw(i);
}

/// The button is released: a click without a drag gives a shape of the
/// default size; points become relative to the block
pub fn canvas_draw_finish(it: Option<&mut CanvasItem>) {
    let Some(i) = it.filter(|i| i.kind == CANVAS_BLOCK_SHAPE) else {
        return;
    };
    if uses_points(i) {
        let (Some(&first), Some(&last)) = (i.points.first(), i.points.last()) else {
            return;
        };
        if i.shape_type == CANVAS_SHAPE_FREEHAND {
            // A single point: a dot
            if i.points.len() == 1 {
                i.points.push(first);
            }
        } else if (last.x - first.x).hypot(last.y - first.y) < CLICK_SIZE as f64 {
            if let Some(l) = i.points.last_mut() {
                *l = CanvasPoint { x: first.x + DEFAULT_W, y: first.y };
            }
        }
        fit_points(i);
        points_to_block(i);
    } else if i.w < CLICK_SIZE && i.h < CLICK_SIZE {
        i.w = DEFAULT_W_INT;
        i.h = DEFAULT_H;
    } else {
        i.w = i.w.max(MIN_SHAPE_SIZE);
        i.h = i.h.max(MIN_SHAPE_SIZE);
    }
    redraw(i);
}

/// A line or an arrow: true if it is one
pub fn canvas_draw_is_line(it: Option<&CanvasItem>) -> bool {
    it.is_some_and(|i| {
        i.kind == CANVAS_BLOCK_SHAPE && (i.shape_type == CANVAS_SHAPE_LINE || i.shape_type == CANVAS_SHAPE_ARROW)
    })
}

fn max0(v: f64) -> f64 {
    if v > 0.0 {
        v
    } else {
        0.0
    }
}

/// Points of a line or an arrow, page coordinates, as drawn; None if it
/// is not one. Same placement as the drawing (canvas_rough_draw.rs): the
/// bounding box of the curve through the points fills the block,
/// CANVAS_LINE_PAD from its sides
pub fn canvas_draw_get_points(it: Option<&CanvasItem>) -> Option<Vec<CanvasPoint>> {
    let i = it.filter(|i| canvas_draw_is_line(Some(i)) && i.points.len() >= 2)?;
    let (bx0, by0, bx1, by1) = canvas_curve_bounds(&canvas_points_xy(&i.points));
    let pad = CANVAS_LINE_PAD as f64;
    let tw = max0(i.w as f64 - 2.0 * pad);
    let th = max0(i.h as f64 - 2.0 * pad);
    Some(i.points
          .iter()
          .map(|a| CanvasPoint { x: i.x as f64 + canvas_map_coord(a.x, bx0, bx1 - bx0, pad, tw),
                                 y: i.y as f64 + canvas_map_coord(a.y, by0, by1 - by0, pad, th) })
          .collect())
}

/// Ends (x0, y0, x1, y1) of a line or an arrow, page coordinates, as drawn;
/// None if it is not one
pub fn canvas_draw_get_ends(it: Option<&CanvasItem>) -> Option<(f64, f64, f64, f64)> {
    let pts = canvas_draw_get_points(it)?;
    let (a, b) = (pts.first()?, pts.last()?);
    Some((a.x, a.y, b.x, b.y))
}

/// Give a line or an arrow these points (page coordinates, two or more);
/// its block fits them again
pub fn canvas_draw_set_points(it: Option<&mut CanvasItem>, pts: &[CanvasPoint]) {
    let Some(i) = it.filter(|i| canvas_draw_is_line(Some(i))) else {
        return;
    };
    if pts.len() < 2 {
        return;
    }
    i.points = pts.to_vec();
    fit_points(i);
    points_to_block(i);
    redraw(i);
}
