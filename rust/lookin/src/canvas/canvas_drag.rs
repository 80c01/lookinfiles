//! The pointer on the Canvas page (canvas/canvas_drag.rs): the drawing
//! tools, moving and resizing blocks with snapping, clicks on the page, the
//! pointer position and dropped image files. Controllers added to the page
//! surface.

#![forbid(unsafe_code)]

use crate::canvas::canvas_bind::{canvas_bind_attach, canvas_bind_attach_end, canvas_bind_follow,
                                 canvas_bind_release};
use crate::canvas::canvas_draw::{canvas_draw_add_point, canvas_draw_finish, canvas_draw_get_points,
                                 canvas_draw_is_line, canvas_draw_set_points, canvas_draw_update};
use crate::canvas::canvas_geometry::{canvas_drag_box, canvas_resize_box, canvas_snap_angle, canvas_snap_box,
                                     CanvasRect, CANVAS_DEFAULT_GRID};
use crate::canvas::canvas_item::{canvas_item_box, canvas_item_edit, canvas_item_find, canvas_item_handle_side,
                                 canvas_item_in_label, canvas_item_is_grip, canvas_item_place, canvas_item_select,
                                 canvas_items};
use crate::canvas::canvas_line::{canvas_line_handle_at, canvas_line_insert_point, canvas_line_pick,
                                 canvas_line_remove_point, canvas_line_update_cursor};
use crate::canvas::canvas_media::canvas_media_drop_files;
use crate::canvas::canvas_page::*;
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rotate::{canvas_rotate_drag, canvas_rotate_handle_at};
use crate::canvas::canvas_toolbar::{canvas_tool_draws, canvas_tool_shape};
use crate::gtk_glue::adopt;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};
use std::rc::{Rc, Weak};

type Gesture = gtk::Gesture;

const BAND_THRESHOLD: f64 = 4.0; // pointer moves before a press on the page draws a band

fn shift_held(gesture: &Gesture) -> bool {
    gesture.current_event_state().contains(gtk::gdk::ModifierType::SHIFT_MASK)
}

fn claim(gesture: &Gesture) {
    gesture.set_state(gtk::EventSequenceState::Claimed);
}

fn deny(gesture: &Gesture) {
    gesture.set_state(gtk::EventSequenceState::Denied);
}

fn surface(p: &CanvasPage) -> &gtk::Widget {
    p.surface().upcast_ref()
}

/// The block under (x, y) on the page, a line only on its stroke, and the
/// widget picked
fn pick_item(p: &CanvasPage, x: f64, y: f64) -> (Option<CanvasItemRef>, Option<gtk::Widget>) {
    match canvas_line_pick(surface(p), x, y) {
        Some(hit) => (canvas_item_find(&hit), Some(hit)),
        None => (None, None),
    }
}

fn redraw(it: &CanvasItemRef) {
    if let Some(content) = &it.borrow().content {
        content.queue_draw();
    }
}

// --- Tools -----------------------------------------------------------------

/// Eraser: remove the block under (x, y)
fn erase_at(p: &CanvasPage, x: f64, y: f64) {
    let Some(it) = pick_item(p, x, y).0 else {
        return;
    };
    if it.borrow().locked != 0 {
        return;
    }
    canvas_page_remove_item(&it);
    canvas_page_update_extent(p);
}

/// A press on the page with another tool than Select: start a shape, place
/// a text box or a table, erase
fn tool_begin(p: &CanvasPage, x: f64, y: f64) {
    let tool = p.tool.get();
    if canvas_tool_draws(tool) != 0 {
        let it = canvas_page_new_shape(p, x as c_int, y as c_int, MIN_SHAPE_SIZE, MIN_SHAPE_SIZE,
                                       canvas_tool_shape(tool));
        {
            let mut d = p.drag.borrow_mut();
            d.draw_item = it.clone();
            d.draw_x0 = x;
            d.draw_y0 = y;
        }
        let Some(it) = it else {
            return;
        };
        if tool == CANVAS_TOOL_PENCIL {
            canvas_draw_add_point(Some(&mut it.borrow_mut()), x, y);
        } else {
            canvas_draw_update(Some(&mut it.borrow_mut()), x, y, x, y, false);
        }
    } else if tool == CANVAS_TOOL_TEXT {
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        canvas_page_new_text_box(p, x as c_int, y as c_int, "");
    } else if tool == CANVAS_TOOL_TABLE {
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        canvas_page_new_table(p, x as c_int, y as c_int, 3, 3);
    } else if tool == CANVAS_TOOL_ERASER {
        p.drag.borrow_mut().erasing = true;
        erase_at(p, x, y);
    }
}

