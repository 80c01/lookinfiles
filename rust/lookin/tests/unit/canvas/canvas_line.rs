//! canvas_line: a line picked on its stroke only (wider for a thick
//! stroke), the handles of its points and of the middles of its segments (a
//! point wins over a middle, short segments have none), a point inserted in
//! the middle of a segment or removed (not an end), the pointer cursor over
//! it, the pick of a page surface going through a line to what is under it.

use crate::support::display::no_display;
use crate::support::{iterate, setenv, Suite};
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::CanvasPoint;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_draw::{canvas_draw_get_points, canvas_draw_set_points};
use lookin::canvas::canvas_geometry::canvas_curve_point;
use lookin::canvas::canvas_item::canvas_item_attach;
use lookin::canvas::canvas_line::*;
use lookin::canvas::canvas_page_private::*;
use std::rc::Weak;
use std::time::{Duration, Instant};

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

/// A line of the points xy (then of shape) put on fixed; its frame owns it
fn item_init(fixed: &gtk4::Fixed, shape: ShapeKind, xy: &[f64]) -> CanvasItemRef {
    let mut i = CanvasItem::new(Weak::new(), BlockKind::Shape);
    i.kind = BlockKind::Shape;
    i.shape_type = ShapeKind::Line;
    i.active_point = -1;
    i.stroke_width = 2;
    let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    frame.set_focusable(true);
    let content = gtk4::DrawingArea::new();
    content.set_vexpand(true);
    frame.append(&content);
    i.content = Some(content.upcast());
    let x = canvas_item_attach(frame.upcast_ref(), i);
    fixed.put(&frame, 0.0, 0.0);
    let pts: Vec<CanvasPoint> = xy.chunks(2).map(|p| CanvasPoint { x: p[0], y: p[1] }).collect();
    canvas_draw_set_points(Some(&mut x.borrow_mut()), &pts);
    x.borrow_mut().shape_type = shape;
    x
}

fn item_clear(x: &CanvasItemRef) {
    x.borrow_mut().points.clear();
}

fn frame_of(x: &CanvasItemRef) -> gtk4::Widget {
    x.borrow().frame_widget().expect("a frame")
}

fn content_of(x: &CanvasItemRef) -> gtk4::Widget {
    x.borrow().content_widget().expect("a content")
}

fn get_points(x: &CanvasItemRef) -> Vec<CanvasPoint> {
    canvas_draw_get_points(Some(&x.borrow())).expect("points")
}

/// The points of the line, in page coordinates
fn assert_points(x: &CanvasItemRef, xy: &[f64]) {
    let p = get_points(x);
    assert_eq!(p.len(), xy.len() / 2);
    for (i, q) in p.iter().enumerate() {
        assert!((q.x - xy[2 * i]).abs() <= 1e-6);
        assert!((q.y - xy[2 * i + 1]).abs() <= 1e-6);
    }
}

fn cursor_of(x: &CanvasItemRef) -> Option<String> {
    content_of(x).cursor().and_then(|c| c.name()).map(|n| n.to_string())
}

fn line_hits(x: Option<&CanvasItemRef>, px: f64, py: f64) -> bool {
    let b = x.map(|x| x.borrow());
    canvas_line_hits(b.as_deref(), px, py)
}

fn handle_at(x: Option<&CanvasItemRef>, px: f64, py: f64, mid: Option<&mut i32>) -> i32 {
    let b = x.map(|x| x.borrow());
    let (i, middle) = canvas_line_handle_at(b.as_deref(), px, py);
    if let Some(m) = mid {
        *m = middle as i32;
    }
    i
}

/// The middle of segment i of the points
fn curve_mid(pts: &[CanvasPoint], i: u32) -> (f64, f64) {
    let xy = lookin::canvas::canvas_doc::canvas_points_xy(pts);
    canvas_curve_point(&xy, i, 0.5).unwrap()
}

fn hits() {
    if no_display() {
        return;
    }
    let fixed = gtk4::Fixed::new();
    const XY: [f64; 4] = [100.0, 100.0, 300.0, 100.0];
    let x = item_init(&fixed, ShapeKind::Line, &XY);
    assert!(line_hits(Some(&x), 200.0, 100.0));
    assert!(line_hits(Some(&x), 200.0, 107.9));
    // Room of 8 for a thin stroke, of width / 2 + 6 for a thick one
    assert!(!line_hits(Some(&x), 200.0, 108.5));
    x.borrow_mut().stroke_width = 12;
    assert!(line_hits(Some(&x), 200.0, 111.5));
    assert!(!line_hits(Some(&x), 200.0, 112.5));
    // Past an end
    assert!(!line_hits(Some(&x), 320.0, 100.0));
    // Not a line
    assert!(!line_hits(None, 200.0, 100.0));
    x.borrow_mut().shape_type = ShapeKind::Rect;
    assert!(!line_hits(Some(&x), 200.0, 100.0));
    item_clear(&x);
}

