//! canvas_bind: the ends of a line drawn on blocks bound to them and put on
//! their outlines (a rectangle, an ellipse, a turned shape, a text box
//! whose frame is larger than its box), aimed at the next point or the
//! other block's centre; both ends on one block left as drawn; one end
//! moved; the bound ends following a block moved; ends let go when their
//! block stays behind or leaves the page.

use crate::support::display::no_display;
use crate::support::{iterate, setenv, Suite};
use gtk4::prelude::*;
use lookin::canvas::canvas_bind::*;
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::CanvasPoint;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_draw::{canvas_draw_get_points, canvas_draw_set_points};
use lookin::canvas::canvas_item::{canvas_item_attach, canvas_item_place};
use lookin::canvas::canvas_page_private::*;
use std::cell::RefMut;
use std::rc::Weak;

pub const SUITE: Suite = Suite {
    name: "canvas_bind",
    display: true,
    cases: &[
        ("attach_rect", attach_rect),
        ("attach_shapes", attach_shapes),
        ("one_block", one_block),
        ("release_forget", release_forget),
        ("outlines", outlines),
        ("ends", ends),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type Item = CanvasItemRef;

/// The item, to read or change (borrowed for the expression only)
fn m(it: &Item) -> RefMut<'_, CanvasItem> {
    it.borrow_mut()
}

struct Page {
    win: gtk4::Window,
    fixed: gtk4::Fixed,
    it: Vec<Item>,
}

fn item_new(p: &mut Page, id: i32) -> Item {
    let mut i = CanvasItem::new(Weak::new(), BlockKind::Shape);
    i.id = id;
    i.active_point = -1;
    i.stroke_width = 2;
    i.kind = BlockKind::Shape;
    let frame = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let content = gtk4::DrawingArea::new();
    frame.append(&content);
    i.content = Some(content.upcast());
    // (the frame owns its item)
    let it = canvas_item_attach(frame.upcast_ref(), i);
    p.fixed.put(&frame, 0.0, 0.0);
    p.it.push(it.clone());
    it
}

fn place(it: &Item) {
    canvas_item_place(it);
}

fn block_new(p: &mut Page, id: i32, shape: ShapeKind, x: i32, y: i32, w: i32, h: i32) -> Item {
    let it = item_new(p, id);
    {
        let mut i = m(&it);
        i.shape_type = shape;
        i.x = x;
        i.y = y;
        i.w = w;
        i.h = h;
    }
    place(&it);
    it
}

fn set_points(line: &Item, xy: &[f64]) {
    let pts: Vec<CanvasPoint> = xy.chunks(2).map(|q| CanvasPoint { x: q[0], y: q[1] }).collect();
    canvas_draw_set_points(Some(&mut m(line)), &pts);
}

fn line_new(p: &mut Page, id: i32, xy: &[f64]) -> Item {
    let it = item_new(p, id);
    m(&it).shape_type = ShapeKind::Arrow;
    set_points(&it, xy);
    it
}

fn page_init() -> Page {
    let win = gtk4::Window::new();
    win.set_default_size(700, 500);
    let fixed = gtk4::Fixed::new();
    win.set_child(Some(&fixed));
    Page { win, fixed, it: Vec::new() }
}

fn page_show(p: &Page) {
    p.win.present();
    for _ in 0..50 {
        iterate(false);
    }
    let frame = p.it[0].borrow().frame_widget().expect("a frame");
    while frame.width() == 0 {
        iterate(true);
    }
}

fn page_clear(p: Page) {
    p.win.destroy();
}

/// Point i of line, page coordinates
fn point_of(line: &Item, i: usize) -> CanvasPoint {
    let items = canvas_draw_get_points(Some(&line.borrow())).expect("points");
    assert!(i < items.len());
    items[i]
}

fn assert_near(line: &Item, i: usize, x: f64, y: f64, tol: f64) {
    let q = point_of(line, i);
    assert!((q.x - x).abs() <= tol, "x {} != {x}", q.x);
    assert!((q.y - y).abs() <= tol, "y {} != {y}", q.y);
}

fn assert_point(line: &Item, i: usize, x: f64, y: f64) {
    assert_near(line, i, x, y, 1e-6);
}

/// The surface (None: NULL)
fn surface(fixed: Option<&gtk4::Fixed>) -> Option<gtk4::Widget> {
    fixed.map(|f| f.clone().upcast())
}

fn attach(fixed: Option<&gtk4::Fixed>, line: Option<&Item>) {
    if let (Some(s), Some(line)) = (surface(fixed), line) {
        canvas_bind_attach(&s, &mut m(line));
    }
}

fn attach_end(fixed: Option<&gtk4::Fixed>, line: &Item, end: bool) {
    if let Some(s) = surface(fixed) {
        canvas_bind_attach_end(&s, &mut m(line), end);
    }
}

fn follow(fixed: Option<&gtk4::Fixed>) {
    if let Some(s) = surface(fixed) {
        canvas_bind_follow(&s);
    }
}

fn forget(fixed: Option<&gtk4::Fixed>, id: i32) {
    if let Some(s) = surface(fixed) {
        canvas_bind_forget(&s, id);
    }
}

fn attach_rect() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    // Two rectangles side by side, a line from one to the other
    block_new(&mut p, 1, ShapeKind::Rect, 100, 100, 100, 100);
    block_new(&mut p, 2, ShapeKind::Rect, 400, 100, 100, 100);
    let line = line_new(&mut p, 3, &[150.0, 130.0, 450.0, 170.0]);
    page_show(&p);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 1);
    assert_eq!(m(&line).end_id, 2);
    // Aimed at the other block's centre, 6 off the outline
    assert_point(&line, 0, 206.0, 150.0);
    assert_point(&line, 1, 394.0, 150.0);
    // The second block moved down: the end follows, the start too
    m(&p.it[1]).y = 300;
    place(&p.it[1]);
    follow(Some(&p.fixed));
    let b = point_of(&line, 1);
    let a = point_of(&line, 0);
    assert!(b.y > (300 - 7) as f64);
    assert!(b.x < 450.0);
    assert!(a.y > 150.0);
    // Ends near (within 8) still bind; farther not
    let l2 = line_new(&mut p, 4, &[95.0, 150.0, 300.0, 150.0]);
    attach(Some(&p.fixed), Some(&l2));
    assert_eq!(m(&l2).start_id, 1);
    assert_eq!(m(&l2).end_id, 0);
    // Aimed at the free end
    assert_point(&l2, 0, 206.0, 150.0);
    assert_point(&l2, 1, 300.0, 150.0);
    let l3 = line_new(&mut p, 5, &[91.0, 150.0, 300.0, 150.0]);
    attach(Some(&p.fixed), Some(&l3));
    assert_eq!(m(&l3).start_id, 0);
    // No surface, no line: nothing
    m(&l3).start_id = 9;
    attach(None, Some(&l3));
    attach(Some(&p.fixed), None);
    assert_eq!(m(&l3).start_id, 9);
    page_clear(p);
}

