//! The pointer on the Canvas page (canvas/canvas_drag.rs): the drawing
//! tools, moving and resizing blocks with snapping, clicks on the page, the
//! pointer position and dropped image files. Controllers added to the page
//! surface.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_bind::{canvas_bind_attach, canvas_bind_attach_end, canvas_bind_follow,
                                 canvas_bind_release};
use crate::canvas::canvas_doc::CanvasPoint;
use crate::canvas::canvas_draw::{canvas_draw_add_point, canvas_draw_finish, canvas_draw_get_points,
                                 canvas_draw_is_line, canvas_draw_set_points, canvas_draw_update};
use crate::canvas::canvas_geometry::{canvas_drag_box, canvas_resize_box, canvas_snap_angle, canvas_snap_box,
                                     CanvasRect};
use crate::canvas::canvas_item::{canvas_item_edit, canvas_item_in_label, canvas_item_is_grip, canvas_item_of,
                                 canvas_item_of_widget, canvas_item_place, canvas_item_resize_side,
                                 canvas_item_select};
use crate::canvas::canvas_line::{canvas_line_handle_at, canvas_line_insert_point, canvas_line_pick,
                                 canvas_line_remove_point, canvas_line_update_cursor};
use crate::canvas::canvas_media::canvas_media_drop_files;
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rotate::{canvas_rotate_drag, canvas_rotate_handle_at};
use crate::canvas::canvas_toolbar::{canvas_tool_draws, canvas_tool_shape};
use crate::canvas::canvas_page::*;
use crate::glib::Gboolean;
use crate::gtk_glue::{adopt, borrow_c};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gesture = gtk::GtkGesture;

const BAND_THRESHOLD: f64 = 4.0; // pointer moves before a press on the page draws a band
use crate::canvas::canvas_geometry::CANVAS_DEFAULT_GRID;
const RECT_SIZE: c_uint = std::mem::size_of::<CanvasRect>() as c_uint;

unsafe fn shift_held(gesture: *mut Gesture) -> bool {
    gtk::gtk_event_controller_get_current_event_state(gesture.cast()) & gdk::GDK_SHIFT_MASK != 0
}

unsafe fn claim(gesture: *mut Gesture) {
    gtk::gtk_gesture_set_state(gesture, gtk::GTK_EVENT_SEQUENCE_CLAIMED);
}

unsafe fn deny(gesture: *mut Gesture) {
    gtk::gtk_gesture_set_state(gesture, gtk::GTK_EVENT_SEQUENCE_DENIED);
}

unsafe fn clear_string(s: &mut *mut c_char) {
    gl::g_free((*s).cast());
    *s = null_mut();
}

/// The page's surface
///
/// # Safety
/// `p` the page, with its surface.
unsafe fn surface(p: *mut CanvasPage) -> gtk4::Widget {
    gtk4::glib::translate::from_glib_none((*p).surface)
}

/// The block under (x, y) on the page, a line only on its stroke, and the
/// widget picked
///
/// # Safety
/// `p` the page, with its surface.
unsafe fn pick_item(p: *mut CanvasPage, x: f64, y: f64) -> (*mut CanvasItem, *mut Widget) {
    match canvas_line_pick(&surface(p), x, y) {
        Some(hit) => (canvas_item_of_widget(&hit), gtk4::glib::object::ObjectType::as_ptr(&hit)),
        None => (null_mut(), null_mut()),
    }
}

// --- Tools -----------------------------------------------------------------

/// Eraser: remove the block under (x, y)
unsafe fn erase_at(p: *mut CanvasPage, x: f64, y: f64) {
    let it = pick_item(p, x, y).0;
    if it.is_null() || (*it).locked != 0 {
        return;
    }
    canvas_page_remove_item(it);
    canvas_page_update_extent(p);
}

