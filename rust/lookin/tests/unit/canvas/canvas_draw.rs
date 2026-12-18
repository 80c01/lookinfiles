//! canvas_draw: a shape dragged out (shift: square, or a line at 45
//! degrees), a pencil stroke point by point, the end of a drag (a click
//! gives the default size, the points made relative to the block), the
//! points and ends of a line as drawn, new points given; the frame placed.

use crate::support::display::no_display;
use crate::support::widget_tree::{sink, unref};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use lookin::canvas::canvas_doc::CanvasPoint;
use lookin::canvas::canvas_draw::*;
use lookin::canvas::canvas_page_private::*;
use lookin::glib::{array_from, array_items, g_array_unref, GArray};
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "canvas_draw",
    display: true,
    cases: &[("box", box_), ("line", line), ("pencil", pencil)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct Item {
    it: Box<CanvasItem>,
    fixed: *mut g::GtkWidget,
}

fn item_init(kind: c_int, shape: c_int) -> Item {
    // SAFETY: CanvasItem is plain C data, valid zeroed; GTK started
    unsafe {
        let mut it: Box<CanvasItem> = Box::new(std::mem::zeroed());
        it.kind = kind;
        it.shape_type = shape;
        it.active_point = -1;
        let fixed = sink(g::gtk_fixed_new());
        it.frame = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        it.content = g::gtk_drawing_area_new();
        g::gtk_box_append(it.frame.cast(), it.content);
        g::gtk_fixed_put(fixed.cast(), it.frame, 0.0, 0.0);
        Item { it, fixed }
    }
}

fn item_clear(x: Item) {
    if !x.it.points.is_null() {
        // SAFETY: the item's array
        unsafe { g_array_unref(x.it.points) };
    }
    unref(x.fixed);
}

fn assert_box(it: &CanvasItem, x: i32, y: i32, w: i32, h: i32) {
    assert_eq!(it.x, x);
    assert_eq!(it.y, y);
    assert_eq!(it.w, w);
    assert_eq!(it.h, h);
}

fn approx(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

fn assert_point(a: *const GArray, i: usize, x: f64, y: f64) {
    assert!(!a.is_null());
    // SAFETY: an array of CanvasPoint
    let p = unsafe { array_items::<CanvasPoint>(a) };
    assert!(i < p.len());
    approx(p[i].x, x, 1e-9);
    approx(p[i].y, y, 1e-9);
}

fn len(a: *const GArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*a).len }
}

fn assert_placed(x: &Item) {
    // (gtk_fixed_get_child_position() gives 0 here)
    let (mut fx, mut fy) = (-1.0f32, -1.0f32);
    // SAFETY: the item's widgets
    unsafe {
        gtk4::gsk::ffi::gsk_transform_to_translate(g::gtk_fixed_get_child_transform(x.fixed.cast(), x.it.frame), &mut fx, &mut fy);
        assert_eq!(fx, x.it.x as f32);
        assert_eq!(fy, x.it.y as f32);
        let (mut w, mut h) = (0, 0);
        g::gtk_widget_get_size_request(x.it.content, &mut w, &mut h);
        assert_eq!(w, x.it.w);
        assert_eq!(h, x.it.h);
    }
}

fn update(it: *mut CanvasItem, x0: f64, y0: f64, x1: f64, y1: f64, shift: bool) {
    // SAFETY: NULL or an item
    unsafe { canvas_draw_update(it, x0, y0, x1, y1, shift.into()) };
}

fn add_point(it: *mut CanvasItem, x: f64, y: f64) {
    // SAFETY: NULL or an item
    unsafe { canvas_draw_add_point(it, x, y) };
}

fn finish(it: *mut CanvasItem) {
    // SAFETY: NULL or an item
    unsafe { canvas_draw_finish(it) };
}

fn is_line(it: *const CanvasItem) -> bool {
    // SAFETY: NULL or an item
    unsafe { canvas_draw_is_line(it) != 0 }
}

fn points(it: *const CanvasItem) -> *mut GArray {
    // SAFETY: NULL or an item
    unsafe { canvas_draw_get_points(it) }
}

