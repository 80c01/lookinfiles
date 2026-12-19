//! canvas_drag: a point of a line removed; the tools on a press (a shape
//! drawn, a pencil stroke, a text box, a table, the eraser); a block moved
//! by its body or grip, resized by a handle, a click on a selected block, a
//! locked block kept in place; the turn handle; a press on the empty page
//! (a band pending, a double click: a text box, a click: deselects); the
//! pointer kept; files dropped. The controllers' signals are emitted (the
//! drag's moves are relative to its start).

use crate::support::canvas_page_test::{item_frame, page_test_close, page_test_doc, page_test_items, page_test_open, page_test_png, page_test_run, page_test_surface, PageTest};
use crate::support::display::no_display;
use crate::support::{cstr, setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_drag::canvas_drag_remove_point;
use lookin::canvas::canvas_draw::canvas_draw_get_points;
use lookin::canvas::canvas_item::{canvas_item_handle_side, canvas_item_is_grip, canvas_item_select, canvas_item_set_locked};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use std::ffi::c_int;
use std::ptr::null_mut;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "canvas_drag",
    display: true,
    cases: &[
        ("remove_point", remove_point),
        ("tools", tools),
        ("move", move_case),
        ("resize", resize),
        ("points_and_turn", points_and_turn),
        ("page_clicks", page_clicks),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn controller(t: &PageTest, ty: glib::ffi::GType, button: u32) -> *mut gobject::GObject {
    let mut found: *mut gobject::GObject = null_mut();
    // SAFETY: the surface's controllers
    unsafe {
        let list = g::gtk_widget_observe_controllers(page_test_surface(t));
        let mut i = 0;
        while i < gtk4::gio::ffi::g_list_model_get_n_items(list) && found.is_null() {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i) as *mut gobject::GObject;
            if gobject::g_type_check_instance_is_a(c.cast(), ty) != 0
                && (gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_single_get_type()) == 0
                    || g::gtk_gesture_single_get_button(c.cast()) == button)
            {
                found = c;
            }
            gobject::g_object_unref(c);
            i += 1;
        }
        gobject::g_object_unref(list.cast());
    }
    assert!(!found.is_null());
    found
}

const PRIMARY: u32 = gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as u32;

fn drag_gesture(t: &PageTest) -> *mut gobject::GObject {
    // SAFETY: a type getter
    controller(t, unsafe { g::gtk_gesture_drag_get_type() }, PRIMARY)
}

fn emit2(o: *mut gobject::GObject, signal: &str, a: f64, b: f64) {
    let s = cstr(signal);
    // SAFETY: a signal taking two doubles
    unsafe { gobject::g_signal_emit_by_name(o, s.as_ptr(), a, b) };
}

fn begin(t: &PageTest, x: f64, y: f64) {
    emit2(drag_gesture(t), "drag-begin", x, y);
}

fn update(t: &PageTest, dx: f64, dy: f64) {
    emit2(drag_gesture(t), "drag-update", dx, dy);
}

fn end(t: &PageTest, dx: f64, dy: f64) {
    emit2(drag_gesture(t), "drag-end", dx, dy);
    page_test_run(20);
}

fn pressed(t: &PageTest, n: c_int, x: f64, y: f64) {
    // The click gesture of the drag (button 1), not the menu's
    // SAFETY: a type getter; the gesture's "pressed" takes (int, double,
    // double)
    unsafe {
        let click = controller(t, g::gtk_gesture_click_get_type(), PRIMARY);
        assert_eq!(g::gtk_event_controller_get_propagation_phase(click.cast()), g::GTK_PHASE_CAPTURE);
        gobject::g_signal_emit_by_name(click, c"pressed".as_ptr(), n, x, y);
    }
    page_test_run(20);
}

fn item(t: &PageTest, i: usize) -> CanvasItemRef {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i].clone()
}

fn n_items(t: &PageTest) -> usize {
    page_test_items(t).len()
}

/// a is the item b
fn same(a: Option<CanvasItemRef>, b: &CanvasItemRef) -> bool {
    a.is_some_and(|a| Rc::ptr_eq(&a, b))
}

