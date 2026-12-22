//! canvas_rotate: the turn handle above the current shape, selected alone,
//! unlocked, with the Select tool (none for a text box, a line, a locked
//! shape, several blocks, another tool, a closed page); its place, turned
//! with the shape and kept above the blocks; grabbed near its centre; a
//! shape turned by a drag (snapped to 15 degrees with Shift) and placed at
//! once; hidden; not grabbed once locked or taken off the surface; another
//! block selected alone; the handle moving to a new current shape.

use lookin::core::app_types::app_static;
use crate::support::canvas_page_test::{page_test_close, page_test_items, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::setenv;
use crate::support::Suite;
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_geometry::canvas_rotate_point;
use lookin::canvas::canvas_item::{canvas_item_place, canvas_item_select, canvas_item_set_locked};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_rotate::*;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "canvas_rotate",
    display: true,
    cases: &[("handle", handle_case), ("not_shown", not_shown), ("more", more), ("new_free", new_free)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn item(t: &PageTest, i: usize) -> CanvasItemRef {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i].clone()
}

/// The handle: the widget of class canvas-rotate on the surface, or None
fn handle(t: &PageTest) -> Option<gtk4::Widget> {
    let mut c = t.page.surface().first_child();
    while let Some(w) = c {
        if w.has_css_class("canvas-rotate") {
            return Some(w);
        }
        c = w.next_sibling();
    }
    None
}

/// Its top-left corner on the surface
fn handle_at(t: &PageTest) -> (f32, f32) {
    let h = handle(t).expect("a handle");
    t.page.surface().child_transform(&h).map_or((0.0, 0.0), |tr| tr.to_translate())
}

/// The shape whose handle is at (x, y) is it
fn grabs(p: &CanvasPage, x: f64, y: f64, it: &CanvasItemRef) -> bool {
    canvas_rotate_handle_at(p, x, y).is_some_and(|h| Rc::ptr_eq(&h, it))
}

fn drag(it: &CanvasItemRef, x: f64, y: f64, snap: bool) {
    canvas_rotate_drag(&mut it.borrow_mut(), x, y, snap);
}

fn angle(it: &CanvasItemRef) -> f64 {
    it.borrow().angle
}

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

/// 0: a rectangle, 1: a text box, 2: a line, 3: a locked ellipse, 4: a diamond
fn open_page() -> PageTest {
    {
        let mut doc = CanvasDoc::new();
        doc.add_shape(100, 100, 80, 60, CANVAS_SHAPE_RECT);
        doc.add_text(100, 300, 200, "Hello");
        let line = doc.add_shape(400, 300, 100, 100, CANVAS_SHAPE_LINE);
        let pts = [CanvasPoint { x: 16.0, y: 16.0 }, CanvasPoint { x: 84.0, y: 84.0 }];
        line.points.extend_from_slice(&pts[..2]);
        doc.add_shape(500, 100, 60, 60, CANVAS_SHAPE_ELLIPSE).locked = true;
        doc.add_shape(300, 100, 40, 40, CANVAS_SHAPE_DIAMOND);
        page_test_open(doc)
    }
}

fn handle_case() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    let rect = item(&t, 0);
    // The rectangle selected alone: the handle above its middle
    canvas_item_select(&rect);
    canvas_rotate_update(p);
    let h = handle(&t).expect("a handle");
    assert_eq!(p.surface().last_child(), Some(h.clone()));
    assert_eq!(h.tooltip_text().as_deref(), Some("Drag to Rotate (Shift: 15° Steps)"));
    assert_eq!(h.cursor().and_then(|c| c.name()).as_deref(), Some("grab"));
    let (w, hh) = h.size_request();
    assert_eq!(w, 10);
    assert_eq!(hh, 10);
    let (x, y) = handle_at(&t);
    assert!(close(x as f64, 140.0 - 5.0, 1e-4));
    assert!(close(y as f64, 100.0 - 18.0 - 5.0, 1e-4));
    // Grabbed within 9 of its centre
    assert!(grabs(p, 140.0, 82.0, &rect));
    assert!(grabs(p, 140.0 + 9.0, 82.0, &rect));
    assert!(canvas_rotate_handle_at(p, 140.0 + 9.5, 82.0).is_none());
    assert!(canvas_rotate_handle_at(p, 140.0, 82.0 + 9.5).is_none());
    // Turned: the handle turns around the centre (140, 130)
    drag(&rect, 200.0, 130.0, false); // right of the centre: 90 degrees
    assert!(close(angle(&rect), 90.0, 1e-6));
    page_test_run(60);
    let (x, y) = handle_at(&t);
    assert!(close(x as f64, 140.0 + 48.0 - 5.0, 1e-3));
    assert!(close(y as f64, 130.0 - 5.0, 1e-3));
    assert!(grabs(p, 188.0, 130.0, &rect));
    // Shift: 15 degree steps
    drag(&rect, 140.0 + 100.0, 130.0 + 9.0, true);
    assert!(close(angle(&rect) % 15.0, 0.0, 1e-6));
    drag(&rect, 140.0 + 100.0, 130.0 + 9.0, false);
    assert!(angle(&rect) % 15.0 > 1e-3);
    // The shape moved: the handle follows on the next frames
    {
        let mut r = rect.borrow_mut();
        r.angle = 0.0;
        r.x = 20;
    }
    canvas_item_place(&rect);
    page_test_run(80);
    let (x, _) = handle_at(&t);
    assert!(close(x as f64, 60.0 - 5.0, 1e-3));
    // A block added above: the handle stays on top
    canvas_page_new_shape(p, 600, 400, 30, 30, CANVAS_SHAPE_RECT);
    canvas_item_select(&rect);
    canvas_rotate_update(p);
    assert_eq!(p.surface().last_child(), handle(&t));
    // Hidden
    canvas_rotate_hide(p);
    assert!(handle(&t).is_none());
    assert!(canvas_rotate_handle_at(p, 60.0, 82.0).is_none());
    page_test_close(t);
}

