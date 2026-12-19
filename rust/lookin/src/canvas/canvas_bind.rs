//! Lines and arrows bound to blocks on the Canvas page
//! (canvas/canvas_bind.rs): an end drawn on a block is bound to it
//! (CanvasItem start_id / end_id) and stays on its outline when the block
//! moves or changes size.

#![forbid(unsafe_code)]

use crate::canvas::canvas_draw::{canvas_draw_get_ends, canvas_draw_get_points, canvas_draw_is_line,
                                 canvas_draw_set_points};
use crate::canvas::canvas_geometry::{canvas_edge_point, canvas_rotate_point, CanvasRect, CANVAS_OUTLINE_DIAMOND,
                                     CANVAS_OUTLINE_ELLIPSE, CANVAS_OUTLINE_RECT};
use crate::canvas::canvas_item::canvas_item_find;
use crate::canvas::canvas_page_private::{CanvasItem, CanvasItemRef, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_ARROW, CANVAS_SHAPE_DIAMOND,
                                         CANVAS_SHAPE_ELLIPSE, CANVAS_SHAPE_FREEHAND, CANVAS_SHAPE_LINE,
                                         CANVAS_SHAPE_RECT, CANVAS_SHAPE_ROUND_RECT};
use gtk4 as gtk;
use gtk4::prelude::*;
use std::ffi::c_int;

const BIND_GAP: f64 = 6.0; // room between a bound end and the outline
const BIND_MARGIN: f64 = 8.0; // an end this close to a block binds to it
const MOVE_EPSILON: f64 = 0.5;

/// A block an end can be bound to: anything but lines, arrows and strokes
fn bindable(it: &CanvasItem) -> bool {
    !(it.kind == CANVAS_BLOCK_SHAPE && matches!(it.shape_type, CANVAS_SHAPE_LINE | CANVAS_SHAPE_ARROW | CANVAS_SHAPE_FREEHAND))
}

fn block_box(it: &CanvasItem) -> CanvasRect {
    if it.kind == CANVAS_BLOCK_SHAPE {
        return CanvasRect { x: it.x, y: it.y, w: it.w, h: it.h };
    }
    let (fw, fh) = it.frame_widget().map_or((0, 0), |f| (f.width(), f.height()));
    CanvasRect { x: it.x, y: it.y, w: it.w.max(fw), h: it.h.max(fh) }
}

/// Angle of a turned shape, 0 for the other blocks
fn block_angle(it: &CanvasItem) -> f64 {
    let turned = it.kind == CANVAS_BLOCK_SHAPE
        && matches!(it.shape_type, CANVAS_SHAPE_RECT | CANVAS_SHAPE_ROUND_RECT | CANVAS_SHAPE_ELLIPSE | CANVAS_SHAPE_DIAMOND);
    if turned {
        it.angle
    } else {
        0.0
    }
}

fn block_outline(it: &CanvasItem) -> c_int {
    if it.kind != CANVAS_BLOCK_SHAPE {
        return CANVAS_OUTLINE_RECT;
    }
    match it.shape_type {
        CANVAS_SHAPE_ELLIPSE => CANVAS_OUTLINE_ELLIPSE,
        CANVAS_SHAPE_DIAMOND => CANVAS_OUTLINE_DIAMOND,
        _ => CANVAS_OUTLINE_RECT,
    }
}

/// The blocks' frames on the surface, in drawing order
fn children(surface: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut out = Vec::new();
    let mut c = surface.first_child();
    while let Some(w) = c {
        c = w.next_sibling();
        out.push(w);
    }
    out
}

/// The geometry of the block id, when it can be bound to
fn block_by_id(surface: &gtk::Widget, id: c_int) -> Option<Block> {
    if id <= 0 {
        return None;
    }
    // (try_borrow: the line being moved is borrowed, and no block)
    children(surface).iter().filter_map(canvas_item_find).find_map(|it| {
        let it = it.try_borrow().ok()?;
        (it.id == id).then(|| bindable(&it).then(|| Block::of(&it)))
    })?
}

/// What an end needs of the block it is bound to
#[derive(Clone, Copy)]
struct Block {
    id: c_int,
    r: CanvasRect,
    angle: f64,
    outline: c_int,
}

impl Block {
    fn of(it: &CanvasItem) -> Block {
        Block { id: it.id, r: block_box(it), angle: block_angle(it), outline: block_outline(it) }
    }

    fn centre(&self) -> (f64, f64) {
        (self.r.x as f64 + self.r.w as f64 / 2.0, self.r.y as f64 + self.r.h as f64 / 2.0)
    }

    /// The end on its outline, aimed at (tx, ty)
    fn on_outline(&self, mut tx: f64, mut ty: f64, x: &mut f64, y: &mut f64) {
        // A turned shape: aimed in its own frame, then turned back
        let (cx, cy) = self.centre();
        canvas_rotate_point(cx, cy, -self.angle, &mut tx, &mut ty);
        if let Some((ex, ey)) = canvas_edge_point(self.outline, &self.r, tx, ty, BIND_GAP) {
            (*x, *y) = (ex, ey);
            canvas_rotate_point(cx, cy, self.angle, x, y);
        }
    }
}