/// The block drawn by the current tool
fn draw_item(p: &CanvasPage) -> Option<CanvasItemRef> {
    p.drag.borrow().draw_item.clone()
}

/// The block dragged
fn drag_item(p: &CanvasPage) -> Option<CanvasItemRef> {
    p.drag.borrow().item.clone()
}

/// The frame of a block
fn frame(it: &CanvasItemRef) -> gtk4::Widget {
    it.borrow().frame_widget().expect("a frame")
}

/// The centre of w on the surface
fn centre(t: &PageTest, w: Option<gtk4::Widget>) -> (f64, f64) {
    let w = w.expect("a widget");
    let pin = gtk4::graphene::Point::new(w.width() as f32 / 2.0, w.height() as f32 / 2.0);
    let out = w.compute_point(t.page.surface(), &pin).expect("a point on the surface");
    (out.x() as f64, out.y() as f64)
}

fn side_handle(w: &gtk4::Widget, want_sx: c_int, want_sy: c_int) -> Option<gtk4::Widget> {
    if canvas_item_handle_side(w) == Some((want_sx, want_sy)) {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(w) = c {
        if let Some(f) = side_handle(&w, want_sx, want_sy) {
            return Some(f);
        }
        c = w.next_sibling();
    }
    None
}

fn grip_of(w: &gtk4::Widget) -> Option<gtk4::Widget> {
    if canvas_item_is_grip(w) {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(w) = c {
        if let Some(f) = grip_of(&w) {
            return Some(f);
        }
        c = w.next_sibling();
    }
    None
}

/// it the only block selected (canvas_page_select_alone() selects groups
/// only)
fn select_only(p: &CanvasPage, it: &CanvasItemRef) {
    canvas_page_selection_clear(p);
    canvas_item_select(it);
}

fn focus(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's window
    unsafe { g::gtk_root_get_focus(t.win.cast()) }
}

fn points(it: &CanvasItemRef) -> Vec<CanvasPoint> {
    canvas_draw_get_points(Some(&it.borrow())).expect("points")
}

fn n_points(it: &CanvasItemRef) -> u32 {
    it.borrow().points.len() as u32
}

/// 0: a rectangle, 1: an ellipse (far apart), 2: a text box, 3: a line of
/// four points, 4: a locked rectangle
fn open_page() -> PageTest {
    let mut doc = CanvasDoc::new();
    doc.add_shape(100, 100, 80, 60, CANVAS_SHAPE_RECT);
    doc.add_shape(500, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
    doc.add_text(100, 400, 200, "Hello");
    let line = doc.add_shape(400, 300, 120, 120, CANVAS_SHAPE_LINE);
    let pts = [
        CanvasPoint { x: 16.0, y: 16.0 },
        CanvasPoint { x: 40.0, y: 100.0 },
        CanvasPoint { x: 80.0, y: 20.0 },
        CanvasPoint { x: 104.0, y: 104.0 },
    ];
    line.points.extend_from_slice(&pts[..4]);
    doc.add_shape(600, 400, 50, 50, CANVAS_SHAPE_RECT).locked = true;
    let t = page_test_open(doc);
    t.page.snap_grid.set(false);
    t
}

fn remove_point() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let line = item(&t, 3);
    // Not selected alone: no
    canvas_page_selection_clear(p);
    assert!(!canvas_drag_remove_point(p, Some(&line), 1));
    select_only(p, &line);
    canvas_page_select_toggle(p, Some(&item(&t, 0)));
    assert!(!canvas_drag_remove_point(p, Some(&line), 1));
    // Alone: a middle point goes, with undo
    select_only(p, &line);
    line.borrow_mut().active_point = 2;
    assert!(!p.history.borrow().can_undo());
    assert!(canvas_drag_remove_point(p, Some(&line), 1));
    assert_eq!(n_points(&line), 3);
    assert_eq!(line.borrow().active_point, -1);
    assert!(p.history.borrow().can_undo());
    assert!(p.dirty.get());
    // Not the ends, not past them
    assert!(!canvas_drag_remove_point(p, Some(&line), 0));
    assert!(!canvas_drag_remove_point(p, Some(&line), 2));
    assert!(!canvas_drag_remove_point(p, Some(&line), 7));
    assert_eq!(n_points(&line), 3);
    // Locked: no
    canvas_item_set_locked(&line, true);
    assert!(!canvas_drag_remove_point(p, Some(&line), 1));
    canvas_item_set_locked(&line, false);
    // Not a line: no
    select_only(p, &item(&t, 0));
    assert!(!canvas_drag_remove_point(p, Some(&item(&t, 0)), 1));
    // Undone: the point back
    canvas_page_undo(p, false);
    let line = item(&t, 3);
    assert_eq!(n_points(&line), 4);
    page_test_close(t);
}

fn tools() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    // A rectangle: drawn from the press; a click gives the default
    // size, then Select and the shape selected
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    begin(&t, 250.0, 220.0);
    assert!(draw_item(p).is_some());
    assert_eq!(n_items(&t), 6);
    let it = item(&t, 5);
    assert!(same(draw_item(p), &it));
    assert_eq!(it.borrow().shape_type, CANVAS_SHAPE_RECT);
    end(&t, 0.0, 0.0);
    assert!(draw_item(p).is_none());
    assert_eq!(p.tool.get(), CANVAS_TOOL_SELECT);
    assert_eq!(it.borrow().x, 250);
    assert_eq!(it.borrow().y, 220);
    assert_eq!(it.borrow().w, 160);
    assert_eq!(it.borrow().h, 100);
    assert_eq!(focus(&t), item_frame(&it));
    assert!(p.dirty.get());
    // An arrow from a block: bound to it
    canvas_page_set_tool(p, CANVAS_TOOL_ARROW);
    begin(&t, 140.0, 130.0);
    let it = draw_item(p).expect("a block drawn");
    assert_eq!(it.borrow().shape_type, CANVAS_SHAPE_ARROW);
    end(&t, 0.0, 0.0);
    assert_eq!(it.borrow().start_id, item(&t, 0).borrow().id);
    // The pencil: a point at the press, the tool kept
    canvas_page_set_tool(p, CANVAS_TOOL_PENCIL);
    begin(&t, 30.0, 40.0);
    let it = draw_item(p).expect("a block drawn");
    assert_eq!(it.borrow().shape_type, CANVAS_SHAPE_FREEHAND);
    assert_eq!(n_points(&it), 1);
    end(&t, 0.0, 0.0);
    assert_eq!(p.tool.get(), CANVAS_TOOL_PENCIL);
    assert_eq!(n_points(&it), 2);
    // Text box and table at the press, Select back
    let n = n_items(&t);
    canvas_page_set_tool(p, CANVAS_TOOL_TEXT);
    begin(&t, 33.0, 500.0);
    assert_eq!(p.tool.get(), CANVAS_TOOL_SELECT);
    assert_eq!(n_items(&t), n + 1);
    let it = item(&t, n);
    assert_eq!(it.borrow().kind, CANVAS_BLOCK_TEXT);
    assert_eq!(it.borrow().x, 33);
    assert_eq!(it.borrow().y, 500);
    end(&t, 0.0, 0.0);
    canvas_page_set_tool(p, CANVAS_TOOL_TABLE);
    begin(&t, 700.0, 40.0);
    assert_eq!(p.tool.get(), CANVAS_TOOL_SELECT);
    let it = item(&t, n + 1);
    assert_eq!(it.borrow().kind, CANVAS_BLOCK_TABLE);
    assert_eq!(it.borrow().x, 700);
    let doc = page_test_doc(&t);
    let table = &doc.blocks[n + 1];
    assert_eq!(table.table_rows, 3);
    assert_eq!(table.table_cols, 3);
    end(&t, 0.0, 0.0);
    // The eraser: the block under the press; not a locked one
    let n = n_items(&t);
    canvas_page_set_tool(p, CANVAS_TOOL_ERASER);
    begin(&t, 520.0, 130.0);
    assert!(p.drag.borrow().erasing);
    assert_eq!(n_items(&t), n - 1);
    begin(&t, 620.0, 420.0);
    assert_eq!(n_items(&t), n - 1);
    begin(&t, 5.0, 590.0);
    assert_eq!(n_items(&t), n - 1);
    end(&t, 0.0, 0.0);
    assert!(!p.drag.borrow().erasing);
    assert_eq!(p.tool.get(), CANVAS_TOOL_ERASER);
    // No note: the tools do nothing
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    let dir = p.dir.take();
    begin(&t, 250.0, 220.0);
    assert!(draw_item(p).is_none());
    end(&t, 0.0, 0.0);
    *p.dir.borrow_mut() = dir.clone();
    assert_eq!(n_items(&t), n - 1);
    page_test_close(t);
}

fn move_case() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let rect = item(&t, 0);
    let ell = item(&t, 1);
    // A shape moved by its body, the selection along
    canvas_item_select(&ell);
    canvas_page_select_toggle(p, Some(&rect));
    begin(&t, 140.0, 130.0);
    assert!(same(drag_item(p), &rect));
    assert!(!p.drag.borrow().resize);
    update(&t, 30.0, -20.0);
    assert_eq!(rect.borrow().x, 130);
    assert_eq!(rect.borrow().y, 80);
    assert_eq!(ell.borrow().x, 530);
    assert_eq!(ell.borrow().y, 80);
    // At the page edge: the blocks keep their places
    update(&t, -500.0, -300.0);
    assert_eq!(rect.borrow().x, 0);
    assert_eq!(rect.borrow().y, 0);
    assert_eq!(ell.borrow().x, 400);
    assert_eq!(ell.borrow().y, 0);
    update(&t, 30.0, -20.0);
    end(&t, 30.0, -20.0);
    assert!(drag_item(p).is_none());
    assert!(p.history.borrow().can_undo());
    canvas_page_undo(p, false);
    page_test_run(50);
    let rect = item(&t, 0);
    let ell = item(&t, 1);
    assert_eq!(rect.borrow().x, 100);
    // Snapped to the grid when it is on
    p.snap_grid.set(true);
    canvas_item_select(&rect);
    begin(&t, 140.0, 130.0);
    assert!(same(drag_item(p), &rect));
    update(&t, 45.0, 3.0);
    assert_eq!(rect.borrow().x, 144);
    end(&t, 45.0, 3.0);
    p.snap_grid.set(false);
    // A click on a selected block, no move: that block alone
    canvas_item_select(&rect);
    canvas_page_select_toggle(p, Some(&ell));
    canvas_item_select(&ell);
    let (ex, ey) = (ell.borrow().x, ell.borrow().y);
    begin(&t, (ex + 30) as f64, (ey + 30) as f64);
    end(&t, 0.0, 0.0);
    let sel = canvas_page_selected(p);
    assert_eq!(sel.len(), 1);
    assert!(Rc::ptr_eq(&sel[0], &ell));
    // A text box: by its grip, not its text
    let text = item(&t, 2);
    let (gx, gy) = centre(&t, grip_of(&frame(&text)));
    begin(&t, gx, gy);
    assert!(same(drag_item(p), &text));
    // (up to y 200: no edge nor centre of another block within the
    // snap distance, whatever the text's height in the fonts installed)
    update(&t, 24.0, -200.0);
    end(&t, 24.0, -200.0);
    assert_eq!(text.borrow().x, 124);
    assert_eq!(text.borrow().y, 200);
    let (tx, ty) = (text.borrow().x, text.borrow().y);
    begin(&t, (tx + 50) as f64, (ty + 30) as f64);
    assert!(drag_item(p).is_none());
    end(&t, 0.0, 0.0);
    // A locked block: selected, not moved
    let locked = item(&t, 4);
    begin(&t, 620.0, 420.0);
    assert!(drag_item(p).is_none());
    assert_eq!(focus(&t), item_frame(&locked));
    end(&t, 0.0, 0.0);
    assert_eq!(locked.borrow().x, 600);
    page_test_close(t);
}