/// A press on the page with another tool than Select: start a shape, place
/// a text box or a table, erase
unsafe fn tool_begin(p: *mut CanvasPage, x: f64, y: f64) {
    if canvas_tool_draws((*p).tool) != 0 {
        let it = canvas_page_new_shape(p, x as c_int, y as c_int, MIN_SHAPE_SIZE, MIN_SHAPE_SIZE,
                                       canvas_tool_shape((*p).tool));
        (*p).draw_item = it;
        (*p).draw_x0 = x;
        (*p).draw_y0 = y;
        if (*p).tool == CANVAS_TOOL_PENCIL {
            canvas_draw_add_point(it.as_mut(), x, y);
        } else {
            canvas_draw_update(it.as_mut(), x, y, x, y, false);
        }
    } else if (*p).tool == CANVAS_TOOL_TEXT {
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        canvas_page_new_text_box(p, x as c_int, y as c_int, c"".as_ptr());
    } else if (*p).tool == CANVAS_TOOL_TABLE {
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        canvas_page_new_table(p, x as c_int, y as c_int, 3, 3);
    } else if (*p).tool == CANVAS_TOOL_ERASER {
        (*p).erasing = TRUE;
        erase_at(p, x, y);
    }
}

unsafe fn tool_update(p: *mut CanvasPage, gesture: *mut Gesture, x: f64, y: f64) {
    if (*p).erasing != 0 {
        erase_at(p, x, y);
    } else if !(*p).draw_item.is_null() && (*p).tool == CANVAS_TOOL_PENCIL {
        canvas_draw_add_point((*p).draw_item.as_mut(), x, y);
    } else if !(*p).draw_item.is_null() {
        canvas_draw_update((*p).draw_item.as_mut(), (*p).draw_x0, (*p).draw_y0, x, y, shift_held(gesture));
    }
}

unsafe fn tool_end(p: *mut CanvasPage) {
    (*p).erasing = FALSE;
    let it = (*p).draw_item;
    if it.is_null() {
        return;
    }
    (*p).draw_item = null_mut();
    canvas_draw_finish(it.as_mut());
    if canvas_draw_is_line(it.as_ref()) {
        canvas_bind_attach(&surface(p), &mut *it);
    }
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    // The pencil stays, to go on drawing; the other tools give the new
    // shape to Select
    if (*p).tool != CANVAS_TOOL_PENCIL {
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    }
    canvas_item_select(it);
}

// --- Drag and magnetism ----------------------------------------------------

/// Rubber band: a box drawn on the page while the pointer is dragged
unsafe fn band_update(p: *mut CanvasPage, x: f64, y: f64) {
    if (*p).band.is_null() {
        (*p).band = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
        gtk::gtk_widget_add_css_class((*p).band, c"canvas-band".as_ptr());
        gtk::gtk_widget_set_can_target((*p).band, FALSE);
        gtk::gtk_fixed_put((*p).surface.cast(), (*p).band, (*p).band_x0, (*p).band_y0);
    }
    (*p).band_x1 = if x > 0.0 { x } else { 0.0 };
    (*p).band_y1 = if y > 0.0 { y } else { 0.0 };
    let r = canvas_drag_box((*p).band_x0, (*p).band_y0, (*p).band_x1, (*p).band_y1, false);
    gtk::gtk_fixed_move((*p).surface.cast(), (*p).band, r.x as f64, r.y as f64);
    gtk::gtk_widget_set_size_request((*p).band, r.w.max(1), r.h.max(1));
}

/// Drop the band; select what it holds (select)
unsafe fn band_end(p: *mut CanvasPage, select: bool) {
    (*p).band_pending = FALSE;
    if (*p).band.is_null() {
        return;
    }
    let r = canvas_drag_box((*p).band_x0, (*p).band_y0, (*p).band_x1, (*p).band_y1, false);
    gtk::gtk_fixed_remove((*p).surface.cast(), (*p).band);
    (*p).band = null_mut();
    if select {
        canvas_page_select_box(p, r.x, r.y, r.w, r.h, (*p).band_extend);
    }
}

unsafe fn group_clear(p: *mut CanvasPage) {
    if !(*p).drag_group.is_null() {
        gl::g_ptr_array_unref((*p).drag_group.cast());
        (*p).drag_group = null_mut();
    }
    if !(*p).drag_starts.is_null() {
        gl::g_array_unref((*p).drag_starts.cast());
        (*p).drag_starts = null_mut();
    }
}

/// A move of a selected block takes the other selected blocks along
unsafe fn group_begin(p: *mut CanvasPage, it: *mut CanvasItem) {
    group_clear(p);
    (*p).drag_group = if canvas_page_is_selected(p, it) != 0 {
        canvas_page_selected_movable(p)
    } else {
        gl::g_ptr_array_new().cast()
    };
    // A block of a group holding a locked block does not move
    if (*(*p).drag_group).len == 0 && (*it).group <= 0 {
        gl::g_ptr_array_add((*p).drag_group.cast(), it.cast());
    }
    (*p).drag_starts = gl::g_array_new(FALSE, FALSE, RECT_SIZE).cast();
    for i in 0..(*(*p).drag_group).len {
        let m = ptr_index::<CanvasItem>((*p).drag_group, i);
        let mut r = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_page_item_box(m, &mut r.x, &mut r.y, &mut r.w, &mut r.h);
        gl::g_array_append_vals((*p).drag_starts.cast(), (&r as *const CanvasRect).cast(), 1);
    }
}

