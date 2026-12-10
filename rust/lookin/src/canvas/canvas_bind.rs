//! Lines and arrows bound to blocks on the Canvas page
//! (src/canvas/canvas_bind.h): an end drawn on a block is bound to it
//! (CanvasItem start_id / end_id) and stays on its outline when the block
//! moves or changes size.

use crate::canvas::canvas_doc::CanvasPoint;
use crate::canvas::canvas_draw::{canvas_draw_get_ends, canvas_draw_get_points, canvas_draw_is_line,
                                 canvas_draw_set_points};
use crate::canvas::canvas_geometry::{canvas_edge_point, canvas_rotate_point, CanvasRect};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_item::{canvas_item_of, canvas_item_rotatable};
use crate::glib::{GPtrArray, Gboolean};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::c_int;
use std::ptr::null_mut;

const BIND_GAP: f64 = 6.0; // room between a bound end and the outline
const BIND_MARGIN: f64 = 8.0; // an end this close to a block binds to it
const MOVE_EPSILON: f64 = 0.5;

// canvas_geometry.h: CanvasOutline
const OUTLINE_RECT: c_int = 0;
const OUTLINE_ELLIPSE: c_int = 1;
const OUTLINE_DIAMOND: c_int = 2;

type Widget = gtk::GtkWidget;

/// A block an end can be bound to: anything but lines, arrows and strokes
unsafe fn bindable(it: *const CanvasItem) -> bool {
    !it.is_null()
        && !((*it).kind == CANVAS_BLOCK_SHAPE
            && matches!((*it).shape_type, CANVAS_SHAPE_LINE | CANVAS_SHAPE_ARROW | CANVAS_SHAPE_FREEHAND))
}

unsafe fn block_box(it: *const CanvasItem) -> CanvasRect {
    if (*it).kind == CANVAS_BLOCK_SHAPE {
        CanvasRect { x: (*it).x, y: (*it).y, w: (*it).w, h: (*it).h }
    } else {
        CanvasRect { x: (*it).x,
                     y: (*it).y,
                     w: (*it).w.max(gtk::gtk_widget_get_width((*it).frame)),
                     h: (*it).h.max(gtk::gtk_widget_get_height((*it).frame)) }
    }
}

/// Angle of a turned shape, 0 for the other blocks
unsafe fn block_angle(it: *const CanvasItem) -> f64 {
    if canvas_item_rotatable(it) != 0 {
        (*it).angle
    } else {
        0.0
    }
}

unsafe fn block_outline(it: *const CanvasItem) -> c_int {
    if (*it).kind != CANVAS_BLOCK_SHAPE {
        return OUTLINE_RECT;
    }
    match (*it).shape_type {
        CANVAS_SHAPE_ELLIPSE => OUTLINE_ELLIPSE,
        CANVAS_SHAPE_DIAMOND => OUTLINE_DIAMOND,
        _ => OUTLINE_RECT,
    }
}

