//! canvas_line: a line picked on its stroke only (wider for a thick
//! stroke), the handles of its points and of the middles of its segments (a
//! point wins over a middle, short segments have none), a point inserted in
//! the middle of a segment or removed (not an end), the pointer cursor over
//! it, the pick of a page surface going through a line to what is under it.

use crate::support::display::no_display;
use crate::support::widget_tree::{sink, unref};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::CanvasPoint;
use lookin::canvas::canvas_draw::{canvas_draw_get_points, canvas_draw_set_points};
use lookin::canvas::canvas_geometry::canvas_curve_point;
use lookin::canvas::canvas_line::*;
use lookin::canvas::canvas_page_private::*;
use lookin::glib::{array_from, array_items, g_array_unref, GArray};
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "canvas_line",
    display: true,
    cases: &[
        ("hits", hits),
        ("handles", handles),
        ("insert_remove", insert_remove),
        ("cursor", cursor),
        ("pick", pick),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// A zeroed item, boxed: its frame points to it
fn item_box() -> Box<CanvasItem> {
    // SAFETY: CanvasItem is plain C data, valid zeroed
    Box::new(unsafe { std::mem::zeroed() })
}

fn item_init(x: &mut CanvasItem, fixed: *mut GtkWidget, shape: c_int, xy: &[f64]) {
    // SAFETY: plain C data reset as the C memset; GTK started
    unsafe {
        *x = std::mem::zeroed();
        x.kind = CANVAS_BLOCK_SHAPE;
        x.shape_type = CANVAS_SHAPE_LINE;
        x.active_point = -1;
        x.stroke_width = 2;
        x.frame = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_focusable(x.frame, 1);
        x.content = g::gtk_drawing_area_new();
        g::gtk_widget_set_vexpand(x.content, 1);
        g::gtk_box_append(x.frame.cast(), x.content);
        glib::gobject_ffi::g_object_set_data(x.frame.cast(), ITEM_KEY.as_ptr(), (x as *mut CanvasItem).cast());
        g::gtk_fixed_put(fixed.cast(), x.frame, 0.0, 0.0);
        let pts: Vec<CanvasPoint> = xy.chunks(2).map(|p| CanvasPoint { x: p[0], y: p[1] }).collect();
        let a = array_from(&pts);
        canvas_draw_set_points(x, a);
        g_array_unref(a);
    }
    x.shape_type = shape;
}

fn item_clear(x: &mut CanvasItem) {
    if !x.points.is_null() {
        // SAFETY: the item's array
        unsafe { g_array_unref(x.points) };
    }
}

fn get_points(x: &CanvasItem) -> *mut GArray {
    // SAFETY: an item
    unsafe { canvas_draw_get_points(x) }
}

/// The points of the line, in page coordinates
fn assert_points(x: &CanvasItem, xy: &[f64]) {
    let pts = get_points(x);
    assert!(!pts.is_null());
    // SAFETY: an array of CanvasPoint
    let p = unsafe { array_items::<CanvasPoint>(pts) };
    assert_eq!(p.len(), xy.len() / 2);
    for (i, q) in p.iter().enumerate() {
        assert!((q.x - xy[2 * i]).abs() <= 1e-6);
        assert!((q.y - xy[2 * i + 1]).abs() <= 1e-6);
    }
    // SAFETY: the case's array
    unsafe { g_array_unref(pts) };
}

fn cursor_of(x: &CanvasItem) -> Option<&'static str> {
    // SAFETY: the item's content; the name lives as long as its cursor
    unsafe {
        let c = g::gtk_widget_get_cursor(x.content);
        if c.is_null() {
            None
        } else {
            borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(c))
        }
    }
}

fn line_hits(x: *const CanvasItem, px: f64, py: f64) -> bool {
    // SAFETY: NULL or an item
    unsafe { canvas_line_hits(x, px, py) != 0 }
}

fn handle_at(x: *const CanvasItem, px: f64, py: f64, mid: Option<&mut i32>) -> c_int {
    // SAFETY: NULL or an item, NULL or writable
    unsafe { canvas_line_handle_at(x, px, py, mid.map_or(null_mut(), |m| m as *mut i32)) }
}