fn tool_update(p: &CanvasPage, gesture: &Gesture, x: f64, y: f64) {
    let (erasing, it, x0, y0) = {
        let d = p.drag.borrow();
        (d.erasing, d.draw_item.clone(), d.draw_x0, d.draw_y0)
    };
    if erasing {
        erase_at(p, x, y);
    } else if let Some(it) = it {
        if p.tool.get() == CANVAS_TOOL_PENCIL {
            canvas_draw_add_point(Some(&mut it.borrow_mut()), x, y);
        } else {
            canvas_draw_update(Some(&mut it.borrow_mut()), x0, y0, x, y, shift_held(gesture));
        }
    }
}

fn tool_end(p: &CanvasPage) {
    let it = {
        let mut d = p.drag.borrow_mut();
        d.erasing = false;
        d.draw_item.take()
    };
    let Some(it) = it else {
        return;
    };
    canvas_draw_finish(Some(&mut it.borrow_mut()));
    if canvas_draw_is_line(Some(&it.borrow())) {
        canvas_bind_attach(surface(p), &mut it.borrow_mut());
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    // The pencil stays, to go on drawing; the other tools give the new
    // shape to Select
    if p.tool.get() != CANVAS_TOOL_PENCIL {
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    }
    canvas_item_select(&it);
}

// --- Drag and magnetism ----------------------------------------------------

/// Rubber band: a box drawn on the page while the pointer is dragged
fn band_update(p: &CanvasPage, x: f64, y: f64) {
    let fixed = p.surface();
    let mut d = p.drag.borrow_mut();
    let band = match &d.band {
        Some(band) => band.clone(),
        None => {
            let band: gtk::Widget = gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast();
            band.add_css_class("canvas-band");
            band.set_can_target(false);
            fixed.put(&band, d.band_x0, d.band_y0);
            d.band = Some(band.clone());
            band
        }
    };
    d.band_x1 = if x > 0.0 { x } else { 0.0 };
    d.band_y1 = if y > 0.0 { y } else { 0.0 };
    let r = canvas_drag_box(d.band_x0, d.band_y0, d.band_x1, d.band_y1, false);
    drop(d);
    fixed.move_(&band, r.x as f64, r.y as f64);
    band.set_size_request(r.w.max(1), r.h.max(1));
}

/// Drop the band; select what it holds (select)
fn band_end(p: &CanvasPage, select: bool) {
    let (band, r, extend) = {
        let mut d = p.drag.borrow_mut();
        d.band_pending = false;
        let Some(band) = d.band.take() else {
            return;
        };
        (band, canvas_drag_box(d.band_x0, d.band_y0, d.band_x1, d.band_y1, false), d.band_extend)
    };
    p.surface().remove(&band);
    if select {
        canvas_page_select_box(p, r.x, r.y, r.w, r.h, extend);
    }
}

fn group_clear(p: &CanvasPage) {
    let mut d = p.drag.borrow_mut();
    d.group.clear();
    d.starts.clear();
}

/// A move of a selected block takes the other selected blocks along
fn group_begin(p: &CanvasPage, it: &CanvasItemRef) {
    let mut group =
        if canvas_page_is_selected(p, Some(it)) { canvas_page_selected_movable(p) } else { Vec::new() };
    // A block of a group holding a locked block does not move
    if group.is_empty() && it.borrow().group <= 0 {
        group.push(it.clone());
    }
    let starts = group.iter().map(canvas_page_item_box).collect();
    let mut d = p.drag.borrow_mut();
    d.group = group;
    d.starts = starts;
}

// --- Points of a line ------------------------------------------------------

/// it is the only block selected: its points can be dragged
fn selected_alone(p: &CanvasPage, it: &CanvasItemRef) -> bool {
    let sel = canvas_page_selected(p);
    sel.len() == 1 && Rc::ptr_eq(&sel[0], it)
}

/// A press on a handle of the selected line it: drag that point, or a new
/// one made in the middle of a segment. false when (x, y) is no handle.
fn point_begin(p: &CanvasPage, it: &CanvasItemRef, x: f64, y: f64) -> bool {
    if !canvas_draw_is_line(Some(&it.borrow())) || !selected_alone(p, it) {
        return false;
    }
    let (mut index, middle) = canvas_line_handle_at(Some(&it.borrow()), x, y);
    if index < 0 {
        return false;
    }
    let before = canvas_page_state(p);
    p.drag.borrow_mut().before = Some(before);
    if middle {
        index = canvas_line_insert_point(Some(&mut it.borrow_mut()), index as c_uint);
    }
    if index < 0 {
        return false;
    }
    let points = canvas_draw_get_points(Some(&it.borrow()));
    let mut d = p.drag.borrow_mut();
    d.item = Some(it.clone());
    d.resize = false;
    d.point = index;
    d.point_added = middle;
    d.points = points;
    d.points.is_some()
}

fn point_update(p: &CanvasPage, gesture: &Gesture, dx: f64, dy: f64) {
    let (it, mut pts, i) = {
        let d = p.drag.borrow();
        let Some(it) = d.item.clone() else {
            return;
        };
        (it, d.points.clone().unwrap_or_default(), d.point as c_uint)
    };
    let n = pts.len() as c_uint;
    let mut pt = pts[i as usize];
    pt.x += dx;
    pt.y += dy;
    // Shift: turned to a multiple of 45 degrees from the point before (the
    // next one for the first point)
    if shift_held(gesture) {
        let from = pts[if i > 0 { i - 1 } else { 1 } as usize];
        canvas_snap_angle(from.x, from.y, &mut pt.x, &mut pt.y);
    }
    pt.x = if pt.x > 0.0 { pt.x } else { 0.0 };
    pt.y = if pt.y > 0.0 { pt.y } else { 0.0 };
    pts[i as usize] = pt;
    {
        let mut item = it.borrow_mut();
        // A dragged end lets go of its block (bound again on release)
        if dx != 0.0 || dy != 0.0 {
            if i == 0 {
                item.start_id = 0;
            }
            if i == n - 1 {
                item.end_id = 0;
            }
        }
        canvas_draw_set_points(Some(&mut item), &pts);
    }
    canvas_bind_follow(surface(p));
}

fn point_end(p: &CanvasPage, dx: f64, dy: f64) {
    let (it, n, i, added, before) = {
        let mut d = p.drag.borrow_mut();
        let Some(it) = d.item.take() else {
            return;
        };
        let n = d.points.take().map_or(0, |v| v.len()) as c_uint;
        (it, n, d.point as c_uint, d.point_added, d.before.take())
    };
    // The point clicked or dragged becomes the active one (Delete removes it)
    it.borrow_mut().active_point = if added && dx == 0.0 && dy == 0.0 { -1 } else { i as c_int };
    redraw(&it);
    if dx != 0.0 || dy != 0.0 {
        if i == 0 || i == n - 1 {
            canvas_bind_attach_end(surface(p), &mut it.borrow_mut(), i == n - 1);
        }
        if let Some(s) = before {
            p.history.borrow_mut().push(s.as_bytes());
        }
        canvas_page_update_extent(p);
        canvas_page_schedule_save(p);
    } else if added {
        // A click on a segment middle, no drag: no new point
        canvas_line_remove_point(Some(&mut it.borrow_mut()), i);
    }
}

/// Remove point index (not an end) of the line or arrow it, selected
/// alone, with undo; false when it cannot
pub fn canvas_drag_remove_point(p: &CanvasPage, it: Option<&CanvasItemRef>, index: c_uint) -> bool {
    let Some(it) = it else {
        return false;
    };
    if !canvas_draw_is_line(Some(&it.borrow())) || it.borrow().locked != 0 || !selected_alone(p, it) {
        return false;
    }
    let before = canvas_page_state(p);
    if !canvas_line_remove_point(Some(&mut it.borrow_mut()), index) {
        return false;
    }
    // The drag of the point the press began ends here: moved a little
    // further, it would bring the old points back
    {
        let mut d = p.drag.borrow_mut();
        if d.item.as_ref().is_some_and(|d| Rc::ptr_eq(d, it)) && d.points.is_some() {
            d.points = None;
            d.before = None;
            d.item = None;
        }
    }
    it.borrow_mut().active_point = -1;
    redraw(it);
    p.history.borrow_mut().push(before.as_bytes());
    canvas_bind_follow(surface(p));
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    true
}

/// A double click on a point between the ends of the selected line it
/// removes it
fn point_remove_at(p: &CanvasPage, it: &CanvasItemRef, x: f64, y: f64) -> bool {
    if !canvas_draw_is_line(Some(&it.borrow())) {
        return false;
    }
    let (index, middle) = canvas_line_handle_at(Some(&it.borrow()), x, y);
    if index <= 0 || middle {
        return false;
    }
    canvas_drag_remove_point(p, Some(it), index as c_uint)
}

/// hit is in a grip or a resize handle of the frame (its side then)
fn edge_parts(hit: Option<&gtk::Widget>, frame: Option<&gtk::Widget>) -> (bool, Option<(c_int, c_int)>) {
    let (mut grip, mut side) = (false, None);
    let mut w = hit.cloned();
    while let Some(c) = w.filter(|c| Some(c) != frame) {
        if canvas_item_is_grip(&c) {
            grip = true;
        }
        if let Some(s) = canvas_item_handle_side(&c) {
            side = Some(s);
        }
        w = c.parent();
    }
    (grip, side)
}

fn on_drag_begin(p: &CanvasPage, gesture: &Gesture, x: f64, y: f64) {
    if p.drag.borrow().press_taken {
        p.drag.borrow_mut().press_taken = false;
        return;
    }
    if p.tool.get() != CANVAS_TOOL_SELECT {
        if !p.has_dir() {
            return;
        }
        claim(gesture);
        tool_begin(p, x, y);
        return;
    }
    // The handle above the selected shape: turn it
    if let Some(turned) = canvas_rotate_handle_at(p, x, y) {
        claim(gesture);
        let before = canvas_page_state(p);
        let angle = turned.borrow().angle;
        let mut d = p.drag.borrow_mut();
        d.before = Some(before);
        d.item = Some(turned);
        d.resize = false;
        d.rotate = true;
        d.angle = angle;
        return;
    }
    let (it, hit) = pick_item(p, x, y);
    let shift = shift_held(gesture);
    // The empty page: a band once the pointer moves (a click deselects, a
    // double click adds a text box: on_page_pressed())
    let Some(it) = it else {
        if !p.has_dir() {
            return;
        }
        let mut d = p.drag.borrow_mut();
        d.band_pending = true;
        d.band_extend = shift;
        d.band_x0 = x;
        d.band_y0 = y;
        return;
    };
    let (in_label, locked, kind, frame) = {
        let i = it.borrow();
        (canvas_item_in_label(&i, hit.as_ref()), i.locked != 0, i.kind, i.frame_widget())
    };
    // Typing in a shape's label: the pointer is for its text
    if in_label {
        deny(gesture);
        return;
    }
    // Shift+click on a block: add it to the selection, or take it out
    if shift {
        claim(gesture);
        canvas_page_select_toggle(p, Some(&it));
        return;
    }
    let (grip, side) = edge_parts(hit.as_ref(), frame.as_ref());
    // A locked block: selected, never moved or resized (its text still
    // edited: a text box or table is selected from its grip or border, so
    // it can be unlocked)
    if locked {
        deny(gesture);
        let edge = hit == frame || grip || side.is_some();
        if edge || (kind != CANVAS_BLOCK_TEXT && kind != CANVAS_BLOCK_TABLE) {
            canvas_item_select(&it);
        }
        return;
    }
    // A handle of the selected line: drag that point
    if point_begin(p, &it, x, y) {
        claim(gesture);
        return;
    }
    if it.borrow().active_point >= 0 {
        it.borrow_mut().active_point = -1;
        redraw(&it);
    }
    let corner = side.is_some();
    let (sx, sy) = side.unwrap_or((1, 1));
    let move_ = grip || ((kind == CANVAS_BLOCK_IMAGE || kind == CANVAS_BLOCK_SHAPE) && !corner);
    if !move_ && !corner {
        deny(gesture);
        return;
    }
    claim(gesture);
    let before = canvas_page_state(p);
    {
        let i = it.borrow();
        let mut d = p.drag.borrow_mut();
        d.before = Some(before);
        d.item = Some(it.clone());
        d.resize = corner;
        d.sx = sx;
        d.sy = sy;
        d.x = i.x;
        d.y = i.y;
        d.w = if kind == CANVAS_BLOCK_TEXT || kind == CANVAS_BLOCK_TABLE { canvas_item_box(&i).w } else { i.w };
        d.h = i.h;
    }
    // Selected first: a block of a group brings its group along
    canvas_item_select(&it);
    if !corner {
        group_begin(p, &it);
    }
}

/// Move the dragged blocks by (dx, dy), their box snapped to the grid and
/// to the other blocks
fn group_move(p: &CanvasPage, dx: f64, dy: f64) {
    let (group, starts) = {
        let d = p.drag.borrow();
        (d.group.clone(), d.starts.clone())
    };
    if group.is_empty() {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (c_int::MAX, c_int::MAX, c_int::MIN, c_int::MIN);
    for &r in &starts {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    let mut new_x = x0 + dx as c_int;
    let mut new_y = y0 + dy as c_int;

    let others: Vec<CanvasRect> = canvas_items(surface(p))
        .iter()
        .filter(|o| !group.iter().any(|g| Rc::ptr_eq(g, o)))
        .map(|o| {
            let o = o.borrow();
            let b = canvas_item_box(&o);
            CanvasRect { x: o.x, y: o.y, w: o.w, h: b.h }
        })
        .collect();
    canvas_snap_box(&mut new_x, &mut new_y, x1 - x0, y1 - y0, &others, p.snap_grid.get(), CANVAS_DEFAULT_GRID);

    // The blocks keep their places relative to each other at the page edge
    new_x = new_x.max(0);
    new_y = new_y.max(0);
    for (m, &r) in group.iter().zip(&starts) {
        {
            let mut i = m.borrow_mut();
            i.x = r.x + new_x - x0;
            i.y = r.y + new_y - y0;
        }
        canvas_item_place(m);
    }
    // Lines moved without their blocks let go of them; the others follow
    if dx != 0.0 || dy != 0.0 {
        canvas_bind_release(&group);
    }
    canvas_bind_follow(surface(p));
}

fn on_drag_update(p: &CanvasPage, gesture: &gtk::GestureDrag, dx: f64, dy: f64) {
    let (x0, y0) = gesture.start_point().unwrap_or((0.0, 0.0));
    let gesture: &Gesture = gesture.upcast_ref();
    let (drawing, band_pending, band, it, points, rotate, resize) = {
        let d = p.drag.borrow();
        (d.draw_item.is_some() || d.erasing, d.band_pending, d.band.is_some(), d.item.clone(), d.points.is_some(),
         d.rotate, d.resize)
    };
    if drawing {
        tool_update(p, gesture, x0 + dx, y0 + dy);
        return;
    }
    if band_pending {
        if !band && dx.abs() < BAND_THRESHOLD && dy.abs() < BAND_THRESHOLD {
            return;
        }
        claim(gesture);
        band_update(p, x0 + dx, y0 + dy);
        return;
    }
    let Some(it) = it else {
        return;
    };
    if points {
        point_update(p, gesture, dx, dy);
        return;
    }
    if rotate {
        canvas_rotate_drag(&mut it.borrow_mut(), x0 + dx, y0 + dy, shift_held(gesture));
        canvas_bind_follow(surface(p));
        return;
    }
    if !resize {
        group_move(p, dx, dy);
        return;
    }
    // Shift on a shape: it keeps its proportions
    let keep = shift_held(gesture);
    let start = {
        let d = p.drag.borrow();
        (CanvasRect { x: d.x, y: d.y, w: d.w, h: d.h }, d.sx, d.sy)
    };
    {
        let mut i = it.borrow_mut();
        if i.kind == CANVAS_BLOCK_TEXT || i.kind == CANVAS_BLOCK_TABLE {
            i.w = (start.0.w + dx as c_int).max(MIN_TEXT_WIDTH);
        } else if i.kind == CANVAS_BLOCK_SHAPE {
            // By any corner or side, the opposite one kept in place (turned:
            // the pointer moves along its sides)
            let mut r = canvas_resize_box(&start.0, i.angle, start.1, start.2, dx, dy, MIN_SHAPE_SIZE, keep);
            if i.angle == 0.0 {
                // Stopped at the page edge, the opposite side still in place
                if r.x < 0 {
                    r.w = (r.w + r.x).max(MIN_SHAPE_SIZE);
                    r.x = 0;
                }
                if r.y < 0 {
                    r.h = (r.h + r.y).max(MIN_SHAPE_SIZE);
                    r.y = 0;
                }
            }
            i.x = r.x;
            i.y = r.y;
            i.w = r.w;
            i.h = r.h;
        } else {
            i.w = (start.0.w + dx as c_int).max(MIN_IMAGE_SIZE);
            i.h = ((i.w as f64 / i.aspect) as c_int).max(MIN_IMAGE_SIZE);
        }
    }
    canvas_item_place(&it);
    {
        let mut i = it.borrow_mut();
        if canvas_draw_is_line(Some(&i)) && (dx != 0.0 || dy != 0.0) {
            i.start_id = 0;
            i.end_id = 0;
        }
    }
    canvas_bind_follow(surface(p));
}

/// The state at the press goes to the history; the page is saved
fn drag_done(p: &CanvasPage, before: Option<String>) {
    if let Some(s) = before {
        p.history.borrow_mut().push(s.as_bytes());
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
}

fn on_drag_end(p: &CanvasPage, dx: f64, dy: f64) {
    let (drawing, band_pending, item, points, rotate, resize) = {
        let d = p.drag.borrow();
        (d.draw_item.is_some() || d.erasing, d.band_pending, d.item.clone(), d.points.is_some(), d.rotate, d.resize)
    };
    if drawing {
        tool_end(p);
        return;
    }
    if band_pending {
        band_end(p, true);
        return;
    }
    let Some(it) = item else {
        return;
    };
    if points {
        point_end(p, dx, dy);
        return;
    }
    if rotate {
        let (angle, before) = {
            let mut d = p.drag.borrow_mut();
            d.rotate = false;
            d.item = None;
            (d.angle, d.before.take())
        };
        if it.borrow().angle != angle {
            drag_done(p, before);
        }
        return;
    }
    let before = p.drag.borrow_mut().before.take();
    if dx != 0.0 || dy != 0.0 {
        drag_done(p, before);
    } else if !resize {
        // A click on a selected block, no move: that block alone, with
        // its group
        canvas_page_select_alone(p, Some(&it));
    }
    p.drag.borrow_mut().item = None;
    group_clear(p);
}

// --- Clicks, pointer and drops ---------------------------------------------

fn on_page_pressed(p: &CanvasPage, gesture: &Gesture, n_press: c_int, x: f64, y: f64) {
    if p.tool.get() != CANVAS_TOOL_SELECT {
        return; // the tool took the press
    }
    if canvas_rotate_handle_at(p, x, y).is_some() {
        return; // the drag turns the shape
    }
    let (it, hit) = pick_item(p, x, y);
    if let Some(it) = it {
        let (kind, label, in_label) = {
            let i = it.borrow();
            (i.kind, i.label.is_some(), canvas_item_in_label(&i, hit.as_ref()))
        };
        if n_press == 2 && point_remove_at(p, &it, x, y) {
            p.drag.borrow_mut().press_taken = true;
            claim(gesture);
        } else if n_press == 2 && kind == CANVAS_BLOCK_IMAGE {
            p.drag.borrow_mut().press_taken = true;
            canvas_page_open_crop(p, Some(&it));
        } else if n_press == 2 && label && !in_label {
            p.drag.borrow_mut().press_taken = true; // the press goes on to the label
            canvas_item_edit(&it); // type in the shape
        }
        return;
    }
    if !p.has_dir() {
        return;
    }
    if n_press == 2 {
        p.drag.borrow_mut().press_taken = true;
        claim(gesture);
        band_end(p, false);
        canvas_page_new_text_box(p, x as c_int, y as c_int, "");
        return;
    }
    // A single press is left to the drag gesture: a band may follow;
    // Shift keeps the selection, for a band adding to it
    if !shift_held(gesture) {
        canvas_page_deselect(p);
    }
}

fn on_motion(p: &CanvasPage, x: f64, y: f64) {
    p.pointer_in.set(true);
    p.pointer_x.set(x);
    p.pointer_y.set(y);
    // Over a line: a cursor on its stroke and its handles only
    let it = surface(p).pick(x, y, gtk::PickFlags::DEFAULT).as_ref().and_then(canvas_item_find);
    if let Some(it) = it {
        let i = it.borrow();
        if canvas_draw_is_line(Some(&i)) {
            canvas_line_update_cursor(Some(&i), x, y);
        }
    }
}

fn on_drop(p: &CanvasPage, value: &glib::Value, x: f64, y: f64) -> bool {
    let on_new_picture = |src: &str, x, y, w, h| {
        canvas_page_new_picture(p, src, x, y, w, h);
    };
    let dir = p.dir();
    canvas_media_drop_files(value, dir.as_deref(), x as c_int, y as c_int, CANVAS_NEW_OFFSET, Some(&on_new_picture))
}

/// A handler of the page, given the page while it lives
fn with(weak: &Weak<CanvasPage>, f: impl FnOnce(&CanvasPage)) {
    if let Some(p) = weak.upgrade() {
        f(&p);
    }
}

/// The pointer on the page: controllers added to the page surface
pub fn canvas_drag_attach(p: &CanvasPage) {
    adopt();
    let surface = surface(p);
    let drag = gtk::GestureDrag::new();
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let w = p.this.clone();
    drag.connect_drag_begin(move |g, x, y| with(&w, |p| on_drag_begin(p, g.upcast_ref(), x, y)));
    let w = p.this.clone();
    drag.connect_drag_update(move |g, dx, dy| with(&w, |p| on_drag_update(p, g, dx, dy)));
    let w = p.this.clone();
    drag.connect_drag_end(move |_, dx, dy| with(&w, |p| on_drag_end(p, dx, dy)));
    // Another gesture took the press (a double click): no band
    let w = p.this.clone();
    drag.connect_cancel(move |_, _| with(&w, |p| band_end(p, false)));
    surface.add_controller(drag.clone());

    // Clicks seen before the children and the drag, in one group with it:
    // the drag claiming a press on a block leaves the clicks counted, for a
    // double click on it
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let w = p.this.clone();
    click.connect_pressed(move |g, n, x, y| with(&w, |p| on_page_pressed(p, g.upcast_ref(), n, x, y)));
    surface.add_controller(click.clone());
    click.group_with(&drag);

    let motion = gtk::EventControllerMotion::new();
    let w = p.this.clone();
    motion.connect_motion(move |_, x, y| with(&w, |p| on_motion(p, x, y)));
    let w = p.this.clone();
    motion.connect_leave(move |_| with(&w, |p| p.pointer_in.set(false)));
    surface.add_controller(motion);

    let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
    let w = p.this.clone();
    drop.connect_drop(move |_, value, x, y| w.upgrade().is_some_and(|p| on_drop(&p, value, x, y)));
    surface.add_controller(drop);
}