fn not_shown() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    // A text box, a line, a locked shape: no handle
    canvas_item_select(&item(&t, 1));
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    canvas_item_select(&item(&t, 2));
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    canvas_item_select(&item(&t, 3));
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    // Two blocks selected: none
    canvas_item_select(&item(&t, 0));
    canvas_rotate_update(p);
    assert!(handle(&t).is_some());
    canvas_page_select_toggle(p, Some(&item(&t, 4)));
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    // Selected in the set with itself only: shown
    canvas_page_select_alone(p, Some(&item(&t, 4)));
    canvas_page_selection_clear(p);
    canvas_item_select(&item(&t, 4));
    canvas_page_select_toggle(p, Some(&item(&t, 0)));
    canvas_page_select_toggle(p, Some(&item(&t, 0)));
    canvas_rotate_update(p);
    assert!(handle(&t).is_some());
    // Another tool, a closed page, no note: none
    canvas_page_set_tool(p, CANVAS_TOOL_ELLIPSE);
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    canvas_item_select(&item(&t, 4));
    canvas_rotate_update(p);
    assert!(handle(&t).is_some());
    p.closed.set(true);
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    p.closed.set(false);
    let dir = p.dir.borrow_mut().take();
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    *p.dir.borrow_mut() = dir;
    // Shown, then the shape locked: gone on the next frames
    canvas_rotate_update(p);
    assert!(handle(&t).is_some());
    canvas_item_set_locked(&item(&t, 4), true);
    page_test_run(120);
    assert!(handle(&t).is_none());
    assert!(canvas_rotate_handle_at(p, 320.0, 82.0).is_none());
    // Not turned: a text box keeps its angle
    let text = item(&t, 1);
    drag(&text, 0.0, 0.0, false);
    assert_eq!(angle(&text), 0.0);
    page_test_close(t);
}

