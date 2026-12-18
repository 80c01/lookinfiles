//! canvas_bind: the ends of a line drawn on blocks bound to them and put on
//! their outlines (a rectangle, an ellipse, a turned shape, a text box
//! whose frame is larger than its box), aimed at the next point or the
//! other block's centre; both ends on one block left as drawn; one end
//! moved; the bound ends following a block moved; ends let go when their
//! block stays behind or leaves the page.

use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_bind::*;
use lookin::canvas::canvas_doc::CanvasPoint;
use lookin::canvas::canvas_draw::{canvas_draw_get_points, canvas_draw_set_points};
use lookin::canvas::canvas_item::canvas_item_place;
use lookin::canvas::canvas_page_private::*;
use lookin::glib::{array_from, array_items, g_array_unref};
use std::ptr::null_mut;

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

type Item = *mut CanvasItem;

/// The item behind a pointer of the page (alive until page_clear())
fn m(it: Item) -> &'static mut CanvasItem {
    // SAFETY: an item of the page, freed only by page_clear()
    unsafe { &mut *it }
}

struct Page {
    win: *mut GtkWidget,
    fixed: *mut GtkWidget,
    it: Vec<Item>,
}

fn item_new(p: &mut Page, id: i32) -> Item {
    // SAFETY: a zeroed CanvasItem (g_new0), GTK started
    unsafe {
        let it = glib::ffi::g_malloc0(std::mem::size_of::<CanvasItem>()) as Item;
        p.it.push(it);
        (*it).id = id;
        (*it).active_point = -1;
        (*it).stroke_width = 2;
        (*it).kind = CANVAS_BLOCK_SHAPE;
        (*it).frame = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*it).content = g::gtk_drawing_area_new();
        g::gtk_box_append((*it).frame.cast(), (*it).content);
        glib::gobject_ffi::g_object_set_data((*it).frame.cast(), ITEM_KEY.as_ptr(), it.cast());
        g::gtk_fixed_put(p.fixed.cast(), (*it).frame, 0.0, 0.0);
        it
    }
}

fn place(it: Item) {
    // SAFETY: an item of the page
    unsafe { canvas_item_place(it) };
}

fn block_new(p: &mut Page, id: i32, shape: i32, x: i32, y: i32, w: i32, h: i32) -> Item {
    let it = item_new(p, id);
    let i = m(it);
    i.shape_type = shape;
    i.x = x;
    i.y = y;
    i.w = w;
    i.h = h;
    place(it);
    it
}

fn set_points(line: Item, xy: &[f64]) {
    let pts: Vec<CanvasPoint> = xy.chunks(2).map(|q| CanvasPoint { x: q[0], y: q[1] }).collect();
    // SAFETY: an item, an array of CanvasPoint
    unsafe {
        let a = array_from(&pts);
        canvas_draw_set_points(line, a);
        g_array_unref(a);
    }
}

fn line_new(p: &mut Page, id: i32, xy: &[f64]) -> Item {
    let it = item_new(p, id);
    m(it).shape_type = CANVAS_SHAPE_ARROW;
    set_points(it, xy);
    it
}

fn page_init() -> Page {
    // SAFETY: GTK started
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 700, 500);
        let fixed = g::gtk_fixed_new();
        g::gtk_window_set_child(win.cast(), fixed);
        Page { win, fixed, it: Vec::new() }
    }
}

fn page_show(p: &Page) {
    // SAFETY: the page's window and first item
    unsafe {
        g::gtk_window_present(p.win.cast());
        for _ in 0..50 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        while g::gtk_widget_get_width((*p.it[0]).frame) == 0 {
            glib::ffi::g_main_context_iteration(null_mut(), 1);
        }
    }
}

fn page_clear(p: Page) {
    // SAFETY: the page's window and items, freed once
    unsafe {
        g::gtk_window_destroy(p.win.cast());
        for it in p.it {
            if !(*it).points.is_null() {
                g_array_unref((*it).points);
            }
            glib::ffi::g_free(it.cast());
        }
    }
}

/// Point i of line, page coordinates
fn point_of(line: Item, i: usize) -> CanvasPoint {
    // SAFETY: an item; the array dropped after the read
    unsafe {
        let pts = canvas_draw_get_points(line);
        assert!(!pts.is_null());
        let items = array_items::<CanvasPoint>(pts);
        assert!(i < items.len());
        let q = items[i];
        g_array_unref(pts);
        q
    }
}

fn assert_near(line: Item, i: usize, x: f64, y: f64, tol: f64) {
    let q = point_of(line, i);
    assert!((q.x - x).abs() <= tol, "x {} != {x}", q.x);
    assert!((q.y - y).abs() <= tol, "y {} != {y}", q.y);
}