/// The middle of segment i of the points
fn curve_mid(pts: *mut GArray, i: u32) -> (f64, f64) {
    let (mut mx, mut my) = (0.0, 0.0);
    // SAFETY: an array of CanvasPoint, two doubles each
    unsafe { canvas_curve_point((*pts).data as *const f64, (*pts).len, i, 0.5, &mut mx, &mut my) };
    (mx, my)
}

fn hits() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    let fixed = sink(unsafe { g::gtk_fixed_new() });
    const XY: [f64; 4] = [100.0, 100.0, 300.0, 100.0];
    let mut x = item_box();
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &XY);
    assert!(line_hits(&*x, 200.0, 100.0));
    assert!(line_hits(&*x, 200.0, 107.9));
    // Room of 8 for a thin stroke, of width / 2 + 6 for a thick one
    assert!(!line_hits(&*x, 200.0, 108.5));
    x.stroke_width = 12;
    assert!(line_hits(&*x, 200.0, 111.5));
    assert!(!line_hits(&*x, 200.0, 112.5));
    // Past an end
    assert!(!line_hits(&*x, 320.0, 100.0));
    // Not a line
    assert!(!line_hits(std::ptr::null(), 200.0, 100.0));
    x.shape_type = CANVAS_SHAPE_RECT;
    assert!(!line_hits(&*x, 200.0, 100.0));
    item_clear(&mut x);
    unref(fixed);
}

fn handles() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    let fixed = sink(unsafe { g::gtk_fixed_new() });
    // A long segment, then a short one (no middle handle)
    const XY: [f64; 6] = [100.0, 100.0, 300.0, 100.0, 310.0, 100.0];
    let mut x = item_box();
    item_init(&mut x, fixed, CANVAS_SHAPE_ARROW, &XY);
    let mut mid = 7;
    assert_eq!(handle_at(&*x, 103.0, 104.0, Some(&mut mid)), 0);
    assert_eq!(mid, 0);
    assert_eq!(handle_at(&*x, 299.0, 100.0, Some(&mut mid)), 1);
    assert_eq!(mid, 0);
    // The nearest point
    assert_eq!(handle_at(&*x, 306.0, 100.0, Some(&mut mid)), 2);
    assert_eq!(handle_at(&*x, 304.0, 100.0, Some(&mut mid)), 1);
    // The middle of the long segment
    let pts = get_points(&x);
    let (mx, my) = curve_mid(pts, 0);
    // SAFETY: the case's array
    unsafe { g_array_unref(pts) };
    mid = 0;
    assert_eq!(handle_at(&*x, mx + 3.0, my, Some(&mut mid)), 0);
    assert_ne!(mid, 0);
    assert_eq!(handle_at(&*x, mx, my + 7.5, None), 0);
    // Away: none, middle reset
    assert_eq!(handle_at(&*x, mx, my + 9.0, Some(&mut mid)), -1);
    assert_eq!(mid, 0);
    mid = 1;
    assert_eq!(handle_at(std::ptr::null(), 0.0, 0.0, Some(&mut mid)), -1);
    assert_eq!(mid, 0);
    item_clear(&mut x);

    // A segment of 24 (under 32): no middle handle, its ends too far
    const SHORT: [f64; 4] = [100.0, 100.0, 124.0, 100.0];
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &SHORT);
    assert_eq!(handle_at(&*x, 112.0, 100.0, Some(&mut mid)), -1);
    item_clear(&mut x);

    // A point near the middle of another segment: the point wins, even
    // farther than the middle (the first segment's curve does not depend
    // on the last point)
    let mut four = [100.0, 100.0, 300.0, 100.0, 300.0, 300.0, 150.0, 250.0];
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &four);
    let pts = get_points(&x);
    let (m0x, m0y) = curve_mid(pts, 0);
    // SAFETY: the case's array
    unsafe { g_array_unref(pts) };
    item_clear(&mut x);
    four[6] = m0x;
    four[7] = m0y + 4.0;
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &four);
    let pts = get_points(&x);
    let (m0x, m0y) = curve_mid(pts, 0);
    // SAFETY: an array of CanvasPoint of 4
    let p3 = unsafe { array_items::<CanvasPoint>(pts)[3] };
    let (dx, dy) = (p3.x - m0x, p3.y - m0y);
    // SAFETY: the case's array
    unsafe { g_array_unref(pts) };
    assert!(dx.hypot(dy) > 1.0);
    assert!(dx.hypot(dy) < 7.0);
    mid = 1;
    assert_eq!(handle_at(&*x, m0x, m0y, Some(&mut mid)), 3);
    assert_eq!(mid, 0);
    item_clear(&mut x);

    // Two points at the same place: the last one
    const TWIN: [f64; 8] = [100.0, 100.0, 200.0, 100.0, 200.0, 100.0, 100.0, 300.0];
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &TWIN);
    assert_eq!(handle_at(&*x, 200.0, 100.0, Some(&mut mid)), 2);
    assert_eq!(mid, 0);
    item_clear(&mut x);
    unref(fixed);
}