fn set_content_size(it: &Item, w: i32, h: i32) {
    let content = it.borrow().content_widget().expect("a content");
    content.set_size_request(w, h);
}

fn attach_shapes() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    let ellipse = block_new(&mut p, 1, ShapeKind::Ellipse, 100, 100, 200, 100);
    let text = item_new(&mut p, 2);
    {
        let mut t = m(&text);
        t.kind = BlockKind::Text;
        t.x = 450;
        t.y = 100;
        t.w = 50;
        t.h = 50;
    }
    place(&text);
    // Its frame larger than its box
    set_content_size(&text, 100, 100);
    // Three points: each end aimed at the middle one
    let line = line_new(&mut p, 3, &[200.0, 150.0, 380.0, 150.0, 540.0, 190.0]);
    page_show(&p);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 1);
    assert_eq!(m(&line).end_id, 2);
    // On the ellipse (radius 100 across, drawn as a polygon), 6 out
    assert_near(&line, 0, 305.5, 150.0, 0.6);
    assert_near(&line, 1, 380.0, 150.0, 1.2); // (the block fitted to whole pixels)
                                              // On the text frame's left side
    let e = point_of(&line, 2);
    assert!((e.x - 445.0).abs() <= 1e-6); // (the line fitted to whole pixels)
    assert!(e.y > 140.0);
    assert!(e.y < 200.0);

    // A turned rectangle: bound where its turned box is
    {
        let mut el = m(&ellipse);
        el.shape_type = ShapeKind::Rect;
        el.w = 200;
        el.h = 20;
        el.y = 140;
        el.angle = 90.0;
    }
    place(&ellipse);
    let l2 = line_new(&mut p, 4, &[200.0, 230.0, 200.0, 400.0]);
    attach(Some(&p.fixed), Some(&l2));
    assert_eq!(m(&l2).start_id, 1);
    // Its bottom end, turned: 100 below the centre, 6 out
    assert_point(&l2, 0, 200.0, 256.0);
    page_clear(p);
}