fn assert_point(line: Item, i: usize, x: f64, y: f64) {
    assert_near(line, i, x, y, 1e-6);
}

fn attach(fixed: *mut GtkWidget, line: Item) {
    // SAFETY: NULL or the page's surface, NULL or an item
    unsafe { canvas_bind_attach(fixed, line) };
}

fn attach_end(fixed: *mut GtkWidget, line: Item, end: bool) {
    // SAFETY: the page's surface, an item
    unsafe { canvas_bind_attach_end(fixed, line, end.into()) };
}

fn follow(fixed: *mut GtkWidget) {
    // SAFETY: NULL or the page's surface
    unsafe { canvas_bind_follow(fixed) };
}

fn forget(fixed: *mut GtkWidget, id: i32) {
    // SAFETY: NULL or the page's surface
    unsafe { canvas_bind_forget(fixed, id) };
}

fn attach_rect() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    // Two rectangles side by side, a line from one to the other
    block_new(&mut p, 1, CANVAS_SHAPE_RECT, 100, 100, 100, 100);
    block_new(&mut p, 2, CANVAS_SHAPE_RECT, 400, 100, 100, 100);
    let line = line_new(&mut p, 3, &[150.0, 130.0, 450.0, 170.0]);
    page_show(&p);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 1);
    assert_eq!(m(line).end_id, 2);
    // Aimed at the other block's centre, 6 off the outline
    assert_point(line, 0, 206.0, 150.0);
    assert_point(line, 1, 394.0, 150.0);
    // The second block moved down: the end follows, the start too
    m(p.it[1]).y = 300;
    place(p.it[1]);
    follow(p.fixed);
    let b = point_of(line, 1);
    let a = point_of(line, 0);
    assert!(b.y > (300 - 7) as f64);
    assert!(b.x < 450.0);
    assert!(a.y > 150.0);
    // Ends near (within 8) still bind; farther not
    let l2 = line_new(&mut p, 4, &[95.0, 150.0, 300.0, 150.0]);
    attach(p.fixed, l2);
    assert_eq!(m(l2).start_id, 1);
    assert_eq!(m(l2).end_id, 0);
    // Aimed at the free end
    assert_point(l2, 0, 206.0, 150.0);
    assert_point(l2, 1, 300.0, 150.0);
    let l3 = line_new(&mut p, 5, &[91.0, 150.0, 300.0, 150.0]);
    attach(p.fixed, l3);
    assert_eq!(m(l3).start_id, 0);
    // No surface, no line: nothing
    m(l3).start_id = 9;
    attach(null_mut(), l3);
    attach(p.fixed, null_mut());
    assert_eq!(m(l3).start_id, 9);
    page_clear(p);
}

fn set_content_size(it: Item, w: i32, h: i32) {
    // SAFETY: the item's content
    unsafe { g::gtk_widget_set_size_request(m(it).content, w, h) };
}

fn attach_shapes() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    let ellipse = block_new(&mut p, 1, CANVAS_SHAPE_ELLIPSE, 100, 100, 200, 100);
    let text = item_new(&mut p, 2);
    {
        let t = m(text);
        t.kind = CANVAS_BLOCK_TEXT;
        t.x = 450;
        t.y = 100;
        t.w = 50;
        t.h = 50;
    }
    place(text);
    // Its frame larger than its box
    set_content_size(text, 100, 100);
    // Three points: each end aimed at the middle one
    let line = line_new(&mut p, 3, &[200.0, 150.0, 380.0, 150.0, 540.0, 190.0]);
    page_show(&p);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 1);
    assert_eq!(m(line).end_id, 2);
    // On the ellipse (radius 100 across, drawn as a polygon), 6 out
    assert_near(line, 0, 305.5, 150.0, 0.6);
    assert_near(line, 1, 380.0, 150.0, 1.2); // (the block fitted to whole pixels)
    // On the text frame's left side
    let e = point_of(line, 2);
    assert!((e.x - 445.0).abs() <= 1e-6); // (the line fitted to whole pixels)
    assert!(e.y > 140.0);
    assert!(e.y < 200.0);

    // A turned rectangle: bound where its turned box is
    {
        let el = m(ellipse);
        el.shape_type = CANVAS_SHAPE_RECT;
        el.w = 200;
        el.h = 20;
        el.y = 140;
        el.angle = 90.0;
    }
    place(ellipse);
    let l2 = line_new(&mut p, 4, &[200.0, 230.0, 200.0, 400.0]);
    attach(p.fixed, l2);
    assert_eq!(m(l2).start_id, 1);
    // Its bottom end, turned: 100 below the centre, 6 out
    assert_point(l2, 0, 200.0, 256.0);
    page_clear(p);
}

