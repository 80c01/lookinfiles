//! Lines and arrows edited on the Canvas page (canvas/canvas_line.rs), as
//! in Excalidraw: picked on their stroke only, and, once selected, a handle
//! on each point to drag it and one in the middle of each segment to add a
//! point there.

use crate::canvas::canvas_doc::{canvas_points_xy, CanvasPoint};
use crate::canvas::canvas_draw::{canvas_draw_get_points, canvas_draw_is_line, canvas_draw_set_points};
use crate::canvas::canvas_geometry::{canvas_curve_distance, canvas_curve_point};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_item::canvas_item_of;
use crate::glib::Gboolean;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

const HIT_SLACK: f64 = 6.0; // room around the stroke that still picks it
const PICK_MAX: c_int = 64; // lines skipped at most by one pick
use crate::canvas::canvas_geometry::{CANVAS_LINE_HANDLE, CANVAS_LINE_MID_MIN};

/// (x, y) (page coordinates) is on the stroke of the line or arrow it
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_line_hits(it: *const CanvasItem, x: f64, y: f64) -> Gboolean {
    let pts = canvas_draw_get_points(it);
    if pts.is_null() {
        return FALSE;
    }
    let d = canvas_curve_distance(&canvas_points_xy(crate::glib::array_items::<CanvasPoint>(pts.cast())), x, y);
    gl::g_array_unref(pts.cast());
    let slack = (*it).stroke_width as f64 / 2.0 + HIT_SLACK;
    (d <= slack.max(CANVAS_LINE_HANDLE as f64)) as Gboolean
}

/// The widget under (x, y) on the page surface, as gtk_widget_pick(), but a
/// line or an arrow only where its stroke is
///
/// # Safety
/// `surface` a widget.
pub unsafe extern "C" fn canvas_line_pick(surface: *mut gtk::GtkWidget, x: f64, y: f64) -> *mut gtk::GtkWidget {
    let mut skipped: Vec<*mut gtk::GtkWidget> = Vec::new();
    let mut hit = null_mut();
    for _ in 0..PICK_MAX {
        hit = gtk::gtk_widget_pick(surface, x, y, gtk::GTK_PICK_DEFAULT);
        let it = canvas_item_of(hit);
        if canvas_draw_is_line(it) == 0 || canvas_line_hits(it, x, y) != 0 {
            break;
        }
        gtk::gtk_widget_set_can_target((*it).frame, FALSE);
        skipped.push((*it).frame);
        hit = null_mut();
    }
    for w in skipped {
        gtk::gtk_widget_set_can_target(w, TRUE);
    }
    hit
}

/// Handle of the line or arrow it at (x, y): the index of a point, or with
/// *middle set, of the segment whose middle it is; -1 when none
///
/// # Safety
/// `it` NULL or an item, `middle` NULL or writable.
pub unsafe extern "C" fn canvas_line_handle_at(it: *const CanvasItem, x: f64, y: f64, middle: *mut Gboolean) -> c_int {
    if !middle.is_null() {
        *middle = FALSE;
    }
    let pts = canvas_draw_get_points(it);
    if pts.is_null() {
        return -1;
    }
    let n = (*pts).len;
    let xy = std::slice::from_raw_parts((*pts).data as *const f64, 2 * n as usize);
    let mut best: c_int = -1;
    let mut best_mid = FALSE;
    let mut best_d = CANVAS_LINE_HANDLE as f64;
    // The points first: an end wins over a middle close to it
    for i in 0..n as usize {
        let d = (x - xy[2 * i]).hypot(y - xy[2 * i + 1]);
        if d <= best_d {
            best = i as c_int;
            best_d = d;
        }
    }
    if best < 0 {
        for i in 0..(n as usize).saturating_sub(1) {
            if (xy[2 * i + 2] - xy[2 * i]).hypot(xy[2 * i + 3] - xy[2 * i + 1]) < CANVAS_LINE_MID_MIN as f64 {
                continue;
            }
            let (mx, my) = canvas_curve_point(xy, i as c_uint, 0.5).unwrap_or((0.0, 0.0));
            let d = (x - mx).hypot(y - my);
            if d <= best_d {
                best = i as c_int;
                best_mid = TRUE;
                best_d = d;
            }
        }
    }
    gl::g_array_unref(pts.cast());
    if !middle.is_null() {
        *middle = best_mid;
    }
    best
}

/// A new point in the middle of segment i; returns its index (-1: none)
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_line_insert_point(it: *mut CanvasItem, segment: c_uint) -> c_int {
    let pts = canvas_draw_get_points(it);
    if pts.is_null() {
        return -1;
    }
    if segment as u64 + 1 >= (*pts).len as u64 {
        gl::g_array_unref(pts.cast());
        return -1;
    }
    let (x, y) = canvas_curve_point(&canvas_points_xy(crate::glib::array_items::<CanvasPoint>(pts.cast())), segment, 0.5).unwrap_or((0.0, 0.0));
    let mid = CanvasPoint { x, y };
    gl::g_array_insert_vals(pts.cast(), segment + 1, (&mid as *const CanvasPoint).cast(), 1);
    canvas_draw_set_points(it, pts);
    gl::g_array_unref(pts.cast());
    segment as c_int + 1
}

/// Remove point i, not an end; FALSE if there is none to remove
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_line_remove_point(it: *mut CanvasItem, i: c_uint) -> Gboolean {
    let pts = canvas_draw_get_points(it);
    if pts.is_null() {
        return FALSE;
    }
    let inner = i > 0 && i as u64 + 1 < (*pts).len as u64;
    if inner {
        gl::g_array_remove_index(pts.cast(), i);
        canvas_draw_set_points(it, pts);
    }
    gl::g_array_unref(pts.cast());
    inner as Gboolean
}

/// Pointer cursor over the line or arrow it at (x, y): on a handle, on the
/// stroke, or none away from it
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_line_update_cursor(it: *mut CanvasItem, x: f64, y: f64) {
    if canvas_draw_is_line(it) == 0 || (*it).content.is_null() {
        return;
    }
    let mut name: *const c_char = std::ptr::null();
    if (*it).locked == 0 {
        let selected = gtk::gtk_widget_has_focus((*it).frame) != 0
            || gtk::gtk_widget_has_css_class((*it).frame, CANVAS_SELECTED_CLASS.as_ptr()) != 0;
        if selected && canvas_line_handle_at(it, x, y, null_mut()) >= 0 {
            name = c"pointer".as_ptr();
        } else if canvas_line_hits(it, x, y) != 0 {
            name = c"move".as_ptr();
        }
    }
    gtk::gtk_widget_set_cursor_from_name((*it).content, name);
}