/// The middle of segment i of the line as it is
fn middle_of(x: &CanvasItem, i: u32) -> (f64, f64) {
    let pts = get_points(x);
    let m = curve_mid(pts, i);
    // SAFETY: the case's array
    unsafe { g_array_unref(pts) };
    m
}

fn insert(x: *mut CanvasItem, seg: u32) -> c_int {
    // SAFETY: NULL or an item
    unsafe { canvas_line_insert_point(x, seg) }
}

fn remove(x: *mut CanvasItem, i: u32) -> bool {
    // SAFETY: NULL or an item
    unsafe { canvas_line_remove_point(x, i) != 0 }
}

fn insert_remove() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    let fixed = sink(unsafe { g::gtk_fixed_new() });
    const XY: [f64; 4] = [100.0, 100.0, 300.0, 140.0];
    let mut x = item_box();
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &XY);
    assert_eq!(insert(&mut *x, 1), -1);
    assert_eq!(insert(&mut *x, 0), 1);
    let three = [100.0, 100.0, 200.0, 120.0, 300.0, 140.0];
    assert_points(&x, &three);
    let mut four = [100.0, 100.0, 200.0, 120.0, 0.0, 0.0, 300.0, 140.0];
    (four[4], four[5]) = middle_of(&x, 1);
    assert_eq!(insert(&mut *x, 1), 2);
    assert_points(&x, &four);
    assert_eq!(insert(&mut *x, 3), -1);
    assert_eq!(insert(&mut *x, 1000), -1);
    assert_eq!(insert(null_mut(), 0), -1);
    assert_points(&x, &four);
    // The ends stay
    assert!(!remove(&mut *x, 0));
    assert!(!remove(&mut *x, 3));
    assert!(!remove(&mut *x, 4));
    assert!(!remove(&mut *x, 1000));
    assert_points(&x, &four);
    assert!(remove(&mut *x, 2));
    assert_points(&x, &three);
    assert!(remove(&mut *x, 1));
    assert_points(&x, &XY);
    assert!(!remove(&mut *x, 1));
    assert!(!remove(null_mut(), 1));
    item_clear(&mut x);
    unref(fixed);
}

fn update_cursor(x: *mut CanvasItem, px: f64, py: f64) {
    // SAFETY: NULL or an item
    unsafe { canvas_line_update_cursor(x, px, py) };
}