fn one_block() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    block_new(&mut p, 1, ShapeKind::Diamond, 100, 100, 200, 200);
    // A pencil stroke over the block: not a block to bind to
    let pencil = item_new(&mut p, 7);
    {
        let mut pc = m(&pencil);
        pc.shape_type = ShapeKind::Freehand;
        pc.x = 150;
        pc.y = 150;
        pc.w = 100;
        pc.h = 100;
    }
    place(&pencil);
    let line = line_new(&mut p, 3, &[150.0, 150.0, 250.0, 250.0]);
    page_show(&p);
    attach(Some(&p.fixed), Some(&line));
    // Both ends on one block: the start only, put on the outline aimed
    // at the free end (the diamond's edge, 6 out)
    assert_eq!(m(&line).start_id, 1);
    assert_eq!(m(&line).end_id, 0);
    let s0 = point_of(&line, 0);
    assert!(s0.x > 250.0);
    assert!((s0.x - s0.y).abs() <= 1e-6);
    assert_point(&line, 1, 250.0, 250.0);
    // Bound at both ends to one block: left as drawn
    set_points(&line, &[150.0, 150.0, 250.0, 250.0]);
    m(&line).end_id = 1;
    follow(Some(&p.fixed));
    assert_point(&line, 0, 150.0, 150.0);
    assert_point(&line, 1, 250.0, 250.0);
    m(&line).end_id = 0;
    m(&line).start_id = 1;
    // The end moved: its own block, never the start's
    attach_end(Some(&p.fixed), &line, true);
    assert_eq!(m(&line).end_id, 0);
    m(&line).start_id = 0;
    attach_end(Some(&p.fixed), &line, true);
    assert_eq!(m(&line).end_id, 1);
    assert_eq!(m(&line).start_id, 0);
    attach_end(Some(&p.fixed), &line, false);
    assert_eq!(m(&line).start_id, 0);
    assert_eq!(m(&line).end_id, 1);
    // Ids pointing at the pencil stroke or another line: not followed
    let before = [point_of(&line, 0), point_of(&line, 1)];
    m(&line).start_id = 7;
    m(&line).end_id = 3;
    follow(Some(&p.fixed));
    assert_point(&line, 0, before[0].x, before[0].y);
    assert_point(&line, 1, before[1].x, before[1].y);
    // An end on the diamond: put on its outline, aimed at the other end
    m(&line).start_id = 1;
    m(&line).end_id = 0;
    // The line's points read back, changed and set again
    let mut q = canvas_draw_get_points(Some(&line.borrow())).expect("points");
    q[1].x = 500.0;
    q[1].y = 200.0;
    q[0].x = 200.0;
    q[0].y = 200.0;
    canvas_draw_set_points(Some(&mut m(&line)), &q);
    follow(Some(&p.fixed));
    assert_point(&line, 0, 306.0, 200.0);
    follow(None);
    page_clear(p);
}

fn release(moved: &[&Item]) {
    let moved: Vec<Item> = moved.iter().map(|&it| it.clone()).collect();
    canvas_bind_release(&moved);
}

fn release_forget() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    let a = block_new(&mut p, 1, ShapeKind::Rect, 0, 0, 50, 50);
    let b = block_new(&mut p, 2, ShapeKind::Rect, 200, 0, 50, 50);
    const XY: [f64; 4] = [25.0, 25.0, 225.0, 25.0];
    let l1 = line_new(&mut p, 3, &XY);
    let l2 = line_new(&mut p, 4, &XY);
    m(&a).start_id = 2; // not a line: kept
    m(&l1).start_id = 1;
    m(&l1).end_id = 2;
    m(&l2).start_id = 1;
    m(&l2).end_id = 2;
    release(&[&l1, &a, &l2, &b]);
    assert_eq!(m(&l1).start_id, 1);
    assert_eq!(m(&l1).end_id, 2);
    release(&[&l1, &a, &l2]);
    assert_eq!(m(&l1).start_id, 1);
    assert_eq!(m(&l1).end_id, 0);
    assert_eq!(m(&l2).end_id, 0);
    m(&l2).end_id = 2;
    release(&[&l1, &l2, &b]);
    assert_eq!(m(&l2).start_id, 0);
    assert_eq!(m(&l2).end_id, 2);
    release(&[&l1, &l2, &a]);
    assert_eq!(m(&a).start_id, 2);
    release(&[]);

    assert_eq!(m(&l2).end_id, 0); // b stayed behind
    m(&l1).end_id = 1;
    m(&l2).end_id = 2;
    forget(Some(&p.fixed), 1);
    assert_eq!(m(&l1).start_id, 0);
    assert_eq!(m(&l1).end_id, 0);
    assert_eq!(m(&l2).end_id, 2);
    forget(Some(&p.fixed), 2);
    assert_eq!(m(&l2).end_id, 0);
    assert_eq!(m(&a).start_id, 0);
    m(&l2).end_id = 2;
    forget(None, 2);
    assert_eq!(m(&l2).end_id, 2);
    page_clear(p);
}