// --- Points of a line ------------------------------------------------------

/// it is the only block selected: its points can be dragged
unsafe fn selected_alone(p: *mut CanvasPage, it: *mut CanvasItem) -> bool {
    let sel = canvas_page_selected(p);
    let alone = (*sel).len == 1 && ptr_index::<CanvasItem>(sel, 0) == it;
    gl::g_ptr_array_unref(sel.cast());
    alone
}

/// A press on a handle of the selected line it: drag that point, or a new
/// one made in the middle of a segment. FALSE when (x, y) is no handle.
unsafe fn point_begin(p: *mut CanvasPage, it: *mut CanvasItem, x: f64, y: f64) -> bool {
    if !canvas_draw_is_line(it.as_ref()) || !selected_alone(p, it) {
        return false;
    }
    let (mut index, middle) = canvas_line_handle_at(it.as_ref(), x, y);
    if index < 0 {
        return false;
    }
    gl::g_free((*p).drag_before.cast());
    (*p).drag_before = canvas_page_state(p);
    if middle {
        index = canvas_line_insert_point(it.as_mut(), index as c_uint);
    }
    if index < 0 {
        return false;
    }
    (*p).drag_item = it;
    (*p).drag_resize = FALSE;
    (*p).drag_point = index;
    (*p).drag_point_added = middle as Gboolean;
    (*p).drag_points = canvas_draw_get_points(it.as_ref()).map_or(null_mut(), |v| crate::glib::array_from(&v));
    !(*p).drag_points.is_null()
}

unsafe fn point_update(p: *mut CanvasPage, gesture: *mut Gesture, dx: f64, dy: f64) {
    let it = (*p).drag_item;
    let mut pts = crate::glib::array_items::<CanvasPoint>((*p).drag_points).to_vec();
    let n = pts.len() as c_uint;
    let i = (*p).drag_point as c_uint;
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
    // A dragged end lets go of its block (bound again on release)
    if dx != 0.0 || dy != 0.0 {
        if i == 0 {
            (*it).start_id = 0;
        }
        if i == n - 1 {
            (*it).end_id = 0;
        }
    }
    canvas_draw_set_points(it.as_mut(), &pts);
    canvas_bind_follow(&surface(p));
}

unsafe fn point_end(p: *mut CanvasPage, dx: f64, dy: f64) {
    let it = (*p).drag_item;
    let n = (*(*p).drag_points).len;
    let i = (*p).drag_point as c_uint;
    // The point clicked or dragged becomes the active one (Delete removes it)
    (*it).active_point = if (*p).drag_point_added != 0 && dx == 0.0 && dy == 0.0 { -1 } else { i as c_int };
    gtk::gtk_widget_queue_draw((*it).content);
    if dx != 0.0 || dy != 0.0 {
        if i == 0 || i == n - 1 {
            canvas_bind_attach_end(&surface(p), &mut *it, i == n - 1);
        }
        if let Some(s) = crate::glib::cstr((*p).drag_before) {
        (*(*p).history).push(s);
    }
        canvas_page_update_extent(p);
        canvas_page_schedule_save(p);
    } else if (*p).drag_point_added != 0 {
        // A click on a segment middle, no drag: no new point
        canvas_line_remove_point(it.as_mut(), i);
    }
    gl::g_array_unref((*p).drag_points.cast());
    (*p).drag_points = null_mut();
    (*p).drag_item = null_mut();
    clear_string(&mut (*p).drag_before);
}