/// The handle's centre for it, on the page
fn handle_centre(it: &CanvasItemRef) -> (f64, f64) {
    let it = it.borrow();
    let mut x = it.x as f64 + it.w as f64 / 2.0;
    let mut y = it.y as f64 - 18.0;
    canvas_rotate_point(it.x as f64 + it.w as f64 / 2.0, it.y as f64 + it.h as f64 / 2.0, it.angle, &mut x, &mut y);
    (x, y)
}

/// Run f with the page not told of focus changes (the window's
/// notify::focus-widget handlers blocked)
fn untold(t: &PageTest, f: impl FnOnce()) {
    use gtk4::glib::gobject_ffi as go;
    use gtk4::glib::translate::IntoGlib;
    let notify = gtk4::glib::subclass::signal::SignalId::lookup("notify", gtk4::glib::Object::static_type()).expect("notify");
    let detail = gtk4::glib::Quark::from_str("focus-widget");
    let mask = go::G_SIGNAL_MATCH_ID | go::G_SIGNAL_MATCH_DETAIL;
    // SAFETY: the test's live window; blocked then unblocked as many times
    unsafe {
        go::g_signal_handlers_block_matched(t.win.cast(), mask, notify.into_glib(), detail.into_glib(), std::ptr::null_mut(),
                                            std::ptr::null_mut(), std::ptr::null_mut());
    }
    f();
    // SAFETY: as above
    unsafe {
        go::g_signal_handlers_unblock_matched(t.win.cast(), mask, notify.into_glib(), detail.into_glib(), std::ptr::null_mut(),
                                              std::ptr::null_mut(), std::ptr::null_mut());
    }
}

fn more() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = &*t.page;
    let rect = item(&t, 0);
    let dia = item(&t, 4);
    // The current block, but another one alone in the selection: none
    canvas_item_select(&rect);
    {
        let dia_frame = dia.borrow().frame_widget().unwrap();
        let mut sel = p.selection.borrow_mut();
        sel.clear();
        sel.push(dia_frame);
    }
    canvas_rotate_update(p);
    assert!(handle(&t).is_none());
    p.selection.borrow_mut().clear();
    // Turned by a drag: placed at once
    canvas_rotate_update(p);
    assert!(handle(&t).is_some());
    drag(&rect, 200.0, 130.0, false);
    let frame = rect.borrow().frame_widget().unwrap();
    let tr = p.surface().child_transform(&frame).expect("a transform");
    assert!(tr.category() < gtk4::gsk::TransformCategory::_2dTranslate);
    // Locked: not grabbed any more, even before the next frame
    let (x, y) = handle_centre(&rect);
    assert!(grabs(p, x, y, &rect));
    canvas_item_set_locked(&rect, true);
    assert!(canvas_rotate_handle_at(p, x, y).is_none());
    canvas_item_set_locked(&rect, false);
    // Taken off the surface: not grabbed
    canvas_rotate_update(p);
    let h = handle(&t).expect("a handle");
    p.surface().remove(&h);
    assert!(canvas_rotate_handle_at(p, x, y).is_none());
    drop(h);
    // Shown, then another shape becomes the current one (the page not
    // told): the handle moves to it on the next frames, and grabs it
    canvas_rotate_update(p);
    assert!(handle(&t).is_some());
    untold(&t, || {
        canvas_item_select(&dia);
        page_test_run(150);
    });
    assert!(handle(&t).is_some());
    let (x, y) = handle_centre(&dia);
    assert!(grabs(p, x, y, &dia));
    page_test_close(t);
}

fn new_free() {
    if no_display() {
        return;
    }
    // A page without widgets; a handle made and dropped
    let page = canvas_page_new(app_static(crate::support::app::app_new()));
    let r = canvas_rotate_new();
    assert!(r.handle.has_css_class("canvas-rotate"));
    assert!(r.target.upgrade().is_none());
    drop(r);
    drop(page);
}