fn handles() {
    if no_display() {
        return;
    }
    let fixed = gtk4::Fixed::new();
    // A long segment, then a short one (no middle handle)
    const XY: [f64; 6] = [100.0, 100.0, 300.0, 100.0, 310.0, 100.0];
    let x = item_init(&fixed, ShapeKind::Arrow, &XY);
    let mut mid = 7;
    assert_eq!(handle_at(Some(&x), 103.0, 104.0, Some(&mut mid)), 0);
    assert_eq!(mid, 0);
    assert_eq!(handle_at(Some(&x), 299.0, 100.0, Some(&mut mid)), 1);
    assert_eq!(mid, 0);
    // The nearest point
    assert_eq!(handle_at(Some(&x), 306.0, 100.0, Some(&mut mid)), 2);
    assert_eq!(handle_at(Some(&x), 304.0, 100.0, Some(&mut mid)), 1);
    // The middle of the long segment
    let pts = get_points(&x);
    let (mx, my) = curve_mid(&pts, 0);
    mid = 0;
    assert_eq!(handle_at(Some(&x), mx + 3.0, my, Some(&mut mid)), 0);
    assert_ne!(mid, 0);
    assert_eq!(handle_at(Some(&x), mx, my + 7.5, None), 0);
    // Away: none, middle reset
    assert_eq!(handle_at(Some(&x), mx, my + 9.0, Some(&mut mid)), -1);
    assert_eq!(mid, 0);
    mid = 1;
    assert_eq!(handle_at(None, 0.0, 0.0, Some(&mut mid)), -1);
    assert_eq!(mid, 0);
    item_clear(&x);

    // A segment of 24 (under 32): no middle handle, its ends too far
    const SHORT: [f64; 4] = [100.0, 100.0, 124.0, 100.0];
    let x = item_init(&fixed, ShapeKind::Line, &SHORT);
    assert_eq!(handle_at(Some(&x), 112.0, 100.0, Some(&mut mid)), -1);
    item_clear(&x);

    // A point near the middle of another segment: the point wins, even
    // farther than the middle (the first segment's curve does not depend
    // on the last point)
    let mut four = [100.0, 100.0, 300.0, 100.0, 300.0, 300.0, 150.0, 250.0];
    let x = item_init(&fixed, ShapeKind::Line, &four);
    let pts = get_points(&x);
    let (m0x, m0y) = curve_mid(&pts, 0);
    item_clear(&x);
    four[6] = m0x;
    four[7] = m0y + 4.0;
    let x = item_init(&fixed, ShapeKind::Line, &four);
    let pts = get_points(&x);
    let (m0x, m0y) = curve_mid(&pts, 0);
    let p3 = pts[3];
    let (dx, dy) = (p3.x - m0x, p3.y - m0y);
    assert!(dx.hypot(dy) > 1.0);
    assert!(dx.hypot(dy) < 7.0);
    mid = 1;
    assert_eq!(handle_at(Some(&x), m0x, m0y, Some(&mut mid)), 3);
    assert_eq!(mid, 0);
    item_clear(&x);

    // Two points at the same place: the last one
    const TWIN: [f64; 8] = [100.0, 100.0, 200.0, 100.0, 200.0, 100.0, 100.0, 300.0];
    let x = item_init(&fixed, ShapeKind::Line, &TWIN);
    assert_eq!(handle_at(Some(&x), 200.0, 100.0, Some(&mut mid)), 2);
    assert_eq!(mid, 0);
    item_clear(&x);
}

/// The middle of segment i of the line as it is
fn middle_of(x: &CanvasItemRef, i: u32) -> (f64, f64) {
    let pts = get_points(x);

    curve_mid(&pts, i)
}

fn insert(x: Option<&CanvasItemRef>, seg: u32) -> Option<i32> {
    let mut b = x.map(|x| x.borrow_mut());
    canvas_line_insert_point(b.as_deref_mut(), seg)
}

fn remove(x: Option<&CanvasItemRef>, i: u32) -> bool {
    let mut b = x.map(|x| x.borrow_mut());
    canvas_line_remove_point(b.as_deref_mut(), i)
}