/// Remove point index (not an end) of the line or arrow it, selected
/// alone, with undo; FALSE when it cannot
///
/// # Safety
/// `p` the page, `it` NULL or an item.
pub unsafe extern "C" fn canvas_drag_remove_point(p: *mut CanvasPage, it: *mut CanvasItem, index: c_uint)
                                                  -> Gboolean {
    if !canvas_draw_is_line(it.as_ref()) || (*it).locked != 0 || !selected_alone(p, it) {
        return FALSE;
    }
    let before = canvas_page_state(p);
    if !canvas_line_remove_point(it.as_mut(), index) {
        gl::g_free(before.cast());
        return FALSE;
    }
    // The drag of the point the press began ends here: moved a little
    // further, it would bring the old points back
    if (*p).drag_item == it && !(*p).drag_points.is_null() {
        gl::g_array_unref((*p).drag_points.cast());
        (*p).drag_points = null_mut();
        clear_string(&mut (*p).drag_before);
        (*p).drag_item = null_mut();
    }
    (*it).active_point = -1;
    gtk::gtk_widget_queue_draw((*it).content);
    if let Some(s) = crate::glib::cstr(before) {
        (*(*p).history).push(s);
    }
    canvas_bind_follow(&surface(p));
    canvas_page_update_extent(p);
    canvas_page_schedule_save(p);
    TRUE
}

/// A double click on a point between the ends of the selected line it
/// removes it
unsafe fn point_remove_at(p: *mut CanvasPage, it: *mut CanvasItem, x: f64, y: f64) -> bool {
    if !canvas_draw_is_line(it.as_ref()) {
        return false;
    }
    let (index, middle) = canvas_line_handle_at(it.as_ref(), x, y);
    if index <= 0 || middle {
        return false;
    }
    canvas_drag_remove_point(p, it, index as c_uint) != 0
}


