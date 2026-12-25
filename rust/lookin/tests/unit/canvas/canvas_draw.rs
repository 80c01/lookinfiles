//! canvas_draw: a shape dragged out (shift: square, or a line at 45
//! degrees), a pencil stroke point by point, the end of a drag (a click
//! gives the default size, the points made relative to the block), the
//! points and ends of a line as drawn, new points given; the frame placed.

use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::CanvasPoint;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_draw::*;
use lookin::canvas::canvas_page_private::*;
use std::rc::Weak;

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
    /// (holds the frame: the item only has a weak reference to it)
    fixed: gtk4::Fixed,
}

fn item_init(kind: BlockKind, shape: ShapeKind) -> Item {
    let mut it = Box::new(CanvasItem::new(Weak::new(), kind));
    it.kind = kind;
    it.shape_type = shape;
    it.active_point = -1;
    let fixed = gtk4::Fixed::new();
    let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let content = gtk4::DrawingArea::new();
    frame.append(&content);
    fixed.put(&frame, 0.0, 0.0);
    it.frame.set(Some(frame.upcast_ref()));
    it.content = Some(content.upcast());
    Item { it, fixed }
}

fn item_clear(x: Item) {
    drop(x);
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

fn assert_point(p: &[CanvasPoint], i: usize, x: f64, y: f64) {
    assert!(i < p.len());
    approx(p[i].x, x, 1e-9);
    approx(p[i].y, y, 1e-9);
}

fn len(a: &[CanvasPoint]) -> u32 {
    a.len() as u32
}

fn assert_placed(x: &Item) {
    // (gtk_fixed_get_child_position() gives 0 here)
    let frame = x.it.frame_widget().expect("a frame");
    let (fx, fy) = x.fixed.child_transform(&frame).map_or((0.0, 0.0), |t| t.to_translate());
    assert_eq!(fx, x.it.x as f32);
    assert_eq!(fy, x.it.y as f32);
    let (w, h) = x.it.content_widget().expect("a content").size_request();
    assert_eq!(w, x.it.w);
    assert_eq!(h, x.it.h);
}

fn update(it: &mut CanvasItem, x0: f64, y0: f64, x1: f64, y1: f64, shift: bool) {
    canvas_draw_update(Some(it), x0, y0, x1, y1, shift);
}

fn add_point(it: &mut CanvasItem, x: f64, y: f64) {
    canvas_draw_add_point(Some(it), x, y);
}

fn finish(it: &mut CanvasItem) {
    canvas_draw_finish(Some(it));
}

fn is_line(it: &CanvasItem) -> bool {
    canvas_draw_is_line(Some(it))
}

fn points(it: &CanvasItem) -> Option<Vec<CanvasPoint>> {
    canvas_draw_get_points(Some(it))
}

fn ends(it: &CanvasItem) -> Option<(f64, f64, f64, f64)> {
    canvas_draw_get_ends(Some(it))
}

fn box_() {
    if no_display() {
        return;
    }
    let mut x = item_init(BlockKind::Shape, ShapeKind::Rect);
    // Dragged up and left: the box between both points
    update(&mut x.it, 300.0, 200.0, 100.0, 150.0, false);
    assert_box(&x.it, 100, 150, 200, 50);
    assert_placed(&x);
    // Shift: a square
    update(&mut x.it, 100.0, 100.0, 160.0, 300.0, true);
    assert_eq!(x.it.w, x.it.h);
    assert_placed(&x);
    // A click: the default size
    update(&mut x.it, 50.0, 60.0, 53.0, 64.0, false);
    finish(&mut x.it);
    assert_box(&x.it, 50, 60, 160, 100);
    assert_placed(&x);
    // Small but dragged: 16 at least
    update(&mut x.it, 50.0, 60.0, 58.0, 64.0, false);
    finish(&mut x.it);
    assert_box(&x.it, 50, 60, 16, 16);
    update(&mut x.it, 50.0, 60.0, 54.0, 90.0, false);
    finish(&mut x.it);
    assert_box(&x.it, 50, 60, 16, 30);
    // Not a line
    assert!(!is_line(&x.it));
    assert!(ends(&x.it).is_none());
    assert!(points(&x.it).is_none());
    item_clear(x);
    // A text box or none: nothing
    let mut x = item_init(BlockKind::Text, ShapeKind::Line);
    x.it.x = 7;
    update(&mut x.it, 0.0, 0.0, 100.0, 100.0, false);
    add_point(&mut x.it, 3.0, 3.0);
    finish(&mut x.it);
    assert_eq!(x.it.x, 7);
    assert!(x.it.points.is_empty());
    assert!(!is_line(&x.it));
    canvas_draw_update(None, 0.0, 0.0, 1.0, 1.0, false);
    canvas_draw_add_point(None, 0.0, 0.0);
    canvas_draw_finish(None);
    assert!(!canvas_draw_is_line(None));
    assert!(canvas_draw_get_points(None).is_none());
    canvas_draw_set_points(None, &[]);
    item_clear(x);
}

fn line() {
    if no_display() {
        return;
    }
    let mut x = item_init(BlockKind::Shape, ShapeKind::Arrow);
    assert!(is_line(&x.it));
    // Two points, the block around them 16 away
    update(&mut x.it, 100.5, 200.25, 300.75, 250.0, false);
    assert_eq!(len(&x.it.points), 2);
    assert_point(&x.it.points, 0, 100.5, 200.25);
    assert_point(&x.it.points, 1, 300.75, 250.0);
    assert_box(&x.it, 84, 184, 201 + 32, 50 + 32);
    assert_placed(&x);
    // Shift: turned to 45 degrees
    update(&mut x.it, 100.0, 100.0, 200.0, 190.0, true);
    let e = x.it.points[1];
    approx(e.x - 100.0, e.y - 100.0, 1e-6);
    // Released: points relative to the block; page points read back
    update(&mut x.it, 100.0, 200.0, 300.0, 260.0, false);
    finish(&mut x.it);
    assert_box(&x.it, 84, 184, 232, 92);
    assert_point(&x.it.points, 0, 16.0, 16.0);
    assert_point(&x.it.points, 1, 216.0, 76.0);
    let p = points(&x.it).expect("points");
    assert_point(&p, 0, 100.0, 200.0);
    assert_point(&p, 1, 300.0, 260.0);
    let (a, b, c, d) = ends(&x.it).expect("ends");
    approx(a, 100.0, 1e-9);
    approx(b, 200.0, 1e-9);
    approx(c, 300.0, 1e-9);
    approx(d, 260.0, 1e-9);
    // A click: 160 long to the right
    update(&mut x.it, 40.0, 50.0, 43.0, 53.0, false);
    finish(&mut x.it);
    let p = points(&x.it).expect("points");
    assert_point(&p, 0, 40.0, 50.0);
    assert_point(&p, 1, 200.0, 50.0);
    // (the curve's samples fall a hair above 50)
    assert_box(&x.it, 24, 33, 192, 34);
    // New points: three, the block around the curve through them
    const NEW: [CanvasPoint; 3] =
        [CanvasPoint { x: 110.0, y: 120.0 }, CanvasPoint { x: 150.0, y: 180.0 }, CanvasPoint { x: 190.0, y: 120.0 }];
    canvas_draw_set_points(Some(&mut x.it), &NEW[..1]); // fewer than two: nothing
    assert_eq!(x.it.x, 24);
    canvas_draw_set_points(Some(&mut x.it), &NEW[..]);
    assert_eq!(len(&x.it.points), 3);
    assert_eq!(x.it.x, 110 - 16);
    assert!(x.it.y <= 120 - 16);
    // Kept relative to the block
    assert_point(&x.it.points, 0, 110.0 - x.it.x as f64, 120.0 - x.it.y as f64);
    assert_point(&x.it.points, 2, 190.0 - x.it.x as f64, 120.0 - x.it.y as f64);
    let p = points(&x.it).expect("points");
    for (i, n) in NEW.iter().enumerate() {
        assert_point(&p, i, n.x, n.y);
    }
    // The ends: the first and the last point
    let (a, _, c, d) = ends(&x.it).expect("ends");
    approx(a, 110.0, 1e-6);
    approx(c, 190.0, 1e-6);
    approx(d, 120.0, 1e-6);
    // A single point: no points, no ends
    let keep = std::mem::replace(&mut x.it.points, NEW[..1].to_vec());
    assert!(points(&x.it).is_none());
    assert!(ends(&x.it).is_none());
    x.it.points = keep;
    // The frame kept on the page (x clamped to 0)
    update(&mut x.it, -50.0, 30.0, 100.0, 100.0, false);
    assert_eq!(x.it.x, 0);
    assert_placed(&x);
    item_clear(x);
}

fn pencil() {
    if no_display() {
        return;
    }
    let mut x = item_init(BlockKind::Shape, ShapeKind::Freehand);
    assert!(!is_line(&x.it));
    add_point(&mut x.it, 100.0, 100.0);
    add_point(&mut x.it, 101.0, 101.0); // closer than 2: dropped
    assert_eq!(len(&x.it.points), 1);
    add_point(&mut x.it, 102.0, 100.0);
    add_point(&mut x.it, 150.5, 180.5);
    add_point(&mut x.it, 90.5, 130.0);
    assert_eq!(len(&x.it.points), 4);
    // The box of the points (no curve), 16 away
    assert_box(&x.it, 90 - 16, 100 - 16, 61 + 32, 81 + 32);
    assert_placed(&x);
    finish(&mut x.it);
    assert_point(&x.it.points, 0, 100.0 - 74.0, 100.0 - 84.0);
    assert_point(&x.it.points, 3, 90.5 - 74.0, 130.0 - 84.0);
    assert!(points(&x.it).is_none());
    item_clear(x);
    // A single point: a dot of two
    let mut x = item_init(BlockKind::Shape, ShapeKind::Freehand);
    add_point(&mut x.it, 30.0, 40.0);
    finish(&mut x.it);
    assert_eq!(len(&x.it.points), 2);
    assert_point(&x.it.points, 0, 16.0, 16.0);
    assert_point(&x.it.points, 1, 16.0, 16.0);
    assert_box(&x.it, 14, 24, 32, 32);
    item_clear(x);
    // No points: finish does nothing
    let mut x = item_init(BlockKind::Shape, ShapeKind::Line);
    x.it.w = 5;
    finish(&mut x.it);
    assert_eq!(x.it.w, 5);
    item_clear(x);
}