fn resize() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let rect = item(&t, 0);
    canvas_item_select(&rect);
    page_test_run(50);
    // The bottom-right corner: bigger
    let (hx, hy) = centre(&t, side_handle(&frame(&rect), 1, 1));
    begin(&t, hx, hy);
    assert!(p.drag.borrow().resize);
    update(&t, 20.0, 10.0);
    assert_eq!(rect.borrow().x, 100);
    assert_eq!(rect.borrow().w, 100);
    assert_eq!(rect.borrow().h, 70);
    end(&t, 20.0, 10.0);
    assert!(p.history.borrow().can_undo());
    // The top-left one: the bottom-right kept, stopped at the page edge
    let (hx, hy) = centre(&t, side_handle(&frame(&rect), -1, -1));
    begin(&t, hx, hy);
    update(&t, -150.0, -30.0);
    assert_eq!(rect.borrow().x, 0);
    assert_eq!(rect.borrow().w, 200);
    assert_eq!(rect.borrow().y, 70);
    assert_eq!(rect.borrow().h, 100);
    // Not below the smallest size
    update(&t, 400.0, 400.0);
    assert_eq!(rect.borrow().w, MIN_SHAPE_SIZE);
    assert_eq!(rect.borrow().h, MIN_SHAPE_SIZE);
    end(&t, 400.0, 400.0);
    // A text box: its width, at least MIN_TEXT_WIDTH
    let text = item(&t, 2);
    canvas_item_select(&text);
    page_test_run(50);
    let (hx, hy) = centre(&t, side_handle(&frame(&text), 1, 1));
    begin(&t, hx, hy);
    assert!(p.drag.borrow().resize);
    update(&t, 40.0, 25.0);
    assert_eq!(text.borrow().w, 240);
    update(&t, -500.0, 0.0);
    assert_eq!(text.borrow().w, MIN_TEXT_WIDTH);
    end(&t, -500.0, 0.0);
    page_test_close(t);
}