unsafe extern "C" fn on_drag_begin(gesture: *mut gtk::GtkGestureDrag, x: f64, y: f64, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    let gesture: *mut Gesture = gesture.cast();
    if (*p).press_taken != 0 {
        (*p).press_taken = FALSE;
        return;
    }
    if (*p).tool != CANVAS_TOOL_SELECT {
        if (*p).dir.is_null() {
            return;
        }
        claim(gesture);
        tool_begin(p, x, y);
        return;
    }
    // The handle above the selected shape: turn it
    let turned = canvas_rotate_handle_at((*p).rotate.cast(), x, y);
    if !turned.is_null() {
        claim(gesture);
        gl::g_free((*p).drag_before.cast());
        (*p).drag_before = canvas_page_state(p);
        (*p).drag_item = turned;
        (*p).drag_resize = FALSE;
        (*p).drag_rotate = TRUE;
        (*p).drag_angle = (*turned).angle;
        return;
    }
    let (it, hit) = pick_item(p, x, y);
    let shift = shift_held(gesture);
    // The empty page: a band once the pointer moves (a click deselects, a
    // double click adds a text box: on_page_pressed())
    if it.is_null() {
        if (*p).dir.is_null() {
            return;
        }
        (*p).band_pending = TRUE;
        (*p).band_extend = shift as Gboolean;
        (*p).band_x0 = x;
        (*p).band_y0 = y;
        return;
    }
    // Typing in a shape's label: the pointer is for its text
    if canvas_item_in_label(it, hit) != 0 {
        deny(gesture);
        return;
    }
    // Shift+click on a block: add it to the selection, or take it out
    if shift {
        claim(gesture);
        canvas_page_select_toggle(p, it);
        return;
    }
    // A locked block: selected, never moved or resized (its text still
    // edited: a text box or table is selected from its grip or border, so
    // it can be unlocked)
    if (*it).locked != 0 {
        deny(gesture);
        let mut edge = hit == (*it).frame;
        let mut w = hit;
        while !w.is_null() && w != (*it).frame {
            if canvas_item_is_grip(&borrow_c(w)) || canvas_item_resize_side(w, null_mut(), null_mut()) != 0 {
                edge = true;
            }
            w = gtk::gtk_widget_get_parent(w);
        }
        if edge || ((*it).kind != CANVAS_BLOCK_TEXT && (*it).kind != CANVAS_BLOCK_TABLE) {
            canvas_item_select(it);
        }
        return;
    }
    // A handle of the selected line: drag that point
    if point_begin(p, it, x, y) {
        claim(gesture);
        return;
    }
    if (*it).active_point >= 0 {
        (*it).active_point = -1;
        gtk::gtk_widget_queue_draw((*it).content);
    }
    let (mut grip, mut corner) = (false, false);
    let (mut sx, mut sy) = (1, 1);
    let mut w = hit;
    while !w.is_null() && w != (*it).frame {
        if canvas_item_is_grip(&borrow_c(w)) {
            grip = true;
        }
        if canvas_item_resize_side(w, &mut sx, &mut sy) != 0 {
            corner = true;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    let move_ = grip || (((*it).kind == CANVAS_BLOCK_IMAGE || (*it).kind == CANVAS_BLOCK_SHAPE) && !corner);
    if !move_ && !corner {
        deny(gesture);
        return;
    }
    claim(gesture);
    gl::g_free((*p).drag_before.cast());
    (*p).drag_before = canvas_page_state(p);
    (*p).drag_item = it;
    (*p).drag_resize = corner as Gboolean;
    (*p).drag_sx = sx;
    (*p).drag_sy = sy;
    (*p).drag_x = (*it).x;
    (*p).drag_y = (*it).y;
    (*p).drag_w = if (*it).kind == CANVAS_BLOCK_TEXT || (*it).kind == CANVAS_BLOCK_TABLE {
        (*it).w.max(gtk::gtk_widget_get_width((*it).frame))
    } else {
        (*it).w
    };
    (*p).drag_h = (*it).h;
    // Selected first: a block of a group brings its group along
    canvas_item_select(it);
    if !corner {
        group_begin(p, it);
    }
}

/// Move the dragged blocks by (dx, dy), their box snapped to the grid and
/// to the other blocks
unsafe fn group_move(p: *mut CanvasPage, dx: f64, dy: f64) {
    let group = (*p).drag_group;
    let starts = (*p).drag_starts;
    if (*group).len == 0 {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (c_int::MAX, c_int::MAX, c_int::MIN, c_int::MIN);
    for i in 0..(*starts).len {
        let r = *index::<CanvasRect>(starts, i);
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    let mut new_x = x0 + dx as c_int;
    let mut new_y = y0 + dy as c_int;

    let mut others: Vec<CanvasRect> = Vec::new();
    let mut c = gtk::gtk_widget_get_first_child((*p).surface);
    while !c.is_null() {
        let o = canvas_item_of(c);
        let in_group = !o.is_null() && (0..(*group).len).any(|i| ptr_index::<CanvasItem>(group, i) == o);
        if !o.is_null() && !in_group {
            others.push(CanvasRect { x: (*o).x, y: (*o).y, w: (*o).w, h: (*o).h.max(gtk::gtk_widget_get_height((*o).frame)) });
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    canvas_snap_box(&mut new_x, &mut new_y, x1 - x0, y1 - y0, &others, (*p).snap_grid != 0, CANVAS_DEFAULT_GRID);

    // The blocks keep their places relative to each other at the page edge
    new_x = new_x.max(0);
    new_y = new_y.max(0);
    for i in 0..(*group).len {
        let m = ptr_index::<CanvasItem>(group, i);
        let r = *index::<CanvasRect>(starts, i);
        (*m).x = r.x + new_x - x0;
        (*m).y = r.y + new_y - y0;
        canvas_item_place(m);
    }
    // Lines moved without their blocks let go of them; the others follow
    if dx != 0.0 || dy != 0.0 {
        canvas_bind_release(group);
    }
    canvas_bind_follow(&surface(p));
}

unsafe extern "C" fn on_drag_update(gesture: *mut gtk::GtkGestureDrag, dx: f64, dy: f64, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    let (mut x0, mut y0) = (0.0, 0.0);
    gtk::gtk_gesture_drag_get_start_point(gesture, &mut x0, &mut y0);
    let gesture: *mut Gesture = gesture.cast();
    if !(*p).draw_item.is_null() || (*p).erasing != 0 {
        tool_update(p, gesture, x0 + dx, y0 + dy);
        return;
    }
    if (*p).band_pending != 0 {
        if (*p).band.is_null() && dx.abs() < BAND_THRESHOLD && dy.abs() < BAND_THRESHOLD {
            return;
        }
        claim(gesture);
        band_update(p, x0 + dx, y0 + dy);
        return;
    }
    let it = (*p).drag_item;
    if it.is_null() {
        return;
    }
    if !(*p).drag_points.is_null() {
        point_update(p, gesture, dx, dy);
        return;
    }
    if (*p).drag_rotate != 0 {
        canvas_rotate_drag(it, x0 + dx, y0 + dy, shift_held(gesture) as Gboolean);
        canvas_bind_follow(&surface(p));
        return;
    }
    if (*p).drag_resize == 0 {
        group_move(p, dx, dy);
        return;
    }
    // Shift on a shape: it keeps its proportions
    let keep = shift_held(gesture);
    if (*it).kind == CANVAS_BLOCK_TEXT || (*it).kind == CANVAS_BLOCK_TABLE {
        (*it).w = ((*p).drag_w + dx as c_int).max(MIN_TEXT_WIDTH);
    } else if (*it).kind == CANVAS_BLOCK_SHAPE {
        // By any corner or side, the opposite one kept in place (turned:
        // the pointer moves along its sides)
        let start = CanvasRect { x: (*p).drag_x, y: (*p).drag_y, w: (*p).drag_w, h: (*p).drag_h };
        let mut r = canvas_resize_box(&start, (*it).angle, (*p).drag_sx, (*p).drag_sy, dx, dy, MIN_SHAPE_SIZE, keep);
        if (*it).angle == 0.0 {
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
        (*it).x = r.x;
        (*it).y = r.y;
        (*it).w = r.w;
        (*it).h = r.h;
    } else {
        (*it).w = ((*p).drag_w + dx as c_int).max(MIN_IMAGE_SIZE);
        (*it).h = (((*it).w as f64 / (*it).aspect) as c_int).max(MIN_IMAGE_SIZE);
    }
    canvas_item_place(it);
    if canvas_draw_is_line(it.as_ref()) && (dx != 0.0 || dy != 0.0) {
        (*it).start_id = 0;
        (*it).end_id = 0;
    }
    canvas_bind_follow(&surface(p));
}

unsafe extern "C" fn on_drag_end(_gesture: *mut gtk::GtkGestureDrag, dx: f64, dy: f64, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    if !(*p).draw_item.is_null() || (*p).erasing != 0 {
        tool_end(p);
        return;
    }
    if (*p).band_pending != 0 {
        band_end(p, true);
        return;
    }
    if (*p).drag_item.is_null() {
        return;
    }
    if !(*p).drag_points.is_null() {
        point_end(p, dx, dy);
        return;
    }
    if (*p).drag_rotate != 0 {
        let it = (*p).drag_item;
        (*p).drag_rotate = FALSE;
        (*p).drag_item = null_mut();
        if (*it).angle != (*p).drag_angle {
            if let Some(s) = crate::glib::cstr((*p).drag_before) {
        (*(*p).history).push(s);
    }
            canvas_page_update_extent(p);
            canvas_page_schedule_save(p);
        }
        clear_string(&mut (*p).drag_before);
        return;
    }
    if dx != 0.0 || dy != 0.0 {
        if let Some(s) = crate::glib::cstr((*p).drag_before) {
        (*(*p).history).push(s);
    }
        canvas_page_update_extent(p);
        canvas_page_schedule_save(p);
    } else if (*p).drag_resize == 0 {
        // A click on a selected block, no move: that block alone, with
        // its group
        canvas_page_select_alone(p, (*p).drag_item);
    }
    (*p).drag_item = null_mut();
    group_clear(p);
    clear_string(&mut (*p).drag_before);
}

/// Another gesture took the press (a double click): no band
unsafe extern "C" fn on_drag_cancel(_gesture: *mut Gesture, _sequence: *mut c_void, data: *mut c_void) {
    band_end(data.cast(), false);
}

// --- Clicks, pointer and drops ---------------------------------------------

unsafe extern "C" fn on_page_pressed(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64,
                                     data: *mut c_void) {
    let p = data as *mut CanvasPage;
    let gesture: *mut Gesture = gesture.cast();
    if (*p).tool != CANVAS_TOOL_SELECT {
        return; // the tool took the press
    }
    if !canvas_rotate_handle_at((*p).rotate.cast(), x, y).is_null() {
        return; // the drag turns the shape
    }
    let (it, hit) = pick_item(p, x, y);
    if !it.is_null() {
        if n_press == 2 && point_remove_at(p, it, x, y) {
            (*p).press_taken = TRUE;
            claim(gesture);
        } else if n_press == 2 && (*it).kind == CANVAS_BLOCK_IMAGE {
            (*p).press_taken = TRUE;
            canvas_page_open_crop(p, it);
        } else if n_press == 2 && (*it).label.is_some() && canvas_item_in_label(it, hit) == 0 {
            (*p).press_taken = TRUE; // the press goes on to the label
            canvas_item_edit(it); // type in the shape
        }
        return;
    }
    if (*p).dir.is_null() {
        return;
    }
    if n_press == 2 {
        (*p).press_taken = TRUE;
        claim(gesture);
        band_end(p, false);
        canvas_page_new_text_box(p, x as c_int, y as c_int, c"".as_ptr());
        return;
    }
    // A single press is left to the drag gesture: a band may follow;
    // Shift keeps the selection, for a band adding to it
    if !shift_held(gesture) {
        canvas_page_deselect(p);
    }
}

unsafe extern "C" fn on_motion(_ctrl: *mut c_void, x: f64, y: f64, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    (*p).pointer_in = TRUE;
    (*p).pointer_x = x;
    (*p).pointer_y = y;
    // Over a line: a cursor on its stroke and its handles only
    let it = canvas_item_of(gtk::gtk_widget_pick((*p).surface, x, y, gtk::GTK_PICK_DEFAULT));
    if canvas_draw_is_line(it.as_ref()) {
        canvas_line_update_cursor(it.as_ref(), x, y);
    }
}

unsafe extern "C" fn on_leave(_ctrl: *mut c_void, data: *mut c_void) {
    (*(data as *mut CanvasPage)).pointer_in = FALSE;
}

unsafe extern "C" fn on_drop(_target: *mut gtk::GtkDropTarget, value: *const gobject::GValue, x: f64, y: f64,
                             data: *mut c_void) -> Gboolean {
    let p = data as *mut CanvasPage;
    let on_new_picture = |src: &str, x, y, w, h| {
        let src = crate::glib::cstring(src.as_bytes());
        canvas_page_new_picture(p, src.as_ptr(), x, y, w, h);
    };
    let dir = (!(*p).dir.is_null()).then(|| c_path((*p).dir));
    // SAFETY: GTK hands a live GValue (a GValue is a glib::Value)
    let value = gtk4::glib::Value::from_glib_ptr_borrow(value);
    canvas_media_drop_files(value, dir.as_deref(), x as c_int, y as c_int, CANVAS_NEW_OFFSET, Some(&on_new_picture))
        as Gboolean
}

/// The pointer on the page: controllers added to the page surface
///
/// # Safety
/// `p` the page, with its surface.
pub unsafe extern "C" fn canvas_drag_attach(p: *mut CanvasPage) {
    adopt();
    let drag = gtk::gtk_gesture_drag_new();
    gtk::gtk_event_controller_set_propagation_phase(drag.cast(), gtk::GTK_PHASE_CAPTURE);
    type Drag = unsafe extern "C" fn(*mut gtk::GtkGestureDrag, f64, f64, *mut c_void);
    connect(drag.cast(), c"drag-begin", on_drag_begin as Drag, p.cast());
    connect(drag.cast(), c"drag-update", on_drag_update as Drag, p.cast());
    connect(drag.cast(), c"drag-end", on_drag_end as Drag, p.cast());
    type Cancel = unsafe extern "C" fn(*mut Gesture, *mut c_void, *mut c_void);
    connect(drag.cast(), c"cancel", on_drag_cancel as Cancel, p.cast());
    gtk::gtk_widget_add_controller((*p).surface, drag.cast());

    // Clicks seen before the children and the drag, in one group with it:
    // the drag claiming a press on a block leaves the clicks counted, for a
    // double click on it
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
    connect(click.cast(), c"pressed", on_page_pressed as Pressed, p.cast());
    gtk::gtk_widget_add_controller((*p).surface, click.cast());
    gtk::gtk_gesture_group(click.cast(), drag.cast());

    let motion = gtk::gtk_event_controller_motion_new();
    type Motion = unsafe extern "C" fn(*mut c_void, f64, f64, *mut c_void);
    connect(motion.cast(), c"motion", on_motion as Motion, p.cast());
    type Leave = unsafe extern "C" fn(*mut c_void, *mut c_void);
    connect(motion.cast(), c"leave", on_leave as Leave, p.cast());
    gtk::gtk_widget_add_controller((*p).surface, motion);

    let drop = gtk::gtk_drop_target_new(gdk::gdk_file_list_get_type(), gdk::GDK_ACTION_COPY);
    type Drop = unsafe extern "C" fn(*mut gtk::GtkDropTarget, *const gobject::GValue, f64, f64, *mut c_void)
                                     -> Gboolean;
    connect(drop.cast(), c"drop", on_drop as Drop, p.cast());
    gtk::gtk_widget_add_controller((*p).surface, drop.cast());
}
