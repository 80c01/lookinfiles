//! Shapes drawn with the mouse on the Canvas page (src/canvas/canvas_draw.h):
//! the shape block follows the pointer while the button is held, then gets
//! its final geometry.

use crate::canvas::canvas_doc::CanvasPoint;
use crate::canvas::canvas_geometry::{canvas_curve_bounds, canvas_drag_box, canvas_map_coord, canvas_snap_angle,
                                     CanvasRect};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_item::canvas_item_place;
use crate::glib::{GArray, Gboolean};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::c_uint;
use std::ptr::null_mut;

const DEFAULT_W: f64 = 160.0; // shape made by a click
const DEFAULT_W_INT: i32 = 160;
const DEFAULT_H: i32 = 100;
const CLICK_SIZE: i32 = 6; // a drag smaller than this is a click
const PENCIL_STEP: f64 = 2.0; // pencil points closer than this are dropped
const CANVAS_LINE_PAD: i32 = 16;

const POINT_SIZE: c_uint = std::mem::size_of::<CanvasPoint>() as c_uint;

unsafe fn uses_points(it: *const CanvasItem) -> bool {
    matches!((*it).shape_type, CANVAS_SHAPE_LINE | CANVAS_SHAPE_ARROW | CANVAS_SHAPE_FREEHAND)
}

unsafe fn ensure_points(it: *mut CanvasItem) {
    if (*it).points.is_null() {
        (*it).points = gl::g_array_new(FALSE, FALSE, POINT_SIZE).cast();
    }
}

unsafe fn redraw(it: *mut CanvasItem) {
    canvas_item_place(it);
    if !(*it).content.is_null() {
        gtk::gtk_widget_queue_draw((*it).content);
    }
}

unsafe fn point(a: *const GArray, i: c_uint) -> *mut CanvasPoint {
    index::<CanvasPoint>(a, i)
}

/// The block around the points (page coordinates), CANVAS_LINE_PAD away;
/// for a line or an arrow, around the curve through them
unsafe fn fit_points(it: *mut CanvasItem) {
    let pts = (*it).points;
    if pts.is_null() || (*pts).len == 0 {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    if (*it).shape_type != CANVAS_SHAPE_FREEHAND {
        canvas_curve_bounds((*pts).data as *const f64, (*pts).len, &mut x0, &mut y0, &mut x1, &mut y1);
    } else {
        let p0 = *point(pts, 0);
        x0 = p0.x;
        x1 = p0.x;
        y0 = p0.y;
        y1 = p0.y;
        for i in 1..(*pts).len {
            let p = *point(pts, i);
            x0 = if x0 < p.x { x0 } else { p.x };
            y0 = if y0 < p.y { y0 } else { p.y };
            x1 = if x1 > p.x { x1 } else { p.x };
            y1 = if y1 > p.y { y1 } else { p.y };
        }
    }
    (*it).x = x0.floor() as i32 - CANVAS_LINE_PAD;
    (*it).y = y0.floor() as i32 - CANVAS_LINE_PAD;
    (*it).w = (x1 - x0.floor()).ceil() as i32 + 2 * CANVAS_LINE_PAD;
    (*it).h = (y1 - y0.floor()).ceil() as i32 + 2 * CANVAS_LINE_PAD;
}

/// Points made relative to the block, so the note does not depend on where
/// it was drawn
unsafe fn points_to_block(it: *mut CanvasItem) {
    let pts = (*it).points;
    for i in 0..(*pts).len {
        let p = point(pts, i);
        (*p).x -= (*it).x as f64;
        (*p).y -= (*it).y as f64;
    }
}

unsafe fn append(a: *mut GArray, p: CanvasPoint) {
    gl::g_array_append_vals(a.cast(), (&p as *const CanvasPoint).cast(), 1);
}

/// Shape it dragged from (x0, y0) to (x1, y1), page coordinates. shift:
/// square / circle, or a line turned to a multiple of 45 degrees.
///
/// # Safety
/// `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_update(it: *mut CanvasItem, x0: f64, y0: f64, mut x1: f64, mut y1: f64,
                                            shift: Gboolean) {
    if it.is_null() || (*it).kind != CANVAS_BLOCK_SHAPE {
        return;
    }
    if uses_points(it) {
        if shift != 0 {
            canvas_snap_angle(x0, y0, &mut x1, &mut y1);
        }
        ensure_points(it);
        gl::g_array_set_size((*it).points.cast(), 0);
        append((*it).points, CanvasPoint { x: x0, y: y0 });
        append((*it).points, CanvasPoint { x: x1, y: y1 });
        fit_points(it);
    } else {
        let mut r = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_drag_box(x0, y0, x1, y1, shift, &mut r);
        (*it).x = r.x;
        (*it).y = r.y;
        (*it).w = r.w.max(1);
        (*it).h = r.h.max(1);
    }
    redraw(it);
}