fn cursor() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    let fixed = sink(unsafe { g::gtk_fixed_new() });
    const XY: [f64; 4] = [100.0, 100.0, 300.0, 100.0];
    let mut x = item_box();
    item_init(&mut x, fixed, CANVAS_SHAPE_LINE, &XY);
    // Not selected: move on the stroke, even on a point
    update_cursor(&mut *x, 100.0, 100.0);
    assert_eq!(cursor_of(&x), Some("move"));
    update_cursor(&mut *x, 200.0, 150.0);
    assert_eq!(cursor_of(&x), None);
    // Selected: pointer on a handle
    // SAFETY: the item's frame
    unsafe { g::gtk_widget_add_css_class(x.frame, CANVAS_SELECTED_CLASS.as_ptr()) };
    update_cursor(&mut *x, 100.0, 100.0);
    assert_eq!(cursor_of(&x), Some("pointer"));
    update_cursor(&mut *x, 150.0, 101.0);
    assert_eq!(cursor_of(&x), Some("move"));
    // Locked: none
    x.locked = 1;
    update_cursor(&mut *x, 100.0, 100.0);
    assert_eq!(cursor_of(&x), None);
    x.locked = 0;
    // Focused, not selected: pointer too
    // SAFETY: GTK started; the window destroyed at the end
    unsafe {
        let win = g::gtk_window_new();
        sink(fixed);
        g::gtk_window_set_child(win.cast(), fixed);
        g::gtk_widget_remove_css_class(x.frame, CANVAS_SELECTED_CLASS.as_ptr());
        g::gtk_window_present(win.cast());
        g::gtk_widget_grab_focus(x.frame);
        // (focus once the window is active)
        let end = glib::ffi::g_get_monotonic_time() + 3 * glib::ffi::G_USEC_PER_SEC as i64;
        while g::gtk_widget_has_focus(x.frame) == 0 && glib::ffi::g_get_monotonic_time() < end {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        assert_ne!(g::gtk_widget_has_focus(x.frame), 0);
        update_cursor(&mut *x, 300.0, 100.0);
        assert_eq!(cursor_of(&x), Some("pointer"));
        // Not a line: left alone
        x.shape_type = CANVAS_SHAPE_FREEHAND;
        update_cursor(&mut *x, 200.0, 150.0);
        assert_eq!(cursor_of(&x), Some("pointer"));
        update_cursor(null_mut(), 0.0, 0.0);
        item_clear(&mut x);
        g::gtk_window_destroy(win.cast());
    }
    unref(fixed);
    unref(fixed);
}

fn pick_at(fixed: *mut GtkWidget, px: f64, py: f64) -> *mut GtkWidget {
    // SAFETY: a live surface
    unsafe { canvas_line_pick(fixed, px, py) }
}

fn pick() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the window destroyed at the end
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 500, 400);
        let fixed = g::gtk_fixed_new();
        g::gtk_window_set_child(win.cast(), fixed);
        // A block under two lines crossing it
        let block = g::gtk_drawing_area_new();
        g::gtk_widget_set_size_request(block, 300, 300);
        g::gtk_fixed_put(fixed.cast(), block, 0.0, 0.0);
        const A: [f64; 4] = [20.0, 20.0, 280.0, 280.0];
        const B: [f64; 4] = [20.0, 280.0, 280.0, 20.0];
        let (mut a, mut b) = (item_box(), item_box());
        item_init(&mut a, fixed, CANVAS_SHAPE_LINE, &A);
        item_init(&mut b, fixed, CANVAS_SHAPE_ARROW, &B);
        g::gtk_window_present(win.cast());
        for _ in 0..50 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        while g::gtk_widget_get_width(b.frame) == 0 {
            glib::ffi::g_main_context_iteration(null_mut(), 1);
        }
        // On a's stroke, under b's box: a
        assert_eq!(pick_at(fixed, 50.0, 50.0), a.content);
        // On b's stroke
        assert_eq!(pick_at(fixed, 60.0, 240.0), b.content);
        // Off both strokes, in their boxes: the block
        assert_eq!(pick_at(fixed, 150.0, 60.0), block);
        // All made targetable again
        assert_ne!(g::gtk_widget_get_can_target(a.frame), 0);
        assert_ne!(g::gtk_widget_get_can_target(b.frame), 0);
        // Outside all: the surface
        assert_eq!(pick_at(fixed, 450.0, 350.0), fixed);
        item_clear(&mut a);
        item_clear(&mut b);
        g::gtk_window_destroy(win.cast());
    }
}
