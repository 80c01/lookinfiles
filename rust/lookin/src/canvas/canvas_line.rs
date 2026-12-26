//! Lines and arrows edited on the Canvas page (canvas/canvas_line.rs), as
//! in Excalidraw: picked on their stroke only, and, once selected, a handle
//! on each point to drag it and one in the middle of each segment to add a
//! point there.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::{canvas_points_xy, CanvasPoint};
use crate::canvas::canvas_geometry::{
    canvas_curve_distance, canvas_curve_point, CANVAS_LINE_HANDLE, CANVAS_LINE_MID_MIN,
};
use crate::canvas::canvas_page_private::CanvasItemRef;
use crate::canvas::canvas_page_private::{CanvasItem, CANVAS_SELECTED_CLASS};
use gtk4 as gtk;
use gtk4::prelude::*;

const HIT_SLACK: f64 = 6.0; // room around the stroke that still picks it
const PICK_MAX: i32 = 64; // lines skipped at most by one pick

impl CanvasItem {
    /// (x, y) (page coordinates) is on the stroke of the line or arrow it
    pub fn line_hits(&self, x: f64, y: f64) -> bool {
        let Some(pts) = self.line_points() else {
            return false;
        };
        let d = canvas_curve_distance(&canvas_points_xy(&pts), x, y);
        let slack = self.stroke_width as f64 / 2.0 + HIT_SLACK;
        d <= slack.max(CANVAS_LINE_HANDLE as f64)
    }
}

/// The widget under (x, y) on the page surface, as gtk_widget_pick(), but a
/// line or an arrow only where its stroke is
pub fn canvas_line_pick(surface: &gtk::Widget, x: f64, y: f64) -> Option<gtk::Widget> {
    let mut skipped: Vec<gtk::Widget> = Vec::new();
    let mut hit = None;
    for _ in 0..PICK_MAX {
        hit = surface.pick(x, y, gtk::PickFlags::DEFAULT);
        let item = hit.as_ref().and_then(CanvasItemRef::find);
        let item = item.as_ref().map(|it| it.borrow());
        if item.as_ref().is_none_or(|i| !i.is_line() || i.line_hits(x, y)) {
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

impl CanvasItem {
    /// Handle of the line or arrow it at (x, y): the index of a point, or with
    /// middle true, of the segment whose middle it is; -1 when none
    pub fn line_handle_at(&self, x: f64, y: f64) -> (i32, bool) {
        let Some(pts) = self.line_points() else {
            return (-1, false);
        };
        let xy = canvas_points_xy(&pts);
        let n = pts.len();
        let mut best: i32 = -1;
        let mut best_mid = false;
        let mut best_d = CANVAS_LINE_HANDLE as f64;
        // The points first: an end wins over a middle close to it
        for i in 0..n {
            let d = (x - xy[2 * i]).hypot(y - xy[2 * i + 1]);
            if d <= best_d {
                best = i as i32;
                best_d = d;
            }
        }
        if best < 0 {
            for i in 0..n.saturating_sub(1) {
                if (xy[2 * i + 2] - xy[2 * i]).hypot(xy[2 * i + 3] - xy[2 * i + 1]) < CANVAS_LINE_MID_MIN as f64 {
                    continue;
                }
                let (mx, my) = canvas_curve_point(&xy, i as u32, 0.5).unwrap_or((0.0, 0.0));
                let d = (x - mx).hypot(y - my);
                if d <= best_d {
                    best = i as i32;
                    best_mid = true;
                    best_d = d;
                }
            }
        }
        (best, best_mid)
    }

    /// A new point in the middle of segment i; returns its index (None: no such segment)
    pub fn insert_line_point(&mut self, segment: u32) -> Option<i32> {
        let mut pts = self.line_points()?;
        if segment as usize + 1 >= pts.len() {
            return None;
        }
        let (x, y) = canvas_curve_point(&canvas_points_xy(&pts), segment, 0.5).unwrap_or((0.0, 0.0));
        pts.insert(segment as usize + 1, CanvasPoint { x, y });
        self.set_line_points(&pts);
        Some(segment as i32 + 1)
    }

    /// Remove point i, not an end; false if there is none to remove
    pub fn remove_line_point(&mut self, i: u32) -> bool {
        let Some(mut pts) = self.line_points() else {
            return false;
        };
        let inner = i > 0 && (i as usize) + 1 < pts.len();
        if inner {
            pts.remove(i as usize);
            self.set_line_points(&pts);
        }
        inner
    }

    /// Pointer cursor over the line or arrow it at (x, y): on a handle, on the
    /// stroke, or none away from it
    pub fn update_line_cursor(&self, x: f64, y: f64) {
        if !self.is_line() {
            return;
        }
        let (Some(content), Some(frame)) = (self.content_widget(), self.frame_widget()) else {
            return;
        };
        let mut name = None;
        if !self.locked {
            let selected = frame.has_focus() || frame.has_css_class(CANVAS_SELECTED_CLASS);
            if selected && self.line_handle_at(x, y).0 >= 0 {
                name = Some("pointer");
            } else if self.line_hits(x, y) {
                name = Some("move");
            }
        }
        content.set_cursor_from_name(name);
    }
}