fn ends(it: *const CanvasItem) -> Option<(f64, f64, f64, f64)> {
    let (mut a, mut b, mut c, mut d) = (0.0, 0.0, 0.0, 0.0);
    // SAFETY: an item, writable outputs
    let ok = unsafe { canvas_draw_get_ends(it, &mut a, &mut b, &mut c, &mut d) } != 0;
    ok.then_some((a, b, c, d))
}

fn free(a: *mut GArray) {
    // SAFETY: an array the case owns
    unsafe { g_array_unref(a) };
}

fn box_() {
    if no_display() {
        return;
    }
    let mut x = item_init(CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_RECT);
    let it: *mut CanvasItem = &mut *x.it;
    // Dragged up and left: the box between both points
    update(it, 300.0, 200.0, 100.0, 150.0, false);
    assert_box(&x.it, 100, 150, 200, 50);
    assert_placed(&x);
    // Shift: a square
    update(it, 100.0, 100.0, 160.0, 300.0, true);
    assert_eq!(x.it.w, x.it.h);
    assert_placed(&x);
    // A click: the default size
    update(it, 50.0, 60.0, 53.0, 64.0, false);
    finish(it);
    assert_box(&x.it, 50, 60, 160, 100);
    assert_placed(&x);
    // Small but dragged: 16 at least
    update(it, 50.0, 60.0, 58.0, 64.0, false);
    finish(it);
    assert_box(&x.it, 50, 60, 16, 16);
    update(it, 50.0, 60.0, 54.0, 90.0, false);
    finish(it);
    assert_box(&x.it, 50, 60, 16, 30);
    // Not a line
    assert!(!is_line(it));
    assert!(ends(it).is_none());
    assert!(points(it).is_null());
    item_clear(x);
    // A text box or NULL: nothing
    let mut x = item_init(CANVAS_BLOCK_TEXT, CANVAS_SHAPE_LINE);
    let it: *mut CanvasItem = &mut *x.it;
    x.it.x = 7;
    update(it, 0.0, 0.0, 100.0, 100.0, false);
    add_point(it, 3.0, 3.0);
    finish(it);
    assert_eq!(x.it.x, 7);
    assert!(x.it.points.is_null());
    assert!(!is_line(it));
    update(null_mut(), 0.0, 0.0, 1.0, 1.0, false);
    add_point(null_mut(), 0.0, 0.0);
    finish(null_mut());
    assert!(!is_line(null_mut()));
    assert!(points(null_mut()).is_null());
    // SAFETY: NULL item and points
    unsafe { canvas_draw_set_points(null_mut(), null_mut()) };
    item_clear(x);
}

