//! canvas_rotate: the turn handle above the current shape, selected alone,
//! unlocked, with the Select tool (none for a text box, a line, a locked
//! shape, several blocks, another tool, a closed page); its place, turned
//! with the shape and kept above the blocks; grabbed near its centre; a
//! shape turned by a drag (snapped to 15 degrees with Shift) and placed at
//! once; hidden; not grabbed once locked or taken off the surface; another
//! block selected alone; the handle moving to a new current shape.

use crate::support::canvas_page_test::{page_test_close, page_test_items, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::widget_tree::{has_class, tooltip};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_geometry::canvas_rotate_point;
use lookin::canvas::canvas_item::{canvas_item_place, canvas_item_select, canvas_item_set_locked};
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_rotate::*;
use std::ptr::null_mut;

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

fn item(t: &PageTest, i: usize) -> *mut CanvasItem {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i]
}

/// The handle: the widget of class canvas-rotate on the surface, or NULL
fn handle(t: &PageTest) -> *mut GtkWidget {
    // SAFETY: the test's page surface
    unsafe {
        let mut c = g::gtk_widget_get_first_child((*t.page).surface);
        while !c.is_null() {
            if has_class(c, "canvas-rotate") {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// Its top-left corner on the surface
fn handle_at(t: &PageTest) -> (f32, f32) {
    let h = handle(t);
    assert!(!h.is_null());
    let (mut x, mut y) = (0.0f32, 0.0f32);
    // SAFETY: a child of the surface
    unsafe {
        gtk4::gsk::ffi::gsk_transform_to_translate(g::gtk_fixed_get_child_transform((*t.page).surface.cast(), h), &mut x, &mut y);
    }
    (x, y)
}

fn close(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

/// 0: a rectangle, 1: a text box, 2: a line, 3: a locked ellipse, 4: a diamond
fn open_page() -> PageTest {
    // SAFETY: a new document and its blocks
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
        canvas_doc_add_text(doc, 100, 300, 200, c"Hello".as_ptr());
        let line = canvas_doc_add_shape(doc, 400, 300, 100, 100, CANVAS_SHAPE_LINE);
        let pts = [CanvasPoint { x: 16.0, y: 16.0 }, CanvasPoint { x: 84.0, y: 84.0 }];
        glib::ffi::g_array_append_vals((*line).points.cast(), pts.as_ptr().cast(), 2);
        (*canvas_doc_add_shape(doc, 500, 100, 60, 60, CANVAS_SHAPE_ELLIPSE)).locked = 1;
        canvas_doc_add_shape(doc, 300, 100, 40, 40, CANVAS_SHAPE_DIAMOND);
        page_test_open(doc)
    }
}

fn handle_case() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let rect = item(&t, 0);
    // SAFETY: the test's page, its items and widgets
    unsafe {
        // The rectangle selected alone: the handle above its middle
        canvas_item_select(rect);
        canvas_rotate_update((*p).rotate.cast());
        let h = handle(&t);
        assert!(!h.is_null());
        assert_eq!(g::gtk_widget_get_last_child((*p).surface), h);
        assert_eq!(tooltip(h).as_deref(), Some("Drag to Rotate (Shift: 15° Steps)"));
        assert_eq!(borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(g::gtk_widget_get_cursor(h))), Some("grab"));
        let (mut w, mut hh) = (0, 0);
        g::gtk_widget_get_size_request(h, &mut w, &mut hh);
        assert_eq!(w, 10);
        assert_eq!(hh, 10);
        let (x, y) = handle_at(&t);
        assert!(close(x as f64, 140.0 - 5.0, 1e-4));
        assert!(close(y as f64, 100.0 - 18.0 - 5.0, 1e-4));
        // Grabbed within 9 of its centre
        assert_eq!(canvas_rotate_handle_at((*p).rotate.cast(), 140.0, 82.0), rect);
        assert_eq!(canvas_rotate_handle_at((*p).rotate.cast(), 140.0 + 9.0, 82.0), rect);
        assert!(canvas_rotate_handle_at((*p).rotate.cast(), 140.0 + 9.5, 82.0).is_null());
        assert!(canvas_rotate_handle_at((*p).rotate.cast(), 140.0, 82.0 + 9.5).is_null());
        assert!(canvas_rotate_handle_at(null_mut(), 140.0, 82.0).is_null());
        // Turned: the handle turns around the centre (140, 130)
        canvas_rotate_drag(rect, 200.0, 130.0, 0); // right of the centre: 90 degrees
        assert!(close((*rect).angle, 90.0, 1e-6));
        page_test_run(60);
        let (x, y) = handle_at(&t);
        assert!(close(x as f64, 140.0 + 48.0 - 5.0, 1e-3));
        assert!(close(y as f64, 130.0 - 5.0, 1e-3));
        assert_eq!(canvas_rotate_handle_at((*p).rotate.cast(), 188.0, 130.0), rect);
        // Shift: 15 degree steps
        canvas_rotate_drag(rect, 140.0 + 100.0, 130.0 + 9.0, 1);
        assert!(close((*rect).angle % 15.0, 0.0, 1e-6));
        canvas_rotate_drag(rect, 140.0 + 100.0, 130.0 + 9.0, 0);
        assert!((*rect).angle % 15.0 > 1e-3);
        // The shape moved: the handle follows on the next frames
        (*rect).angle = 0.0;
        (*rect).x = 20;
        canvas_item_place(rect);
        page_test_run(80);
        let (x, _) = handle_at(&t);
        assert!(close(x as f64, 60.0 - 5.0, 1e-3));
        // A block added above: the handle stays on top
        canvas_page_new_shape(p, 600, 400, 30, 30, CANVAS_SHAPE_RECT);
        canvas_item_select(rect);
        canvas_rotate_update((*p).rotate.cast());
        assert_eq!(g::gtk_widget_get_last_child((*p).surface), handle(&t));
        // Hidden
        canvas_rotate_hide((*p).rotate.cast());
        assert!(handle(&t).is_null());
        assert!(canvas_rotate_handle_at((*p).rotate.cast(), 60.0, 82.0).is_null());
        canvas_rotate_hide(null_mut());
        canvas_rotate_update(null_mut());
    }
    page_test_close(t);
}

fn not_shown() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page, its items and widgets
    unsafe {
        // A text box, a line, a locked shape: no handle
        canvas_item_select(item(&t, 1));
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        canvas_item_select(item(&t, 2));
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        canvas_item_select(item(&t, 3));
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        // Two blocks selected: none
        canvas_item_select(item(&t, 0));
        canvas_rotate_update((*p).rotate.cast());
        assert!(!handle(&t).is_null());
        canvas_page_select_toggle(p, item(&t, 4));
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        // Selected in the set with itself only: shown
        canvas_page_select_alone(p, item(&t, 4));
        canvas_page_selection_clear(p);
        canvas_item_select(item(&t, 4));
        canvas_page_select_toggle(p, item(&t, 0));
        canvas_page_select_toggle(p, item(&t, 0));
        canvas_rotate_update((*p).rotate.cast());
        assert!(!handle(&t).is_null());
        // Another tool, a closed page, no note: none
        canvas_page_set_tool(p, CANVAS_TOOL_ELLIPSE);
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
        canvas_item_select(item(&t, 4));
        canvas_rotate_update((*p).rotate.cast());
        assert!(!handle(&t).is_null());
        (*p).closed = 1;
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        (*p).closed = 0;
        let dir = (*p).dir;
        (*p).dir = null_mut();
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        (*p).dir = dir;
        // Shown, then the shape locked: gone on the next frames
        canvas_rotate_update((*p).rotate.cast());
        assert!(!handle(&t).is_null());
        canvas_item_set_locked(item(&t, 4), 1);
        page_test_run(120);
        assert!(handle(&t).is_null());
        assert!(canvas_rotate_handle_at((*p).rotate.cast(), 320.0, 82.0).is_null());
        // Not turned: a text box keeps its angle
        let text = item(&t, 1);
        canvas_rotate_drag(text, 0.0, 0.0, 0);
        assert_eq!((*text).angle, 0.0);
    }
    page_test_close(t);
}

/// The handle's centre for it, on the page
fn handle_centre(it: *const CanvasItem) -> (f64, f64) {
    // SAFETY: a live item; valid locations
    unsafe {
        let it = &*it;
        let mut x = it.x as f64 + it.w as f64 / 2.0;
        let mut y = it.y as f64 - 18.0;
        canvas_rotate_point(it.x as f64 + it.w as f64 / 2.0, it.y as f64 + it.h as f64 / 2.0, it.angle, &mut x, &mut y);
        (x, y)
    }
}

fn more() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let rect = item(&t, 0);
    let dia = item(&t, 4);
    // SAFETY: the test's page, its items and widgets
    unsafe {
        let sel: *mut glib::ffi::GPtrArray = (*p).selection.cast();
        // The current block, but another one alone in the selection: none
        canvas_item_select(rect);
        glib::ffi::g_ptr_array_set_size(sel, 0);
        glib::ffi::g_ptr_array_add(sel, glib::gobject_ffi::g_object_ref((*dia).frame.cast()).cast());
        canvas_rotate_update((*p).rotate.cast());
        assert!(handle(&t).is_null());
        glib::ffi::g_ptr_array_set_size(sel, 0);
        // Turned by a drag: placed at once
        canvas_rotate_update((*p).rotate.cast());
        assert!(!handle(&t).is_null());
        canvas_rotate_drag(rect, 200.0, 130.0, 0);
        let tr = g::gtk_fixed_get_child_transform((*p).surface.cast(), (*rect).frame);
        assert!(!tr.is_null());
        assert!(gtk4::gsk::ffi::gsk_transform_get_category(tr) < gtk4::gsk::ffi::GSK_TRANSFORM_CATEGORY_2D_TRANSLATE);
        // Locked: not grabbed any more, even before the next frame
        let (x, y) = handle_centre(rect);
        assert_eq!(canvas_rotate_handle_at((*p).rotate.cast(), x, y), rect);
        canvas_item_set_locked(rect, 1);
        assert!(canvas_rotate_handle_at((*p).rotate.cast(), x, y).is_null());
        canvas_item_set_locked(rect, 0);
        // Taken off the surface: not grabbed
        canvas_rotate_update((*p).rotate.cast());
        let h = handle(&t);
        assert!(!h.is_null());
        glib::gobject_ffi::g_object_ref(h.cast());
        g::gtk_fixed_remove((*p).surface.cast(), h);
        assert!(canvas_rotate_handle_at((*p).rotate.cast(), x, y).is_null());
        glib::gobject_ffi::g_object_unref(h.cast());
        // Shown, then another shape becomes the current one (the page not
        // told: no panel): the handle moves to it on the next frames, and
        // grabs it
        canvas_rotate_update((*p).rotate.cast());
        assert!(!handle(&t).is_null());
        let props = (*p).props;
        (*p).props = null_mut();
        canvas_item_select(dia);
        page_test_run(150);
        (*p).props = props;
        assert!(!handle(&t).is_null());
        let (x, y) = handle_centre(dia);
        assert_eq!(canvas_rotate_handle_at((*p).rotate.cast(), x, y), dia);
    }
    page_test_close(t);
}

fn new_free() {
    if no_display() {
        return;
    }
    // SAFETY: a page of zeros (C's `CanvasPage page = {0}`): pointers NULL
    unsafe {
        let mut page: CanvasPage = std::mem::zeroed();
        let r = canvas_rotate_new(&mut page);
        assert!(!r.is_null());
        canvas_rotate_free(r);
        canvas_rotate_free(null_mut());
    }
}