fn outlines() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    // A circle: a start aimed down-right lands on the circle, not the
    // box's corner
    block_new(&mut p, 1, ShapeKind::Ellipse, 100, 100, 200, 200);
    let line = line_new(&mut p, 3, &[200.0, 200.0, 500.0, 500.0]);
    // A text box: its box's corner
    let text = item_new(&mut p, 2);
    {
        let mut t = m(&text);
        t.kind = BlockKind::Text;
        t.x = 400;
        t.y = 100;
        t.w = 100;
        t.h = 100;
    }
    place(&text);
    set_content_size(&text, 100, 100);
    let l2 = line_new(&mut p, 4, &[450.0, 150.0, 650.0, 350.0]);
    page_show(&p);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 1);
    let a = point_of(&line, 0);
    assert!(a.x > 270.0);
    assert!(a.x < 280.0);
    attach(Some(&p.fixed), Some(&l2));
    assert_eq!(m(&l2).start_id, 2);
    let a = point_of(&l2, 0);
    assert!(a.x > 503.0);
    assert!(a.y > 203.0);
    page_clear(p);
}

fn ends() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    let _zero = block_new(&mut p, 0, ShapeKind::Rect, 0, 0, 60, 60);
    block_new(&mut p, 2, ShapeKind::Rect, 400, 100, 100, 100);
    let turned = block_new(&mut p, 5, ShapeKind::Rect, 100, 290, 200, 20);
    m(&turned).angle = 45.0;
    place(&turned);
    block_new(&mut p, 6, ShapeKind::Rect, 600, 300, 100, 100);
    // The end bound, the start free: aimed at the start
    let line = line_new(&mut p, 3, &[100.0, 150.0, 450.0, 150.0]);
    page_show(&p);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 0);
    assert_eq!(m(&line).end_id, 2);
    assert_point(&line, 1, 394.0, 150.0);
    assert_point(&line, 0, 100.0, 150.0);
    // The block moved down a little: the end follows in y only
    m(&p.it[1]).y = 110;
    place(&p.it[1]);
    follow(Some(&p.fixed));
    let e = point_of(&line, 1);
    assert!((e.x - 394.5).abs() <= 1.0);
    assert!(e.y > 152.0);
    // An id of 0 binds nothing, even with a block of id 0
    set_points(&line, &[30.0, 100.0, 450.0, 150.0]);
    m(&line).start_id = 0;
    follow(Some(&p.fixed));
    assert_point(&line, 0, 30.0, 100.0);
    // Within 8 below a block: bound
    set_points(&line, &[450.0, 217.0, 450.0, 400.0]);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 2);
    // A turned block: bound along its turned length, not across it
    let (c, cy, d) = (200.0, 300.0, 80.0 * std::f64::consts::SQRT_2 / 2.0);
    set_points(&line, &[c + d, cy + d, 500.0, 600.0]);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 5);
    set_points(&line, &[c - d, cy + d, 500.0, 600.0]);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).start_id, 0);
    // Points between: each end aimed at its neighbour
    set_points(&line, &[100.0, 100.0, 200.0, 450.0, 300.0, 150.0, 450.0, 150.0]);
    attach(Some(&p.fixed), Some(&line));
    assert_eq!(m(&line).end_id, 2);
    assert_near(&line, 3, 394.5, 156.3, 1.0); // (the block now at y 110)
                                              // Both ends bound to one block: left as drawn, even with a point out
    set_points(&line, &[420.0, 130.0, 300.0, 150.0, 480.0, 170.0]);
    let (s0, s2) = (point_of(&line, 0), point_of(&line, 2));
    m(&line).start_id = 2;
    m(&line).end_id = 2;
    follow(Some(&p.fixed));
    assert_near(&line, 0, s0.x, s0.y, 1e-6);
    assert_near(&line, 2, s2.x, s2.y, 1e-6);
    // The start moved onto a block, the end over another not bound: the
    // start's block
    set_points(&line, &[450.0, 150.0, 650.0, 350.0]);
    m(&line).start_id = 0;
    m(&line).end_id = 0;
    attach_end(Some(&p.fixed), &line, false);
    assert_eq!(m(&line).start_id, 2);
    assert_eq!(m(&line).end_id, 0);
    page_clear(p);
}
