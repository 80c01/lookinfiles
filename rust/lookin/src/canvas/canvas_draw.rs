//! Shapes drawn with the mouse on the Canvas page (canvas/canvas_draw.rs):
//! the shape block follows the pointer while the button is held, then gets
//! its final geometry.

#![forbid(unsafe_code)]
use crate::canvas::canvas_doc::BlockKind;
use crate::canvas::canvas_doc::ShapeKind;
use crate::canvas::canvas_doc::{canvas_points_xy, CanvasPoint};
use crate::canvas::canvas_geometry::{
    canvas_curve_bounds, canvas_drag_box, canvas_map_coord, canvas_snap_angle, CANVAS_LINE_PAD,
};
use crate::canvas::canvas_page_private::{CanvasItem, MIN_SHAPE_SIZE};
use gtk4::prelude::*;

const DEFAULT_W: f64 = 160.0; // shape made by a click
const DEFAULT_W_INT: i32 = 160;
const DEFAULT_H: i32 = 100;
const CLICK_SIZE: i32 = 6; // a drag smaller than this is a click
const PENCIL_STEP: f64 = 2.0; // pencil points closer than this are dropped

fn uses_points(i: &CanvasItem) -> bool {
    matches!(i.shape_type, ShapeKind::Line | ShapeKind::Arrow | ShapeKind::Freehand)
}

fn redraw(i: &mut CanvasItem) {
    i.place();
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
    if i.shape_type != ShapeKind::Freehand {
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

impl CanvasItem {
    /// Shape it dragged from (x0, y0) to (x1, y1), page coordinates. shift:
    /// square / circle, or a line turned to a multiple of 45 degrees.
    pub fn draw_to(&mut self, x0: f64, y0: f64, mut x1: f64, mut y1: f64, shift: bool) {
        if self.kind != BlockKind::Shape {
            return;
        }
        if uses_points(self) {
            if shift {
                canvas_snap_angle(x0, y0, &mut x1, &mut y1);
            }
            self.points.clear();
            self.points.push(CanvasPoint { x: x0, y: y0 });
            self.points.push(CanvasPoint { x: x1, y: y1 });
            fit_points(self);
        } else {
            let r = canvas_drag_box(x0, y0, x1, y1, shift);
            self.x = r.x;
            self.y = r.y;
            self.w = r.w.max(1);
            self.h = r.h.max(1);
        }
        redraw(self);
    }

    /// Pencil stroke it: one more point (page coordinates)
    pub fn add_draw_point(&mut self, x: f64, y: f64) {
        if self.kind != BlockKind::Shape {
            return;
        }
        if let Some(last) = self.points.last() {
            if (x - last.x).hypot(y - last.y) < PENCIL_STEP {
                return;
            }
        }
        self.points.push(CanvasPoint { x, y });
        fit_points(self);
        redraw(self);
    }

    /// The button is released: a click without a drag gives a shape of the
    /// default size; points become relative to the block
    pub fn finish_drawing(&mut self) {
        if self.kind != BlockKind::Shape {
            return;
        }
        if uses_points(self) {
            let (Some(&first), Some(&last)) = (self.points.first(), self.points.last()) else {
                return;
            };
            if self.shape_type == ShapeKind::Freehand {
                // A single point: a dot
                if self.points.len() == 1 {
                    self.points.push(first);
                }
            } else if (last.x - first.x).hypot(last.y - first.y) < CLICK_SIZE as f64 {
                if let Some(l) = self.points.last_mut() {
                    *l = CanvasPoint { x: first.x + DEFAULT_W, y: first.y };
                }
            }
            fit_points(self);
            points_to_block(self);
        } else if self.w < CLICK_SIZE && self.h < CLICK_SIZE {
            self.w = DEFAULT_W_INT;
            self.h = DEFAULT_H;
        } else {
            self.w = self.w.max(MIN_SHAPE_SIZE);
            self.h = self.h.max(MIN_SHAPE_SIZE);
        }
        redraw(self);
    }

    /// A line or an arrow: true if it is one
    pub fn is_line(&self) -> bool {
        self.kind == BlockKind::Shape && (self.shape_type == ShapeKind::Line || self.shape_type == ShapeKind::Arrow)
    }
}

fn max0(v: f64) -> f64 {
    if v > 0.0 {
        v
    } else {
        0.0
    }
}

impl CanvasItem {
    /// Points of a line or an arrow, page coordinates, as drawn; None if it
    /// is not one. Same placement as the drawing (canvas_rough_draw.rs): the
    /// bounding box of the curve through the points fills the block,
    /// CANVAS_LINE_PAD from its sides
    pub fn line_points(&self) -> Option<Vec<CanvasPoint>> {
        if !self.is_line() || self.points.len() < 2 {
            return None;
        }
        let (bx0, by0, bx1, by1) = canvas_curve_bounds(&canvas_points_xy(&self.points));
        let pad = CANVAS_LINE_PAD as f64;
        let tw = max0(self.w as f64 - 2.0 * pad);
        let th = max0(self.h as f64 - 2.0 * pad);
        Some(
            self.points
                .iter()
                .map(|a| CanvasPoint {
                    x: self.x as f64 + canvas_map_coord(a.x, bx0, bx1 - bx0, pad, tw),
                    y: self.y as f64 + canvas_map_coord(a.y, by0, by1 - by0, pad, th),
                })
                .collect(),
        )
    }

    /// Ends (x0, y0, x1, y1) of a line or an arrow, page coordinates, as drawn;
    /// None if it is not one
    pub fn line_ends(&self) -> Option<(f64, f64, f64, f64)> {
        let pts = self.line_points()?;
        let (a, b) = (pts.first()?, pts.last()?);
        Some((a.x, a.y, b.x, b.y))
    }

    /// Give a line or an arrow these points (page coordinates, two or more);
    /// its block fits them again
    pub fn set_line_points(&mut self, pts: &[CanvasPoint]) {
        if !self.is_line() || pts.len() < 2 {
            return;
        }
        self.points = pts.to_vec();
        fit_points(self);
        points_to_block(self);
        redraw(self);
    }
}