fn insert_remove() {
    if no_display() {
        return;
    }
    let fixed = gtk4::Fixed::new();
    const XY: [f64; 4] = [100.0, 100.0, 300.0, 140.0];
    let x = item_init(&fixed, ShapeKind::Line, &XY);
    assert_eq!(insert(Some(&x), 1), None);
    assert_eq!(insert(Some(&x), 0), Some(1));
    let three = [100.0, 100.0, 200.0, 120.0, 300.0, 140.0];
    assert_points(&x, &three);
    let mut four = [100.0, 100.0, 200.0, 120.0, 0.0, 0.0, 300.0, 140.0];
    (four[4], four[5]) = middle_of(&x, 1);
    assert_eq!(insert(Some(&x), 1), Some(2));
    assert_points(&x, &four);
    assert_eq!(insert(Some(&x), 3), None);
    assert_eq!(insert(Some(&x), 1000), None);
    assert_eq!(insert(None, 0), None);
    assert_points(&x, &four);
    // The ends stay
    assert!(!remove(Some(&x), 0));
    assert!(!remove(Some(&x), 3));
    assert!(!remove(Some(&x), 4));
    assert!(!remove(Some(&x), 1000));
    assert_points(&x, &four);
    assert!(remove(Some(&x), 2));
    assert_points(&x, &three);
    assert!(remove(Some(&x), 1));
    assert_points(&x, &XY);
    assert!(!remove(Some(&x), 1));
    assert!(!remove(None, 1));
    item_clear(&x);
}

fn update_cursor(x: Option<&CanvasItemRef>, px: f64, py: f64) {
    let b = x.map(|x| x.borrow());
    canvas_line_update_cursor(b.as_deref(), px, py);
}

fn cursor() {
    if no_display() {
        return;
    }
    let fixed = gtk4::Fixed::new();
    const XY: [f64; 4] = [100.0, 100.0, 300.0, 100.0];
    let x = item_init(&fixed, ShapeKind::Line, &XY);
    // Not selected: move on the stroke, even on a point
    update_cursor(Some(&x), 100.0, 100.0);
    assert_eq!(cursor_of(&x).as_deref(), Some("move"));
    update_cursor(Some(&x), 200.0, 150.0);
    assert_eq!(cursor_of(&x), None);
    // Selected: pointer on a handle
    frame_of(&x).add_css_class(CANVAS_SELECTED_CLASS);
    update_cursor(Some(&x), 100.0, 100.0);
    assert_eq!(cursor_of(&x).as_deref(), Some("pointer"));
    update_cursor(Some(&x), 150.0, 101.0);
    assert_eq!(cursor_of(&x).as_deref(), Some("move"));
    // Locked: none
    x.borrow_mut().locked = true;
    update_cursor(Some(&x), 100.0, 100.0);
    assert_eq!(cursor_of(&x), None);
    x.borrow_mut().locked = false;
    // Focused, not selected: pointer too
    let win = gtk4::Window::new();
    win.set_child(Some(&fixed));
    let frame = frame_of(&x);
    frame.remove_css_class(CANVAS_SELECTED_CLASS);
    win.present();
    frame.grab_focus();
    // (focus once the window is active)
    let end = Instant::now() + Duration::from_secs(3);
    while !frame.has_focus() && Instant::now() < end {
        iterate(false);
    }
    assert!(frame.has_focus());
    update_cursor(Some(&x), 300.0, 100.0);
    assert_eq!(cursor_of(&x).as_deref(), Some("pointer"));
    // Not a line: left alone
    x.borrow_mut().shape_type = ShapeKind::Freehand;
    update_cursor(Some(&x), 200.0, 150.0);
    assert_eq!(cursor_of(&x).as_deref(), Some("pointer"));
    update_cursor(None, 0.0, 0.0);
    item_clear(&x);
    win.destroy();
}

fn pick_at(fixed: &gtk4::Fixed, px: f64, py: f64) -> Option<gtk4::Widget> {
    canvas_line_pick(fixed.upcast_ref(), px, py)
}

fn pick() {
    if no_display() {
        return;
    }
    let win = gtk4::Window::new();
    win.set_default_size(500, 400);
    let fixed = gtk4::Fixed::new();
    win.set_child(Some(&fixed));
    // A block under two lines crossing it
    let block = gtk4::DrawingArea::new();
    block.set_size_request(300, 300);
    fixed.put(&block, 0.0, 0.0);
    const A: [f64; 4] = [20.0, 20.0, 280.0, 280.0];
    const B: [f64; 4] = [20.0, 280.0, 280.0, 20.0];
    let a = item_init(&fixed, ShapeKind::Line, &A);
    let b = item_init(&fixed, ShapeKind::Arrow, &B);
    win.present();
    for _ in 0..50 {
        iterate(false);
    }
    while frame_of(&b).width() == 0 {
        iterate(true);
    }
    // On a's stroke, under b's box: a
    assert_eq!(pick_at(&fixed, 50.0, 50.0), Some(content_of(&a)));
    // On b's stroke
    assert_eq!(pick_at(&fixed, 60.0, 240.0), Some(content_of(&b)));
    // Off both strokes, in their boxes: the block
    assert_eq!(pick_at(&fixed, 150.0, 60.0), Some(block.clone().upcast()));
    // All made targetable again
    assert!(frame_of(&a).can_target());
    assert!(frame_of(&b).can_target());
    // Outside all: the surface
    assert_eq!(pick_at(&fixed, 450.0, 350.0), Some(fixed.clone().upcast()));
    item_clear(&a);
    item_clear(&b);
    win.destroy();
}