/// The top block (other than line) with (x, y) on it or close to it: its id
fn block_at(surface: &gtk::Widget, x: f64, y: f64) -> c_int {
    for w in children(surface).iter().rev() {
        let Some(it) = canvas_item_find(w) else {
            continue;
        };
        // (the line, borrowed by the caller, cannot be borrowed here)
        let Ok(it) = it.try_borrow() else {
            continue;
        };
        if !bindable(&it) {
            continue;
        }
        let r = block_box(&it);
        // A turned shape: the point turned back with it
        let (mut px, mut py) = (x, y);
        canvas_rotate_point(r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0, -block_angle(&it), &mut px,
                            &mut py);
        if px >= r.x as f64 - BIND_MARGIN
            && px <= (r.x + r.w) as f64 + BIND_MARGIN
            && py >= r.y as f64 - BIND_MARGIN
            && py <= (r.y + r.h) as f64 + BIND_MARGIN
        {
            return it.id;
        }
    }
    0
}

/// Each bound end goes on its block, aimed at the next point of the line:
/// with no point between the ends, the other block's centre (or the free
/// end)
fn follow_line(surface: &gtk::Widget, line: &mut CanvasItem) {
    if line.start_id <= 0 && line.end_id <= 0 {
        return;
    }
    let s = block_by_id(surface, line.start_id);
    let e = block_by_id(surface, line.end_id);
    if s.is_none() && e.is_none() {
        return;
    }
    if s.is_some() && s.map(|b| b.id) == e.map(|b| b.id) {
        return; // both ends on one block: left as drawn
    }
    let Some(mut pts) = canvas_draw_get_points(Some(line)) else {
        return;
    };
    let n = pts.len();
    let old_first = pts[0];
    let old_last = pts[n - 1];
    if let Some(s) = s {
        let (tx, ty) = if n > 2 {
            (pts[1].x, pts[1].y)
        } else if let Some(e) = e {
            e.centre()
        } else {
            (old_last.x, old_last.y)
        };
        let (mut x, mut y) = (pts[0].x, pts[0].y);
        s.on_outline(tx, ty, &mut x, &mut y);
        (pts[0].x, pts[0].y) = (x, y);
    }
    if let Some(e) = e {
        let (tx, ty) = if n > 2 {
            (pts[n - 2].x, pts[n - 2].y)
        } else if s.is_some() {
            s.map_or((0.0, 0.0), |s| s.centre())
        } else {
            (old_first.x, old_first.y)
        };
        let (mut x, mut y) = (pts[n - 1].x, pts[n - 1].y);
        e.on_outline(tx, ty, &mut x, &mut y);
        (pts[n - 1].x, pts[n - 1].y) = (x, y);
    }
    let (first, last) = (pts[0], pts[n - 1]);
    if (first.x - old_first.x).abs() >= MOVE_EPSILON
        || (first.y - old_first.y).abs() >= MOVE_EPSILON
        || (last.x - old_last.x).abs() >= MOVE_EPSILON
        || (last.y - old_last.y).abs() >= MOVE_EPSILON
    {
        canvas_draw_set_points(Some(line), &pts);
    }
}

/// A line or an arrow was just drawn: bind its ends to the blocks under
/// them, and put them on their outlines
pub fn canvas_bind_attach(surface: &gtk::Widget, line: &mut CanvasItem) {
    let Some((x0, y0, x1, y1)) = canvas_draw_get_ends(Some(line)) else {
        return;
    };
    let s = block_at(surface, x0, y0);
    let e = block_at(surface, x1, y1);
    line.start_id = s;
    line.end_id = if e != s { e } else { 0 };
    follow_line(surface, line);
}

/// An end of a line or an arrow (end: the last one, else the first) was
/// just moved: bind it to the block under it, if any
pub fn canvas_bind_attach_end(surface: &gtk::Widget, line: &mut CanvasItem, end: bool) {
    let Some((x0, y0, x1, y1)) = canvas_draw_get_ends(Some(line)) else {
        return;
    };
    let b = if end { block_at(surface, x1, y1) } else { block_at(surface, x0, y0) };
    let other = if end { line.start_id } else { line.end_id };
    let id = if b != other { b } else { 0 };
    if end {
        line.end_id = id;
    } else {
        line.start_id = id;
    }
    follow_line(surface, line);
}

/// Put the bound ends of every line and arrow on the page back on their
/// blocks
pub fn canvas_bind_follow(surface: &gtk::Widget) {
    for w in children(surface) {
        let Some(it) = canvas_item_find(&w) else {
            continue;
        };
        if canvas_draw_is_line(Some(&it.borrow())) {
            follow_line(surface, &mut it.borrow_mut());
        }
    }
}

/// The blocks of moved were moved together: the lines among them let go of
/// the blocks left behind
pub fn canvas_bind_release_items(moved: &mut [&mut CanvasItem]) {
    let ids: Vec<c_int> = moved.iter().map(|it| it.id).collect();
    for it in moved.iter_mut().filter(|it| canvas_draw_is_line(Some(it))) {
        if it.start_id > 0 && !ids.contains(&it.start_id) {
            it.start_id = 0;
        }
        if it.end_id > 0 && !ids.contains(&it.end_id) {
            it.end_id = 0;
        }
    }
}

/// canvas_bind_release_items() of items
pub fn canvas_bind_release(moved: &[CanvasItemRef]) {
    let mut held: Vec<std::cell::RefMut<CanvasItem>> = moved.iter().map(|it| it.borrow_mut()).collect();
    let mut items: Vec<&mut CanvasItem> = held.iter_mut().map(|it| &mut **it).collect();
    canvas_bind_release_items(&mut items);
}

/// The block id left the page: the ends bound to it are free
pub fn canvas_bind_forget(surface: &gtk::Widget, id: c_int) {
    if id <= 0 {
        return;
    }
    for w in children(surface) {
        if let Some(it) = canvas_item_find(&w) {
            let mut it = it.borrow_mut();
            if it.start_id == id {
                it.start_id = 0;
            }
            if it.end_id == id {
                it.end_id = 0;
            }
        }
    }
}