unsafe fn block_by_id(surface: *mut Widget, id: c_int) -> *mut CanvasItem {
    if id <= 0 {
        return null_mut();
    }
    let mut c = gtk::gtk_widget_get_first_child(surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if !it.is_null() && (*it).id == id {
            return if bindable(it) { it } else { null_mut() };
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    null_mut()
}

/// The top block (other than line) with (x, y) on it or close to it
unsafe fn block_at(surface: *mut Widget, line: *const CanvasItem, x: f64, y: f64) -> *mut CanvasItem {
    let mut c = gtk::gtk_widget_get_last_child(surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if !it.is_null() && it as *const CanvasItem != line && bindable(it) {
            let r = block_box(it);
            // A turned shape: the point turned back with it
            let (mut px, mut py) = (x, y);
            canvas_rotate_point(r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0, -block_angle(it), &mut px,
                                &mut py);
            if px >= r.x as f64 - BIND_MARGIN
                && px <= (r.x + r.w) as f64 + BIND_MARGIN
                && py >= r.y as f64 - BIND_MARGIN
                && py <= (r.y + r.h) as f64 + BIND_MARGIN
            {
                return it;
            }
        }
        c = gtk::gtk_widget_get_prev_sibling(c);
    }
    null_mut()
}

unsafe fn centre(it: *const CanvasItem) -> (f64, f64) {
    let r = block_box(it);
    (r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0)
}

/// The end on the outline of block, aimed at (tx, ty)
unsafe fn on_outline(block: *const CanvasItem, mut tx: f64, mut ty: f64, x: &mut f64, y: &mut f64) {
    let r = block_box(block);
    // A turned shape: aimed in its own frame, then turned back
    let cx = r.x as f64 + r.w as f64 / 2.0;
    let cy = r.y as f64 + r.h as f64 / 2.0;
    let angle = block_angle(block);
    canvas_rotate_point(cx, cy, -angle, &mut tx, &mut ty);
    if canvas_edge_point(block_outline(block), &r, tx, ty, BIND_GAP, x, y) != 0 {
        canvas_rotate_point(cx, cy, angle, x, y);
    }
}

/// Each bound end goes on its block, aimed at the next point of the line:
/// with no point between the ends, the other block's centre (or the free
/// end)
unsafe fn follow_line(surface: *mut Widget, line: *mut CanvasItem) {
    if (*line).start_id <= 0 && (*line).end_id <= 0 {
        return;
    }
    let s = block_by_id(surface, (*line).start_id);
    let e = block_by_id(surface, (*line).end_id);
    if s.is_null() && e.is_null() {
        return;
    }
    if !s.is_null() && s == e {
        return; // both ends on one block: left as drawn
    }
    let pts = canvas_draw_get_points(line);
    if pts.is_null() {
        return;
    }
    let n = (*pts).len;
    let first = index::<CanvasPoint>(pts, 0);
    let last = index::<CanvasPoint>(pts, n - 1);
    let old_first = *first;
    let old_last = *last;
    if !s.is_null() {
        let (tx, ty) = if n > 2 {
            let p = *index::<CanvasPoint>(pts, 1);
            (p.x, p.y)
        } else if !e.is_null() {
            centre(e)
        } else {
            (old_last.x, old_last.y)
        };
        on_outline(s, tx, ty, &mut (*first).x, &mut (*first).y);
    }
    if !e.is_null() {
        let (tx, ty) = if n > 2 {
            let p = *index::<CanvasPoint>(pts, n - 2);
            (p.x, p.y)
        } else if !s.is_null() {
            centre(s)
        } else {
            (old_first.x, old_first.y)
        };
        on_outline(e, tx, ty, &mut (*last).x, &mut (*last).y);
    }
    if ((*first).x - old_first.x).abs() >= MOVE_EPSILON
        || ((*first).y - old_first.y).abs() >= MOVE_EPSILON
        || ((*last).x - old_last.x).abs() >= MOVE_EPSILON
        || ((*last).y - old_last.y).abs() >= MOVE_EPSILON
    {
        canvas_draw_set_points(line, pts);
    }
    gl::g_array_unref(pts.cast());
}

/// A line or an arrow was just drawn: bind its ends to the blocks under
/// them, and put them on their outlines
///
/// # Safety
/// `surface` NULL or the page surface, `line` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_bind_attach(surface: *mut Widget, line: *mut CanvasItem) {
    let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, 0.0, 0.0);
    if surface.is_null() || canvas_draw_get_ends(line, &mut x0, &mut y0, &mut x1, &mut y1) == 0 {
        return;
    }
    let s = block_at(surface, line, x0, y0);
    let e = block_at(surface, line, x1, y1);
    (*line).start_id = if s.is_null() { 0 } else { (*s).id };
    (*line).end_id = if !e.is_null() && e != s { (*e).id } else { 0 };
    follow_line(surface, line);
}

/// An end of a line or an arrow (end: the last one, else the first) was
/// just moved: bind it to the block under it, if any
///
/// # Safety
/// `surface` NULL or the page surface, `line` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_bind_attach_end(surface: *mut Widget, line: *mut CanvasItem, end: Gboolean) {
    let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, 0.0, 0.0);
    if surface.is_null() || canvas_draw_get_ends(line, &mut x0, &mut y0, &mut x1, &mut y1) == 0 {
        return;
    }
    let end = end != 0;
    let b = if end { block_at(surface, line, x1, y1) } else { block_at(surface, line, x0, y0) };
    let other = if end { (*line).start_id } else { (*line).end_id };
    let id = if !b.is_null() && (*b).id != other { (*b).id } else { 0 };
    if end {
        (*line).end_id = id;
    } else {
        (*line).start_id = id;
    }
    follow_line(surface, line);
}

/// Put the bound ends of every line and arrow on the page back on their
/// blocks
///
/// # Safety
/// `surface` NULL or the page surface.
#[no_mangle]
pub unsafe extern "C" fn canvas_bind_follow(surface: *mut Widget) {
    if surface.is_null() {
        return;
    }
    let mut c = gtk::gtk_widget_get_first_child(surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if canvas_draw_is_line(it) != 0 {
            follow_line(surface, it);
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
}

unsafe fn moved_has(moved: *const GPtrArray, id: c_int) -> bool {
    (0..(*moved).len).any(|i| (*ptr_index::<CanvasItem>(moved, i)).id == id)
}

/// The blocks of moved (CanvasItem*) were moved together: the lines among
/// them let go of the blocks left behind
///
/// # Safety
/// `moved` NULL or a GPtrArray of items.
#[no_mangle]
pub unsafe extern "C" fn canvas_bind_release(moved: *mut GPtrArray) {
    if moved.is_null() {
        return;
    }
    for i in 0..(*moved).len {
        let it = ptr_index::<CanvasItem>(moved, i);
        if canvas_draw_is_line(it) == 0 {
            continue;
        }
        if (*it).start_id > 0 && !moved_has(moved, (*it).start_id) {
            (*it).start_id = 0;
        }
        if (*it).end_id > 0 && !moved_has(moved, (*it).end_id) {
            (*it).end_id = 0;
        }
    }
}

/// The block id left the page: the ends bound to it are free
///
/// # Safety
/// `surface` NULL or the page surface.
#[no_mangle]
pub unsafe extern "C" fn canvas_bind_forget(surface: *mut Widget, id: c_int) {
    if surface.is_null() || id <= 0 {
        return;
    }
    let mut c = gtk::gtk_widget_get_first_child(surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if !it.is_null() {
            if (*it).start_id == id {
                (*it).start_id = 0;
            }
            if (*it).end_id == id {
                (*it).end_id = 0;
            }
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
}