fn points_and_turn() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let line = item(&t, 3);
    select_only(p, &line);
    canvas_item_select(&line);
    // A point dragged: moved, active, its end let go
    let (pt, lx, ly) = {
        let l = line.borrow();
        (l.points[2], l.x as f64, l.y as f64)
    };
    let px = lx + pt.x;
    let py = ly + pt.y;
    begin(&t, px, py);
    assert!(same(drag_item(p), &line));
    assert_eq!(p.drag.borrow().point, 2);
    update(&t, 10.0, 30.0);
    let now = points(&line);
    assert!((now[2].x - (px + 10.0)).abs() <= 1e-6);
    assert!((now[2].y - (py + 30.0)).abs() <= 1e-6);
    end(&t, 10.0, 30.0);
    assert_eq!(line.borrow().active_point, 2);
    assert!(drag_item(p).is_none());
    assert!(p.history.borrow().can_undo());
    // A segment middle clicked, no drag: no new point
    let now = points(&line);
    let (a, b) = (now[0], now[1]);
    let mx = (a.x + b.x) / 2.0;
    let my = (a.y + b.y) / 2.0;
    begin(&t, mx, my);
    assert!(p.drag.borrow().point_added);
    assert_eq!(n_points(&line), 5);
    end(&t, 0.0, 0.0);
    assert_eq!(n_points(&line), 4);
    assert_eq!(line.borrow().active_point, -1);
    // Dragged: a new point
    begin(&t, mx, my);
    update(&t, -5.0, 5.0);
    end(&t, -5.0, 5.0);
    assert_eq!(n_points(&line), 5);
    assert_eq!(line.borrow().active_point, 1);
    // A double click on a middle point removes it
    let now = points(&line);
    pressed(&t, 2, now[1].x, now[1].y);
    assert_eq!(n_points(&line), 4);
    assert!(p.drag.borrow().press_taken);
    begin(&t, 0.0, 0.0); // that press: left alone
    assert!(!p.drag.borrow().press_taken);
    assert!(drag_item(p).is_none());
    // The turn handle of the selected shape
    let rect = item(&t, 0);
    canvas_item_select(&rect);
    page_test_run(50);
    let hx = rect.borrow().x as f64 + rect.borrow().w as f64 / 2.0;
    let hy = rect.borrow().y as f64 - 18.0;
    begin(&t, hx, hy);
    assert!(p.drag.borrow().rotate);
    assert!(same(drag_item(p), &rect));
    end(&t, 0.0, 0.0);
    assert!(!p.drag.borrow().rotate);
    assert!(drag_item(p).is_none());
    page_test_close(t);
}

