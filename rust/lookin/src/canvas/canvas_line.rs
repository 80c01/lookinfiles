//! Lines and arrows edited on the Canvas page (canvas/canvas_line.rs), as
//! in Excalidraw: picked on their stroke only, and, once selected, a handle
//! on each point to drag it and one in the middle of each segment to add a
//! point there.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::{canvas_points_xy, CanvasPoint};
use crate::canvas::canvas_draw::{canvas_draw_get_points, canvas_draw_is_line, canvas_draw_set_points};
use crate::canvas::canvas_geometry::{canvas_curve_distance, canvas_curve_point, CANVAS_LINE_HANDLE,
                                     CANVAS_LINE_MID_MIN};
use crate::canvas::canvas_item::canvas_item_find;
use crate::canvas::canvas_page_private::{CanvasItem, CANVAS_SELECTED_CLASS};
use gtk4 as gtk;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};

const HIT_SLACK: f64 = 6.0; // room around the stroke that still picks it
const PICK_MAX: c_int = 64; // lines skipped at most by one pick

/// (x, y) (page coordinates) is on the stroke of the line or arrow it
pub fn canvas_line_hits(it: Option<&CanvasItem>, x: f64, y: f64) -> bool {
    let (Some(i), Some(pts)) = (it, canvas_draw_get_points(it)) else {
        return false;
    };
    let d = canvas_curve_distance(&canvas_points_xy(&pts), x, y);
    let slack = i.stroke_width as f64 / 2.0 + HIT_SLACK;
    d <= slack.max(CANVAS_LINE_HANDLE as f64)
}

/// The widget under (x, y) on the page surface, as gtk_widget_pick(), but a
/// line or an arrow only where its stroke is
pub fn canvas_line_pick(surface: &gtk::Widget, x: f64, y: f64) -> Option<gtk::Widget> {
    let mut skipped: Vec<gtk::Widget> = Vec::new();
    let mut hit = None;
    for _ in 0..PICK_MAX {
        hit = surface.pick(x, y, gtk::PickFlags::DEFAULT);
        let item = hit.as_ref().and_then(canvas_item_find);
        let item = item.as_ref().map(|it| it.borrow());
        if !canvas_draw_is_line(item.as_deref()) || canvas_line_hits(item.as_deref(), x, y) {
            break;
        }
        if let Some(frame) = item.and_then(|i| i.frame_widget()) {
            frame.set_can_target(false);
            skipped.push(frame);
        }
        hit = None;
    }
    for w in skipped {
        w.set_can_target(true);
    }
    hit
}

/// Handle of the line or arrow it at (x, y): the index of a point, or with
/// middle true, of the segment whose middle it is; -1 when none
pub fn canvas_line_handle_at(it: Option<&CanvasItem>, x: f64, y: f64) -> (c_int, bool) {
    let Some(pts) = canvas_draw_get_points(it) else {
        return (-1, false);
    };
    let xy = canvas_points_xy(&pts);
    let n = pts.len();
    let mut best: c_int = -1;
    let mut best_mid = false;
    let mut best_d = CANVAS_LINE_HANDLE as f64;
    // The points first: an end wins over a middle close to it
    for i in 0..n {
        let d = (x - xy[2 * i]).hypot(y - xy[2 * i + 1]);
        if d <= best_d {
            best = i as c_int;
            best_d = d;
        }
    }
    if best < 0 {
        for i in 0..n.saturating_sub(1) {
            if (xy[2 * i + 2] - xy[2 * i]).hypot(xy[2 * i + 3] - xy[2 * i + 1]) < CANVAS_LINE_MID_MIN as f64 {
                continue;
            }
            let (mx, my) = canvas_curve_point(&xy, i as c_uint, 0.5).unwrap_or((0.0, 0.0));
            let d = (x - mx).hypot(y - my);
            if d <= best_d {
                best = i as c_int;
                best_mid = true;
                best_d = d;
            }
        }
    }
    (best, best_mid)
}

/// A new point in the middle of segment i; returns its index (-1: none)
pub fn canvas_line_insert_point(it: Option<&mut CanvasItem>, segment: c_uint) -> c_int {
    let Some(mut pts) = canvas_draw_get_points(it.as_deref()) else {
        return -1;
    };
    if segment as usize + 1 >= pts.len() {
        return -1;
    }
    let (x, y) = canvas_curve_point(&canvas_points_xy(&pts), segment, 0.5).unwrap_or((0.0, 0.0));
    pts.insert(segment as usize + 1, CanvasPoint { x, y });
    canvas_draw_set_points(it, &pts);
    segment as c_int + 1
}

/// Remove point i, not an end; false if there is none to remove
pub fn canvas_line_remove_point(it: Option<&mut CanvasItem>, i: c_uint) -> bool {
    let Some(mut pts) = canvas_draw_get_points(it.as_deref()) else {
        return false;
    };
    let inner = i > 0 && (i as usize) + 1 < pts.len();
    if inner {
        pts.remove(i as usize);
        canvas_draw_set_points(it, &pts);
    }
    inner
}

/// Pointer cursor over the line or arrow it at (x, y): on a handle, on the
/// stroke, or none away from it
pub fn canvas_line_update_cursor(it: Option<&CanvasItem>, x: f64, y: f64) {
    let Some(i) = it.filter(|i| canvas_draw_is_line(Some(i))) else {
        return;
    };
    let (Some(content), Some(frame)) = (i.content_widget(), i.frame_widget()) else {
        return;
    };
    let mut name = None;
    if i.locked == 0 {
        let selected = frame.has_focus() || frame.has_css_class(CANVAS_SELECTED_CLASS);
        if selected && canvas_line_handle_at(it, x, y).0 >= 0 {
            name = Some("pointer");
        } else if canvas_line_hits(it, x, y) {
            name = Some("move");
        }
    }
    content.set_cursor_from_name(name);
}