fn one_block() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    block_new(&mut p, 1, CANVAS_SHAPE_DIAMOND, 100, 100, 200, 200);
    // A pencil stroke over the block: not a block to bind to
    let pencil = item_new(&mut p, 7);
    {
        let pc = m(pencil);
        pc.shape_type = CANVAS_SHAPE_FREEHAND;
        pc.x = 150;
        pc.y = 150;
        pc.w = 100;
        pc.h = 100;
    }
    place(pencil);
    let line = line_new(&mut p, 3, &[150.0, 150.0, 250.0, 250.0]);
    page_show(&p);
    attach(p.fixed, line);
    // Both ends on one block: the start only, put on the outline aimed
    // at the free end (the diamond's edge, 6 out)
    assert_eq!(m(line).start_id, 1);
    assert_eq!(m(line).end_id, 0);
    let s0 = point_of(line, 0);
    assert!(s0.x > 250.0);
    assert!((s0.x - s0.y).abs() <= 1e-6);
    assert_point(line, 1, 250.0, 250.0);
    // Bound at both ends to one block: left as drawn
    set_points(line, &[150.0, 150.0, 250.0, 250.0]);
    m(line).end_id = 1;
    follow(p.fixed);
    assert_point(line, 0, 150.0, 150.0);
    assert_point(line, 1, 250.0, 250.0);
    m(line).end_id = 0;
    m(line).start_id = 1;
    // The end moved: its own block, never the start's
    attach_end(p.fixed, line, true);
    assert_eq!(m(line).end_id, 0);
    m(line).start_id = 0;
    attach_end(p.fixed, line, true);
    assert_eq!(m(line).end_id, 1);
    assert_eq!(m(line).start_id, 0);
    attach_end(p.fixed, line, false);
    assert_eq!(m(line).start_id, 0);
    assert_eq!(m(line).end_id, 1);
    // Ids pointing at the pencil stroke or another line: not followed
    let before = [point_of(line, 0), point_of(line, 1)];
    m(line).start_id = 7;
    m(line).end_id = 3;
    follow(p.fixed);
    assert_point(line, 0, before[0].x, before[0].y);
    assert_point(line, 1, before[1].x, before[1].y);
    // An end on the diamond: put on its outline, aimed at the other end
    m(line).start_id = 1;
    m(line).end_id = 0;
    // SAFETY: the line's points read back, changed and set again
    unsafe {
        let pts = canvas_draw_get_points(line);
        let q = (*pts).data as *mut CanvasPoint;
        (*q.add(1)).x = 500.0;
        (*q.add(1)).y = 200.0;
        (*q).x = 200.0;
        (*q).y = 200.0;
        canvas_draw_set_points(line, pts);
        g_array_unref(pts);
    }
    follow(p.fixed);
    assert_point(line, 0, 306.0, 200.0);
    follow(null_mut());
    page_clear(p);
}

fn release(moved: &[Item]) {
    // SAFETY: an array of items, not owning them
    unsafe {
        let a = glib::ffi::g_ptr_array_new();
        for &it in moved {
            glib::ffi::g_ptr_array_add(a, it.cast());
        }
        canvas_bind_release(a.cast());
        glib::ffi::g_ptr_array_unref(a);
    }
}

fn release_forget() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    let a = block_new(&mut p, 1, CANVAS_SHAPE_RECT, 0, 0, 50, 50);
    let b = block_new(&mut p, 2, CANVAS_SHAPE_RECT, 200, 0, 50, 50);
    const XY: [f64; 4] = [25.0, 25.0, 225.0, 25.0];
    let l1 = line_new(&mut p, 3, &XY);
    let l2 = line_new(&mut p, 4, &XY);
    m(a).start_id = 2; // not a line: kept
    m(l1).start_id = 1;
    m(l1).end_id = 2;
    m(l2).start_id = 1;
    m(l2).end_id = 2;
    release(&[l1, a, l2, b]);
    assert_eq!(m(l1).start_id, 1);
    assert_eq!(m(l1).end_id, 2);
    release(&[l1, a, l2]);
    assert_eq!(m(l1).start_id, 1);
    assert_eq!(m(l1).end_id, 0);
    assert_eq!(m(l2).end_id, 0);
    m(l2).end_id = 2;
    release(&[l1, l2, b]);
    assert_eq!(m(l2).start_id, 0);
    assert_eq!(m(l2).end_id, 2);
    release(&[l1, l2, a]);
    assert_eq!(m(a).start_id, 2);
    // SAFETY: a NULL array
    unsafe { canvas_bind_release(null_mut()) };

    assert_eq!(m(l2).end_id, 0); // b stayed behind
    m(l1).end_id = 1;
    m(l2).end_id = 2;
    forget(p.fixed, 1);
    assert_eq!(m(l1).start_id, 0);
    assert_eq!(m(l1).end_id, 0);
    assert_eq!(m(l2).end_id, 2);
    forget(p.fixed, 2);
    assert_eq!(m(l2).end_id, 0);
    assert_eq!(m(a).start_id, 0);
    m(l2).end_id = 2;
    forget(null_mut(), 2);
    assert_eq!(m(l2).end_id, 2);
    page_clear(p);
}