unsafe extern "C" fn unref(o: glib::ffi::gpointer) {
    gobject::g_object_unref(o.cast());
}

fn page_clicks() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    // SAFETY: the test's page and its items; the value and file list made
    // and freed here
    unsafe {
        // A press on the empty page: a band may follow
        canvas_item_select(&item(&t, 0));
        pressed(&t, 1, 300.0, 30.0);
        let sel = canvas_page_selected(p);
        assert!(sel.is_empty());
        begin(&t, 300.0, 30.0);
        assert!(p.drag.borrow().band_pending);
        assert_eq!(p.drag.borrow().band_x0, 300.0);
        end(&t, 0.0, 0.0);
        assert!(!p.drag.borrow().band_pending);
        assert!(p.drag.borrow().band.is_none());
        // A double click: a new text box there
        let n = n_items(&t);
        pressed(&t, 2, 310.0, 40.0);
        assert!(p.drag.borrow().press_taken);
        assert_eq!(n_items(&t), n + 1);
        let it = item(&t, n);
        assert_eq!(it.borrow().kind, CANVAS_BLOCK_TEXT);
        assert_eq!(it.borrow().x, 310);
        assert_eq!(it.borrow().y, 40);
        begin(&t, 310.0, 40.0);
        assert!(!p.drag.borrow().band_pending);
        end(&t, 0.0, 0.0);
        // Another tool: the clicks are its own
        canvas_page_set_tool(p, CANVAS_TOOL_ELLIPSE);
        pressed(&t, 2, 310.0, 200.0);
        assert_eq!(n_items(&t), n + 1);
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        // No note: nothing
        let dir = p.dir.take();
        pressed(&t, 2, 310.0, 200.0);
        begin(&t, 310.0, 200.0);
        assert!(!p.drag.borrow().band_pending);
        end(&t, 0.0, 0.0);
        *p.dir.borrow_mut() = dir.clone();
        assert_eq!(n_items(&t), n + 1);
        // The pointer over the page, then gone
        let motion = controller(&t, g::gtk_event_controller_motion_get_type(), 0);
        emit2(motion, "motion", 123.5, 45.25);
        assert!(p.pointer_in.get());
        assert_eq!(p.pointer_x.get(), 123.5);
        assert_eq!(p.pointer_y.get(), 45.25);
        gobject::g_signal_emit_by_name(motion, c"leave".as_ptr());
        assert!(!p.pointer_in.get());
        // Files dropped: the pictures, offset from each other
        let png = t.base.join("drop.png");
        page_test_png(&png, 30, 20, 0x00ff00ff);
        let pc = cstr(png.to_str().unwrap());
        let mut files = glib::ffi::g_slist_append(null_mut(), gtk4::gio::ffi::g_file_new_for_path(pc.as_ptr()).cast());
        files = glib::ffi::g_slist_append(files, gtk4::gio::ffi::g_file_new_for_path(pc.as_ptr()).cast());
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, gtk4::gdk::ffi::gdk_file_list_get_type());
        gobject::g_value_take_boxed(&mut v, gtk4::gdk::ffi::gdk_file_list_new_from_list(files).cast());
        glib::ffi::g_slist_free_full(files, Some(unref));
        let mut ret: glib::ffi::gboolean = 0;
        let drop = controller(&t, g::gtk_drop_target_get_type(), 0);
        gobject::g_signal_emit_by_name(drop, c"drop".as_ptr(), &mut v as *mut gobject::GValue, 70.7f64, 80.2f64, &mut ret);
        gobject::g_value_unset(&mut v);
        assert_ne!(ret, 0);
        assert_eq!(n_items(&t), n + 3);
        let it = item(&t, n + 1);
        assert_eq!(it.borrow().kind, CANVAS_BLOCK_IMAGE);
        assert_eq!(it.borrow().x, 70);
        assert_eq!(it.borrow().y, 80);
        let it = item(&t, n + 2);
        assert_eq!(it.borrow().x, 70 + CANVAS_NEW_OFFSET);
        assert_eq!(it.borrow().y, 80 + CANVAS_NEW_OFFSET);
    }
    page_test_close(t);
}