/// Pencil stroke it: one more point (page coordinates)
///
/// # Safety
/// `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_add_point(it: *mut CanvasItem, x: f64, y: f64) {
    if it.is_null() || (*it).kind != CANVAS_BLOCK_SHAPE {
        return;
    }
    ensure_points(it);
    let pts = (*it).points;
    if (*pts).len > 0 {
        let last = *point(pts, (*pts).len - 1);
        if (x - last.x).hypot(y - last.y) < PENCIL_STEP {
            return;
        }
    }
    append(pts, CanvasPoint { x, y });
    fit_points(it);
    redraw(it);
}

/// The button is released: a click without a drag gives a shape of the
/// default size; points become relative to the block
///
/// # Safety
/// `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_finish(it: *mut CanvasItem) {
    if it.is_null() || (*it).kind != CANVAS_BLOCK_SHAPE {
        return;
    }
    if uses_points(it) {
        ensure_points(it);
        let pts = (*it).points;
        if (*pts).len == 0 {
            return;
        }
        let first = *point(pts, 0);
        let last = *point(pts, (*pts).len - 1);
        if (*it).shape_type == CANVAS_SHAPE_FREEHAND {
            // A single point: a dot
            if (*pts).len == 1 {
                append(pts, first);
            }
        } else if (last.x - first.x).hypot(last.y - first.y) < CLICK_SIZE as f64 {
            *point(pts, (*pts).len - 1) = CanvasPoint { x: first.x + DEFAULT_W, y: first.y };
        }
        fit_points(it);
        points_to_block(it);
    } else if (*it).w < CLICK_SIZE && (*it).h < CLICK_SIZE {
        (*it).w = DEFAULT_W_INT;
        (*it).h = DEFAULT_H;
    } else {
        (*it).w = (*it).w.max(MIN_SHAPE_SIZE);
        (*it).h = (*it).h.max(MIN_SHAPE_SIZE);
    }
    redraw(it);
}

/// A line or an arrow: TRUE if it is one
///
/// # Safety
/// `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_is_line(it: *const CanvasItem) -> Gboolean {
    (!it.is_null()
        && (*it).kind == CANVAS_BLOCK_SHAPE
        && ((*it).shape_type == CANVAS_SHAPE_LINE || (*it).shape_type == CANVAS_SHAPE_ARROW)) as Gboolean
}

fn max0(v: f64) -> f64 {
    if v > 0.0 {
        v
    } else {
        0.0
    }
}

/// Points of a line or an arrow, page coordinates, as drawn (free it);
/// NULL if it is not one. Same placement as the drawing
/// (canvas_rough_draw.rs): the bounding box of the curve through the points
/// fills the block, CANVAS_LINE_PAD from its sides
///
/// # Safety
/// `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_get_points(it: *const CanvasItem) -> *mut GArray {
    let pts = if it.is_null() { null_mut() } else { (*it).points };
    if canvas_draw_is_line(it) == 0 || pts.is_null() || (*pts).len < 2 {
        return null_mut();
    }
    let n = (*pts).len;
    let (mut bx0, mut by0, mut bx1, mut by1) = (0.0, 0.0, 0.0, 0.0);
    canvas_curve_bounds((*pts).data as *const f64, n, &mut bx0, &mut by0, &mut bx1, &mut by1);
    let pad = CANVAS_LINE_PAD as f64;
    let tw = max0((*it).w as f64 - 2.0 * pad);
    let th = max0((*it).h as f64 - 2.0 * pad);
    let out: *mut GArray = gl::g_array_sized_new(FALSE, FALSE, POINT_SIZE, n).cast();
    for i in 0..n {
        let a = *point(pts, i);
        append(out, CanvasPoint { x: (*it).x as f64 + canvas_map_coord(a.x, bx0, bx1 - bx0, pad, tw),
                                  y: (*it).y as f64 + canvas_map_coord(a.y, by0, by1 - by0, pad, th) });
    }
    out
}

/// Ends of a line or an arrow, page coordinates, as drawn; FALSE if it is
/// not one
///
/// # Safety
/// `it` NULL or an item, the others writable.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_get_ends(it: *const CanvasItem, x0: *mut f64, y0: *mut f64, x1: *mut f64,
                                              y1: *mut f64) -> Gboolean {
    let pts = canvas_draw_get_points(it);
    if pts.is_null() {
        return FALSE;
    }
    let a = *point(pts, 0);
    let b = *point(pts, (*pts).len - 1);
    *x0 = a.x;
    *y0 = a.y;
    *x1 = b.x;
    *y1 = b.y;
    gl::g_array_unref(pts.cast());
    TRUE
}

/// Give a line or an arrow these points (CanvasPoint, page coordinates,
/// two or more); its block fits them again
///
/// # Safety
/// `it` NULL or an item, `pts` NULL or a GArray of CanvasPoint.
#[no_mangle]
pub unsafe extern "C" fn canvas_draw_set_points(it: *mut CanvasItem, pts: *const GArray) {
    if canvas_draw_is_line(it) == 0 || pts.is_null() || (*pts).len < 2 {
        return;
    }
    ensure_points(it);
    gl::g_array_set_size((*it).points.cast(), 0);
    gl::g_array_append_vals((*it).points.cast(), (*pts).data.cast(), (*pts).len);
    fit_points(it);
    points_to_block(it);
    redraw(it);
}