fn outlines() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    // A circle: a start aimed down-right lands on the circle, not the
    // box's corner
    block_new(&mut p, 1, CANVAS_SHAPE_ELLIPSE, 100, 100, 200, 200);
    let line = line_new(&mut p, 3, &[200.0, 200.0, 500.0, 500.0]);
    // A text box: its box's corner
    let text = item_new(&mut p, 2);
    {
        let t = m(text);
        t.kind = CANVAS_BLOCK_TEXT;
        t.x = 400;
        t.y = 100;
        t.w = 100;
        t.h = 100;
    }
    place(text);
    set_content_size(text, 100, 100);
    let l2 = line_new(&mut p, 4, &[450.0, 150.0, 650.0, 350.0]);
    page_show(&p);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 1);
    let a = point_of(line, 0);
    assert!(a.x > 270.0);
    assert!(a.x < 280.0);
    attach(p.fixed, l2);
    assert_eq!(m(l2).start_id, 2);
    let a = point_of(l2, 0);
    assert!(a.x > 503.0);
    assert!(a.y > 203.0);
    page_clear(p);
}

fn ends() {
    if no_display() {
        return;
    }
    let mut p = page_init();
    let _zero = block_new(&mut p, 0, CANVAS_SHAPE_RECT, 0, 0, 60, 60);
    block_new(&mut p, 2, CANVAS_SHAPE_RECT, 400, 100, 100, 100);
    let turned = block_new(&mut p, 5, CANVAS_SHAPE_RECT, 100, 290, 200, 20);
    m(turned).angle = 45.0;
    place(turned);
    block_new(&mut p, 6, CANVAS_SHAPE_RECT, 600, 300, 100, 100);
    // The end bound, the start free: aimed at the start
    let line = line_new(&mut p, 3, &[100.0, 150.0, 450.0, 150.0]);
    page_show(&p);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 0);
    assert_eq!(m(line).end_id, 2);
    assert_point(line, 1, 394.0, 150.0);
    assert_point(line, 0, 100.0, 150.0);
    // The block moved down a little: the end follows in y only
    m(p.it[1]).y = 110;
    place(p.it[1]);
    follow(p.fixed);
    let e = point_of(line, 1);
    assert!((e.x - 394.5).abs() <= 1.0);
    assert!(e.y > 152.0);
    // An id of 0 binds nothing, even with a block of id 0
    set_points(line, &[30.0, 100.0, 450.0, 150.0]);
    m(line).start_id = 0;
    follow(p.fixed);
    assert_point(line, 0, 30.0, 100.0);
    // Within 8 below a block: bound
    set_points(line, &[450.0, 217.0, 450.0, 400.0]);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 2);
    // A turned block: bound along its turned length, not across it
    let (c, cy, d) = (200.0, 300.0, 80.0 * std::f64::consts::SQRT_2 / 2.0);
    set_points(line, &[c + d, cy + d, 500.0, 600.0]);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 5);
    set_points(line, &[c - d, cy + d, 500.0, 600.0]);
    attach(p.fixed, line);
    assert_eq!(m(line).start_id, 0);
    // Points between: each end aimed at its neighbour
    set_points(line, &[100.0, 100.0, 200.0, 450.0, 300.0, 150.0, 450.0, 150.0]);
    attach(p.fixed, line);
    assert_eq!(m(line).end_id, 2);
    assert_near(line, 3, 394.5, 156.3, 1.0); // (the block now at y 110)
    // Both ends bound to one block: left as drawn, even with a point out
    set_points(line, &[420.0, 130.0, 300.0, 150.0, 480.0, 170.0]);
    let (s0, s2) = (point_of(line, 0), point_of(line, 2));
    m(line).start_id = 2;
    m(line).end_id = 2;
    follow(p.fixed);
    assert_near(line, 0, s0.x, s0.y, 1e-6);
    assert_near(line, 2, s2.x, s2.y, 1e-6);
    // The start moved onto a block, the end over another not bound: the
    // start's block
    set_points(line, &[450.0, 150.0, 650.0, 350.0]);
    m(line).start_id = 0;
    m(line).end_id = 0;
    attach_end(p.fixed, line, false);
    assert_eq!(m(line).start_id, 2);
    assert_eq!(m(line).end_id, 0);
    page_clear(p);
}