fn line() {
    if no_display() {
        return;
    }
    let mut x = item_init(CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_ARROW);
    let it: *mut CanvasItem = &mut *x.it;
    assert!(is_line(it));
    // Two points, the block around them 16 away
    update(it, 100.5, 200.25, 300.75, 250.0, false);
    assert_eq!(len(x.it.points), 2);
    assert_point(x.it.points, 0, 100.5, 200.25);
    assert_point(x.it.points, 1, 300.75, 250.0);
    assert_box(&x.it, 84, 184, 201 + 32, 50 + 32);
    assert_placed(&x);
    // Shift: turned to 45 degrees
    update(it, 100.0, 100.0, 200.0, 190.0, true);
    // SAFETY: the item's points
    let e = unsafe { array_items::<CanvasPoint>(x.it.points)[1] };
    approx(e.x - 100.0, e.y - 100.0, 1e-6);
    // Released: points relative to the block; page points read back
    update(it, 100.0, 200.0, 300.0, 260.0, false);
    finish(it);
    assert_box(&x.it, 84, 184, 232, 92);
    assert_point(x.it.points, 0, 16.0, 16.0);
    assert_point(x.it.points, 1, 216.0, 76.0);
    let p = points(it);
    assert_point(p, 0, 100.0, 200.0);
    assert_point(p, 1, 300.0, 260.0);
    free(p);
    let (a, b, c, d) = ends(it).expect("ends");
    approx(a, 100.0, 1e-9);
    approx(b, 200.0, 1e-9);
    approx(c, 300.0, 1e-9);
    approx(d, 260.0, 1e-9);
    // A click: 160 long to the right
    update(it, 40.0, 50.0, 43.0, 53.0, false);
    finish(it);
    let p = points(it);
    assert_point(p, 0, 40.0, 50.0);
    assert_point(p, 1, 200.0, 50.0);
    free(p);
    // (the curve's samples fall a hair above 50)
    assert_box(&x.it, 24, 33, 192, 34);
    // New points: three, the block around the curve through them
    const NEW: [CanvasPoint; 3] =
        [CanvasPoint { x: 110.0, y: 120.0 }, CanvasPoint { x: 150.0, y: 180.0 }, CanvasPoint { x: 190.0, y: 120.0 }];
    let pts = array_from(&NEW[..1]);
    // SAFETY: the item, an array of CanvasPoint
    unsafe { canvas_draw_set_points(it, pts) }; // fewer than two: nothing
    assert_eq!(x.it.x, 24);
    free(pts);
    let pts = array_from(&NEW[..]);
    // SAFETY: the item, an array of CanvasPoint
    unsafe { canvas_draw_set_points(it, pts) };
    assert_eq!(len(x.it.points), 3);
    assert_eq!(x.it.x, 110 - 16);
    assert!(x.it.y <= 120 - 16);
    // Kept relative to the block
    assert_point(x.it.points, 0, 110.0 - x.it.x as f64, 120.0 - x.it.y as f64);
    assert_point(x.it.points, 2, 190.0 - x.it.x as f64, 120.0 - x.it.y as f64);
    let p = points(it);
    for (i, n) in NEW.iter().enumerate() {
        assert_point(p, i, n.x, n.y);
    }
    free(p);
    // The ends: the first and the last point
    let (a, _, c, d) = ends(it).expect("ends");
    approx(a, 110.0, 1e-6);
    approx(c, 190.0, 1e-6);
    approx(d, 120.0, 1e-6);
    free(pts);
    // A single point: no points, no ends
    let keep = x.it.points;
    x.it.points = array_from(&NEW[..1]);
    assert!(points(it).is_null());
    assert!(ends(it).is_none());
    free(x.it.points);
    x.it.points = keep;
    // The frame kept on the page (x clamped to 0)
    update(it, -50.0, 30.0, 100.0, 100.0, false);
    assert_eq!(x.it.x, 0);
    assert_placed(&x);
    item_clear(x);
}

fn pencil() {
    if no_display() {
        return;
    }
    let mut x = item_init(CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_FREEHAND);
    let it: *mut CanvasItem = &mut *x.it;
    assert!(!is_line(it));
    add_point(it, 100.0, 100.0);
    add_point(it, 101.0, 101.0); // closer than 2: dropped
    assert_eq!(len(x.it.points), 1);
    add_point(it, 102.0, 100.0);
    add_point(it, 150.5, 180.5);
    add_point(it, 90.5, 130.0);
    assert_eq!(len(x.it.points), 4);
    // The box of the points (no curve), 16 away
    assert_box(&x.it, 90 - 16, 100 - 16, 61 + 32, 81 + 32);
    assert_placed(&x);
    finish(it);
    assert_point(x.it.points, 0, 100.0 - 74.0, 100.0 - 84.0);
    assert_point(x.it.points, 3, 90.5 - 74.0, 130.0 - 84.0);
    assert!(points(it).is_null());
    item_clear(x);
    // A single point: a dot of two
    let mut x = item_init(CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_FREEHAND);
    let it: *mut CanvasItem = &mut *x.it;
    add_point(it, 30.0, 40.0);
    finish(it);
    assert_eq!(len(x.it.points), 2);
    assert_point(x.it.points, 0, 16.0, 16.0);
    assert_point(x.it.points, 1, 16.0, 16.0);
    assert_box(&x.it, 14, 24, 32, 32);
    item_clear(x);
    // No points: finish does nothing
    let mut x = item_init(CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_LINE);
    let it: *mut CanvasItem = &mut *x.it;
    x.it.w = 5;
    finish(it);
    assert_eq!(x.it.w, 5);
    item_clear(x);
}
