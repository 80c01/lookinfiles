//! canvas_item: blocks made into items on a page surface (a text box with
//! its runs, a picture, shapes with a label or as lines, a table; minimum
//! sizes, an unknown kind), their frames (grip, resize handles and their
//! sides, cursors), placed and turned, bounds, locked, centred, the label
//! typed in, styles typed with pending ones, the change callback, the
//! selection cleared, the focus, a cropped picture as drawn, the note
//! folder of pictures, and the items back as a document (crops, angles,
//! ids).

use crate::support::app::gstr;
use crate::support::display::no_display;
use crate::support::text::{iter, iter_at, iter_at_line, select_range};
use crate::support::widget_tree::{has_class, tooltip};
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use gtk4::gdk_pixbuf::ffi as px;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_geometry::CanvasRect;
use lookin::canvas::canvas_item::*;
use lookin::canvas::canvas_page_private::*;
use glib::translate::{from_glib_borrow, from_glib_none};
use lookin::canvas::canvas_text::{canvas_text_apply_styles, canvas_text_styles_at};
use lookin::glib::{array_items, ptr_array_items};
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "canvas_item",
    display: true,
    cases: &[("text", text), ("shapes", shapes), ("others", others), ("more", more)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

unsafe extern "C" fn on_change(p: *mut CanvasPage) {
    CALLS.with_borrow_mut(|c| c.push_str(&format!("change {};", p as isize)));
}

struct Page {
    win: *mut GtkWidget,
    fixed: *mut GtkWidget,
    other: *mut GtkWidget,
    doc: *mut CanvasDoc,
}

fn page_init() -> Page {
    // SAFETY: GTK started
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 600, 500);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let other = g::gtk_button_new_with_label(c"other".as_ptr());
        g::gtk_box_append(bx.cast(), other);
        let fixed = g::gtk_fixed_new();
        g::gtk_widget_set_vexpand(fixed, 1);
        g::gtk_box_append(bx.cast(), fixed);
        g::gtk_window_set_child(win.cast(), bx);
        Page { win, fixed, other, doc: canvas_doc_new() }
    }
}

fn page_show(p: &Page) {
    // SAFETY: the page's window
    unsafe {
        g::gtk_window_present(p.win.cast());
        for _ in 0..100 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        while g::gtk_widget_get_width(p.fixed) == 0 {
            glib::ffi::g_main_context_iteration(null_mut(), 1);
        }
        for _ in 0..50 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
    }
}

fn page_clear(p: Page) {
    // SAFETY: the page's window and document, freed once
    unsafe {
        g::gtk_window_destroy(p.win.cast());
        canvas_doc_free(p.doc);
    }
}

/// The item behind a pointer (alive while its frame is)
fn m(it: *mut CanvasItem) -> &'static mut CanvasItem {
    assert!(!it.is_null());
    // SAFETY: a live item of the page
    unsafe { &mut *it }
}

fn add(p: &Page, b: *mut CanvasBlock, n: isize) -> *mut CanvasItem {
    // SAFETY: the page's surface, a block of its document
    unsafe { canvas_item_add(n as *mut CanvasPage, p.fixed, c"/nonexistent".as_ptr(), b, Some(on_change), 1) }
}

/// The children of w of type t, in order
fn collect(w: *mut GtkWidget, t: glib::ffi::GType, out: &mut Vec<*mut GtkWidget>) {
    // SAFETY: a live widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) != 0 {
            out.push(w);
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, t, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn with_class(w: *mut GtkWidget, cls: &str) -> *mut GtkWidget {
    if has_class(w, cls) {
        return w;
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = with_class(c, cls);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn count_class(w: *mut GtkWidget, cls: &str, visible_only: bool) -> u32 {
    // SAFETY: a live widget tree
    unsafe {
        let mut n = (has_class(w, cls) && (!visible_only || g::gtk_widget_get_visible(w) != 0)) as u32;
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            n += count_class(c, cls, visible_only);
            c = g::gtk_widget_get_next_sibling(c);
        }
        n
    }
}

fn cursor_name(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget; the name lives as long as its cursor
    unsafe {
        let c = g::gtk_widget_get_cursor(w);
        if c.is_null() {
            None
        } else {
            borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(c))
        }
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string alive while the case reads it
    unsafe { borrowed(p) }
}

fn resize_side(w: *mut GtkWidget) -> Option<(c_int, c_int)> {
    let (mut sx, mut sy) = (7, 7);
    // SAFETY: NULL or a widget, valid locations
    let ok = unsafe { canvas_item_resize_side(w, &mut sx, &mut sy) } != 0;
    ok.then_some((sx, sy))
}

fn styles_at(b: *mut GtkTextBuffer, offset: i32) -> u32 {
    let it = iter_at(b, offset);
    // SAFETY: a live buffer, its iterator
    unsafe {
        canvas_text_styles_at(&from_glib_borrow::<_, gtk4::TextBuffer>(b), &from_glib_none(&it as *const g::GtkTextIter))
    }
}

fn focus_of(p: &Page) -> *mut GtkWidget {
    // SAFETY: the page's window
    unsafe { g::gtk_root_get_focus(p.win.cast()) }
}

fn to_doc(p: &Page) -> *mut CanvasDoc {
    // SAFETY: the page's surface
    unsafe { canvas_items_to_doc(p.fixed) }
}

fn blocks<'a>(doc: *mut CanvasDoc) -> Vec<&'a mut CanvasBlock> {
    // SAFETY: the document's blocks, alive until it is freed
    unsafe { ptr_array_items::<CanvasBlock>((*doc).blocks).iter().map(|&b| &mut *b).collect() }
}

fn doc_free(doc: *mut CanvasDoc) {
    // SAFETY: a document freed once
    unsafe { canvas_doc_free(doc) };
}

fn bounds(it: *mut CanvasItem) -> CanvasRect {
    let mut r = CanvasRect::default();
    // SAFETY: an item, a writable rect
    unsafe { canvas_item_bounds(it, &mut r) };
    r
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn can_target(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_can_target(w) != 0 }
}

fn text() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    // SAFETY: the page's document, its blocks, items and widgets
    unsafe {
        let b = canvas_doc_add_text(p.doc, 30, -5, 40, c"Hello world\nnext".as_ptr());
        (*b).centered = 1;
        (*b).id = 7;
        (*b).group = 2;
        canvas_block_add_run(b, 0, 5, CANVAS_STYLE_BOLD);
        let it = add(&p, b, 1);
        assert!(!it.is_null());
        let i = m(it);
        assert_eq!(canvas_item_of(i.content), it);
        assert_eq!(canvas_item_of(i.frame), it);
        assert!(canvas_item_of(p.fixed).is_null());
        assert!(canvas_item_of(null_mut()).is_null());
        assert_eq!(i.kind, CANVAS_BLOCK_TEXT);
        assert_eq!(i.id, 7);
        assert_eq!(i.group, 2);
        assert_eq!(i.active_point, -1);
        // Below the minimum width; placed at y 0 at least
        assert_eq!(i.w, MIN_TEXT_WIDTH);
        assert_eq!(i.y, 0);
        let (mut rw, mut rh) = (0, 0);
        g::gtk_widget_get_size_request(i.frame, &mut rw, &mut rh);
        assert_eq!(rw, MIN_TEXT_WIDTH);
        assert_eq!(rh, -1);
        let (mut fx, mut fy) = (-1.0f32, -1.0f32);
        gtk4::gsk::ffi::gsk_transform_to_translate(g::gtk_fixed_get_child_transform(p.fixed.cast(), i.frame), &mut fx, &mut fy);
        assert_eq!(fx, 30.0);
        assert_eq!(fy, 0.0);
        assert_ne!(canvas_item_centered(it), 0);
        canvas_item_set_centered(it, 0);
        assert_eq!(canvas_item_centered(it), 0);
        assert_eq!(canvas_item_centered(null()), 0);
        canvas_item_set_centered(null_mut(), 1);
        assert_eq!(canvas_item_rotatable(it), 0);
        assert_eq!(canvas_item_rotatable(null()), 0);
        // Its grip and one resize handle, bottom right
        let grip = with_class(i.frame, "canvas-grip");
        assert!(!grip.is_null());
        assert_eq!(cursor_name(grip), Some("move"));
        assert_eq!(tooltip(grip).as_deref(), Some("Drag to Move (Esc, then Arrows)"));
        assert_eq!(count_class(i.frame, "canvas-corner", false), 1);
        let corner = with_class(i.frame, "canvas-corner");
        assert_eq!(resize_side(corner), Some((1, 1)));
        assert_eq!(cursor_name(corner), Some("nwse-resize"));
        assert_eq!(tooltip(corner).as_deref(), Some("Drag to Resize"));
        assert_eq!(resize_side(grip), None);
        assert_eq!(canvas_item_resize_side(null_mut(), null_mut(), null_mut()), 0);
        assert_ne!(g::gtk_widget_get_focusable(i.frame), 0);
        assert!(has_class(i.frame, "canvas-block"));
        assert!(has_class(i.content, "canvas-text"));

        // Typed: the change called; after a styled run, styled the same
        page_show(&p);
        calls_clear();
        let buf = i.buffer;
        let at = iter_at(buf, 5);
        g::gtk_text_buffer_place_cursor(buf, &at);
        g::gtk_text_buffer_insert_at_cursor(buf, c"XY".as_ptr(), -1);
        assert_eq!(calls(), "change 1;change 1;"); // the text, then its style
        assert_eq!(styles_at(buf, 6), CANVAS_STYLE_BOLD);
        // Pending styles toggle the ones of the text before
        i.pending = CANVAS_STYLE_BOLD | CANVAS_STYLE_ITALIC;
        g::gtk_text_buffer_insert_at_cursor(buf, c"z".as_ptr(), -1);
        assert_eq!(styles_at(buf, 7), CANVAS_STYLE_ITALIC);
        assert_eq!(i.pending, 0);
        assert_eq!(i.insert_styles, 0);
        // The cursor moved: pending styles dropped
        i.pending = CANVAS_STYLE_CODE;
        let at = iter_at(buf, 0);
        g::gtk_text_buffer_place_cursor(buf, &at);
        assert_eq!(i.pending, 0);
        // At a line start: not the style of the line before
        canvas_text_apply_styles(&from_glib_borrow::<_, gtk4::TextBuffer>(buf), 12, 15, CANVAS_STYLE_STRIKE);
        let mut at = iter_at_line(buf, 1, 0);
        g::gtk_text_buffer_insert(buf, &mut at, c"q".as_ptr(), -1);
        let at = iter_at_line(buf, 1, 0);
        assert_eq!(canvas_text_styles_at(&from_glib_borrow::<_, gtk4::TextBuffer>(buf), &from_glib_none(&at as *const g::GtkTextIter)), 0);
        // A style applied: the change called
        calls_clear();
        canvas_text_apply_styles(&from_glib_borrow::<_, gtk4::TextBuffer>(buf), 0, 2, CANVAS_STYLE_UNDERLINE);
        assert_ne!(calls(), "");

        // Back as a document: the runs and the centring
        canvas_item_set_centered(it, 1);
        let doc = to_doc(&p);
        let bs = blocks(doc);
        assert_eq!(bs.len(), 1);
        let back = &bs[0];
        assert_eq!(s(back.text), Some("HelloXYz world\nqnext"));
        assert_ne!(back.centered, 0);
        assert_eq!(back.id, 7);
        assert_eq!(back.group, 2);
        assert_eq!(back.w, MIN_TEXT_WIDTH);
        assert!(!back.runs.is_null());
        let r0 = array_items::<CanvasRun>(back.runs)[0];
        assert_eq!(r0.start, 0);
        assert_eq!(r0.end, 2);
        assert_eq!(r0.styles, CANVAS_STYLE_BOLD | CANVAS_STYLE_UNDERLINE);
        doc_free(doc);

        // A selection cleared
        select_range(buf, 4, 1);
        canvas_item_clear_text_selection(it);
        assert_eq!(g::gtk_text_buffer_get_has_selection(buf), 0);
        let mut si = iter();
        g::gtk_text_buffer_get_iter_at_mark(buf, &mut si, g::gtk_text_buffer_get_insert(buf));
        assert_eq!(g::gtk_text_iter_get_offset(&si), 4);
        canvas_item_clear_text_selection(null_mut());

        // Edited: the text view has the focus; selected: the frame
        canvas_item_edit(it);
        assert_eq!(focus_of(&p), i.content);
        canvas_item_select(it);
        assert_eq!(focus_of(&p), i.frame);
        canvas_item_select(null_mut());
        canvas_item_edit(null_mut());

        // Locked: no move cursor, the class; unlocked again
        canvas_item_set_locked(it, 1);
        assert_ne!(i.locked, 0);
        assert_eq!(cursor_name(grip), None);
        assert_eq!(cursor_name(corner), None);
        assert!(has_class(i.frame, "canvas-locked"));
        canvas_item_set_locked(it, 0);
        assert_eq!(cursor_name(grip), Some("move"));
        assert_eq!(cursor_name(corner), Some("nwse-resize"));
        assert!(!has_class(i.frame, "canvas-locked"));
        canvas_item_set_locked(null_mut(), 1);
    }
    page_clear(p);
}

fn label_text(it: *const CanvasItem) -> Option<String> {
    // SAFETY: NULL or an item; the text handed over
    unsafe { owned(canvas_item_label_text(it)) }
}

fn shapes() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    // SAFETY: the page's document, its blocks, items and widgets
    unsafe {
        // A rectangle with a label, turned
        let b = canvas_doc_add_shape(p.doc, 100, 80, 120, 10, CANVAS_SHAPE_RECT);
        glib::ffi::g_free((*b).stroke_color.cast());
        (*b).stroke_color = null_mut();
        (*b).stroke_width = 0;
        (*b).angle = 450.0;
        (*b).text = gstr("Label");
        (*b).locked = 1;
        let rect = add(&p, b, 2);
        let r = m(rect);
        assert_eq!(s(r.stroke_color), Some("fg"));
        assert_eq!(r.stroke_width, 2);
        assert_eq!(r.h, MIN_SHAPE_SIZE);
        assert!((r.aspect - 120.0 / MIN_SHAPE_SIZE as f64).abs() <= 1e-9);
        assert_eq!(r.angle, 90.0);
        assert_ne!(r.locked, 0);
        assert!(has_class(r.frame, "canvas-locked"));
        assert_ne!(canvas_item_rotatable(rect), 0);
        assert!(with_class(r.frame, "canvas-grip").is_null());
        assert_eq!(count_class(r.frame, "canvas-corner", true), 8);
        assert_eq!(cursor_name(r.content), None);
        let (mut rw, mut rh) = (0, 0);
        g::gtk_widget_get_size_request(r.content, &mut rw, &mut rh);
        assert_eq!(rw, 120);
        assert_eq!(rh, MIN_SHAPE_SIZE);
        // Its handles, side by side: the side of each
        let mut corners = Vec::new();
        collect(r.frame, g::gtk_box_get_type(), &mut corners);
        let mut sides = String::new();
        for &c in &corners {
            if let Some((sx, sy)) = resize_side(c) {
                sides.push_str(&format!(
                    "{sx},{sy} {} {},{};",
                    cursor_name(c).unwrap_or("(null)"),
                    g::gtk_widget_get_halign(c),
                    g::gtk_widget_get_valign(c)
                ));
            }
        }
        assert_eq!(
            sides,
            concat!(
                "-1,-1 (null) 1,1;0,-1 (null) 3,1;1,-1 (null) 2,1;-1,0 (null) 1,3;1,0 (null) 2,3;",
                "-1,1 (null) 1,2;0,1 (null) 3,2;1,1 (null) 2,2;"
            )
        );
        canvas_item_set_locked(rect, 0);
        let mut sides = String::new();
        for &c in &corners {
            if canvas_item_resize_side(c, null_mut(), null_mut()) != 0 {
                sides.push_str(&format!("{};", cursor_name(c).unwrap_or("(null)")));
            }
        }
        assert_eq!(sides, "nwse-resize;ns-resize;nesw-resize;ew-resize;ew-resize;nesw-resize;ns-resize;nwse-resize;");
        assert_eq!(cursor_name(r.content), Some("move"));
        // The label
        assert!(!r.label.is_null());
        assert!(visible(r.label));
        assert!(!can_target(r.label));
        assert_eq!(label_text(rect).as_deref(), Some("Label"));
        assert_eq!(label_text(null()), None);

        // An ellipse without a label: hidden until edited
        let b = canvas_doc_add_shape(p.doc, 300, 300, 100, 60, CANVAS_SHAPE_ELLIPSE);
        let ell = add(&p, b, 3);
        let e = m(ell);
        assert!(!e.label.is_null());
        assert!(!visible(e.label));
        assert_eq!(label_text(ell), None);
        // A line: no label, handles hidden, its cursor left to canvas_line
        let b = canvas_doc_add_shape(p.doc, 10, 300, 100, 60, CANVAS_SHAPE_ARROW);
        let pts = [CanvasPoint { x: 0.0, y: 0.0 }, CanvasPoint { x: 100.0, y: 60.0 }];
        glib::ffi::g_array_append_vals((*b).points.cast(), pts.as_ptr().cast(), 2);
        (*b).angle = 30.0;
        let line = add(&p, b, 4);
        let l = m(line);
        assert!(l.label.is_null());
        assert_eq!(l.angle, 0.0);
        assert_eq!(canvas_item_rotatable(line), 0);
        assert!(has_class(l.frame, "canvas-line"));
        assert_eq!(count_class(l.frame, "canvas-corner", true), 0);
        assert_eq!(cursor_name(l.content), None);
        assert_eq!((*l.points).len, 2);
        canvas_item_set_locked(line, 1);
        canvas_item_set_locked(line, 0);
        assert_eq!(cursor_name(l.content), None);
        // A pencil stroke: no label either
        let b = canvas_doc_add_shape(p.doc, 10, 10, 50, 50, CANVAS_SHAPE_FREEHAND);
        let pencil = add(&p, b, 5);
        assert!(m(pencil).label.is_null());
        page_show(&p);

        // Bounds: turned a quarter, the box on its side
        let rb = bounds(rect);
        assert_eq!(rb.w, MIN_SHAPE_SIZE);
        assert_eq!(rb.h, 120);
        assert_eq!(rb.x, 100 + 60 - MIN_SHAPE_SIZE / 2);
        let lb = bounds(line);
        assert_eq!(lb.x, l.x);
        assert!(lb.w >= l.w);
        // Placed turned: the frame turned around its centre
        let mut mt: gtk4::graphene::ffi::graphene_matrix_t = std::mem::zeroed();
        assert_ne!(g::gtk_widget_compute_transform(r.frame, p.fixed, &mut mt), 0);
        let pin = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
        let mut out = gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 };
        gtk4::graphene::ffi::graphene_matrix_transform_point(&mt, &pin, &mut out);
        assert!((out.x as f64 - (100.0 + 60.0 + MIN_SHAPE_SIZE as f64 / 2.0)).abs() <= 0.01);
        assert!((out.y as f64 - (80.0 + MIN_SHAPE_SIZE as f64 / 2.0 - 60.0)).abs() <= 0.01);
        r.angle = 0.0;
        r.x = -50;
        canvas_item_place(rect);
        assert_eq!(r.x, 0);
        canvas_item_place(null_mut());

        // Edited: the label shown and focused; in_label for it and inside it
        canvas_item_edit(ell);
        assert!(visible(e.label));
        assert!(can_target(e.label));
        assert_ne!(g::gtk_widget_has_focus(e.label), 0);
        assert_ne!(canvas_item_in_label(ell, e.label), 0);
        let inside = g::gtk_widget_get_first_child(e.label);
        if !inside.is_null() {
            assert_ne!(canvas_item_in_label(ell, inside), 0);
        }
        assert_eq!(canvas_item_in_label(ell, e.content), 0);
        assert_eq!(canvas_item_in_label(ell, null_mut()), 0);
        assert_eq!(canvas_item_in_label(rect, r.label), 0);
        assert_eq!(canvas_item_in_label(line, l.content), 0);
        // Left empty: hidden again, not a target
        g::gtk_widget_grab_focus(p.other);
        assert!(!visible(e.label));
        assert!(!can_target(e.label));
        // Typed in: kept shown
        canvas_item_edit(ell);
        calls_clear();
        let lbuf = g::gtk_text_view_get_buffer(e.label.cast());
        g::gtk_text_buffer_insert_at_cursor(lbuf, c"Hi".as_ptr(), -1);
        assert_eq!(calls(), "change 3;");
        g::gtk_widget_grab_focus(p.other);
        assert!(visible(e.label));
        // A selection in it cleared
        let (mut si, mut ei) = (iter(), iter());
        g::gtk_text_buffer_get_bounds(lbuf, &mut si, &mut ei);
        g::gtk_text_buffer_select_range(lbuf, &si, &ei);
        canvas_item_clear_text_selection(ell);
        assert_eq!(g::gtk_text_buffer_get_has_selection(lbuf), 0);
        // A line: the focus leaving drops its point
        l.active_point = 1;
        g::gtk_widget_grab_focus(l.frame);
        g::gtk_widget_grab_focus(p.other);
        assert_eq!(l.active_point, -1);
        // A shape edited without a label: selected
        canvas_item_edit(pencil);
        assert_eq!(focus_of(&p), m(pencil).frame);

        // Back as a document
        r.angle = 45.0;
        let doc = to_doc(&p);
        let bs = blocks(doc);
        assert_eq!(bs.len(), 4);
        let br = &bs[0];
        assert_eq!(br.shape_type, CANVAS_SHAPE_RECT);
        assert_eq!(s(br.stroke_color), Some("fg"));
        assert_eq!(br.angle, 45.0);
        assert_eq!(s(br.text), Some("Label"));
        assert_eq!(br.x, 0);
        assert_eq!(br.locked, 0);
        assert_eq!(s(bs[1].text), Some("Hi"));
        let bl = &bs[2];
        assert_eq!(bl.shape_type, CANVAS_SHAPE_ARROW);
        assert_eq!((*bl.points).len, 2);
        assert_eq!(bl.angle, 0.0);
        assert!(bl.text.is_null());
        doc_free(doc);
    }
    page_clear(p);
}

fn others() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    // SAFETY: the page's document, its blocks, items and widgets
    unsafe {
        // A picture: minimum size, crop of the whole picture by default
        let b = canvas_doc_add_image(p.doc, 5, 6, 10, 200, c"media/0001.png".as_ptr());
        (*b).crop_x = 0.25;
        (*b).crop_w = 0.0;
        (*b).start_id = 3;
        (*b).end_id = 4;
        let pic = add(&p, b, 6);
        let pi = m(pic);
        assert_eq!(pi.w, MIN_IMAGE_SIZE);
        assert_eq!(pi.h, 200);
        assert_eq!(pi.crop_w, 1.0);
        assert_eq!(pi.crop_h, 1.0);
        assert_eq!(pi.crop_x, 0.25);
        assert!((pi.aspect - MIN_IMAGE_SIZE as f64 / 200.0).abs() <= 1e-9);
        assert_eq!(pi.start_id, 3);
        assert_eq!(pi.end_id, 4);
        assert_eq!(cursor_name(pi.content), Some("move"));
        assert!(!with_class(pi.frame, "canvas-grip").is_null());
        canvas_item_set_locked(pic, 1);
        assert_eq!(cursor_name(pi.content), None);
        canvas_item_set_dir(pic, c"/elsewhere".as_ptr());
        canvas_item_set_dir(null_mut(), c"/elsewhere".as_ptr());
        // A table: its minimum size, its cells
        let b = canvas_doc_add_table(p.doc, 50, 60, 2, 3);
        canvas_table_set_cell(b, 1, 2, c"cell".as_ptr());
        canvas_table_set_col_width(b, 1, 77);
        let cols_w = (*b).w; // the columns' widths with the borders
        (*b).w = 10;
        (*b).h = 300;
        let tbl = add(&p, b, 7);
        let t = m(tbl);
        assert_eq!(t.w, 80);
        assert_eq!(t.h, 300);
        assert!(!t.table_block.is_null());
        assert_eq!(s(canvas_table_get_cell(t.table_block, 1, 2)), Some("cell"));
        let (mut rw, mut rh) = (0, 0);
        g::gtk_widget_get_size_request(t.frame, &mut rw, &mut rh);
        assert_eq!(rw, 80);
        assert_eq!(rh, 300);
        // An unknown kind, no block, no surface: nothing
        let b = canvas_doc_add_text(p.doc, 0, 0, 100, c"x".as_ptr());
        (*b).kind = 9;
        assert!(add(&p, b, 8).is_null());
        assert!(canvas_item_add(null_mut(), p.fixed, null(), null(), None, 0).is_null());
        assert!(canvas_item_add(null_mut(), null_mut(), null(), b, None, 0).is_null());
        page_show(&p);
        assert_eq!(calls(), "");

        let doc = to_doc(&p);
        let bs = blocks(doc);
        assert_eq!(bs.len(), 2);
        let bp = &bs[0];
        assert_eq!(bp.kind, CANVAS_BLOCK_IMAGE);
        assert_eq!(s(bp.src), Some("media/0001.png"));
        assert_eq!(bp.crop_x, 0.25);
        assert_eq!(bp.crop_w, 1.0);
        assert_ne!(bp.locked, 0);
        assert_eq!(bp.start_id, 3);
        let bt = &bs[1];
        assert_eq!(bt.kind, CANVAS_BLOCK_TABLE);
        assert_eq!(bt.table_rows, 2);
        assert_eq!(bt.table_cols, 3);
        assert_eq!(bt.w, cols_w); // set by the columns' widths
        assert_eq!(s(canvas_table_get_cell(&**bt, 1, 2)), Some("cell"));
        assert_eq!(canvas_table_get_col_width(&**bt, 1), 77);
        doc_free(doc);
    }
    page_clear(p);
}

/// The colour at (x, y) of widget w as drawn, 0xRRGGBB
fn pixel_at(w: *mut GtkWidget, x: i32, y: i32) -> u32 {
    use gtk4::cairo::ffi as cairo;
    // SAFETY: a mapped widget; the surface made and freed here
    unsafe {
        let (width, height) = (g::gtk_widget_get_width(w), g::gtk_widget_get_height(w));
        let paintable = g::gtk_widget_paintable_new(w);
        let snapshot = g::gtk_snapshot_new();
        gtk4::gdk::ffi::gdk_paintable_snapshot(paintable.cast(), snapshot.cast(), width as f64, height as f64);
        let node = g::gtk_snapshot_free_to_node(snapshot);
        glib::gobject_ffi::g_object_unref(paintable.cast());
        assert!(!node.is_null());
        let img = cairo::cairo_image_surface_create(cairo::FORMAT_RGB24, width, height);
        let cr = cairo::cairo_create(img);
        gtk4::gsk::ffi::gsk_render_node_draw(node, cr);
        cairo::cairo_destroy(cr);
        gtk4::gsk::ffi::gsk_render_node_unref(node);
        cairo::cairo_surface_flush(img);
        let d = cairo::cairo_image_surface_get_data(img).add((y * cairo::cairo_image_surface_get_stride(img) + 4 * x) as usize);
        let v = (d as *const u32).read_unaligned();
        cairo::cairo_surface_destroy(img);
        v & 0xffffff
    }
}

fn more() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    // A note folder with a picture: red on its left half, blue on its right
    let dir = tmp_dir("canvas-item-XXXXXX");
    let media = dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    let png = media.join("two.png");
    let png_c = cstr(png.to_str().unwrap());
    let dir_c = cstr(dir.to_str().unwrap());
    // SAFETY: the page's document, its blocks, items and widgets; a 2 x 1
    // pixbuf
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, 2, 1);
        let q = std::slice::from_raw_parts_mut(px::gdk_pixbuf_get_pixels(pb), 6);
        q.copy_from_slice(&[255, 0, 0, 0, 0, 255]);
        assert_ne!(px::gdk_pixbuf_save(pb, png_c.as_ptr(), c"png".as_ptr(), null_mut(), null::<c_char>()), 0);
        glib::gobject_ffi::g_object_unref(pb.cast());
        // Its right half cropped: blue all over; its height at least 24
        let b = canvas_doc_add_image(p.doc, 10, 10, 60, 10, c"media/two.png".as_ptr());
        (*b).crop_x = 0.5;
        (*b).crop_w = 0.5;
        (*b).crop_y = 0.0;
        (*b).crop_h = 1.0;
        let pic = canvas_item_add(1 as *mut CanvasPage, p.fixed, dir_c.as_ptr(), b, Some(on_change), 1);
        let pi = m(pic);
        assert_eq!(pi.h, MIN_IMAGE_SIZE);
        // A shape narrower than 16, a diamond: turned
        let b = canvas_doc_add_shape(p.doc, 200, 10, 40, 40, CANVAS_SHAPE_DIAMOND);
        (*b).w = 4; // (canvas_doc_add_shape() keeps 16 too)
        let dia = add(&p, b, 2);
        assert_eq!(m(dia).w, MIN_SHAPE_SIZE);
        assert_ne!(canvas_item_rotatable(dia), 0);
        // A table lower than 40
        let b = canvas_doc_add_table(p.doc, 300, 10, 1, 1);
        (*b).h = 10;
        let tbl = add(&p, b, 3);
        assert_eq!(m(tbl).h, 40);
        // A text box (no id: the document gives one) and a line
        let b = canvas_doc_add_text(p.doc, 10, 200, 120, c"one\ntwo\nthree".as_ptr());
        (*b).id = 0;
        let text = add(&p, b, 4);
        let b = canvas_doc_add_shape(p.doc, 300, 200, 100, 60, CANVAS_SHAPE_LINE);
        let pts = [CanvasPoint { x: 0.0, y: 0.0 }, CanvasPoint { x: 100.0, y: 60.0 }];
        glib::ffi::g_array_append_vals((*b).points.cast(), pts.as_ptr().cast(), 2);
        let line = add(&p, b, 5);
        page_show(&p);
        let end = glib::ffi::g_get_monotonic_time() + 3 * glib::ffi::G_USEC_PER_SEC as i64;
        while (g::gtk_widget_get_height(m(text).frame) == 0 || g::gtk_widget_get_width(pi.content) == 0)
            && glib::ffi::g_get_monotonic_time() < end
        {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        assert_eq!(
            pixel_at(pi.content, g::gtk_widget_get_width(pi.content) / 4, g::gtk_widget_get_height(pi.content) / 2),
            0x0000ff
        );
        // Its note folder only for a picture
        canvas_item_set_dir(text, c"/elsewhere".as_ptr());
        assert!(glib::gobject_ffi::g_object_get_data(m(text).frame.cast(), c"note-dir".as_ptr()).is_null());
        canvas_item_set_dir(pic, dir_c.as_ptr());
        assert_eq!(s(glib::gobject_ffi::g_object_get_data(pi.frame.cast(), c"note-dir".as_ptr()) as *const c_char), dir.to_str());
        // Bounds: the frame's height for a text box; a line never turned
        let r = bounds(text);
        assert_eq!(r.h, g::gtk_widget_get_height(m(text).frame));
        assert!(r.h > m(text).h);
        m(line).angle = 45.0;
        let r = bounds(line);
        assert_eq!(r.x, m(line).x);
        assert_eq!(r.y, m(line).y);
        // Back as a document: the crop, no angle for the line, an id
        let doc = to_doc(&p);
        let bs = blocks(doc);
        assert_eq!(bs[0].crop_x, 0.5);
        assert_eq!(bs[0].crop_h, 1.0);
        assert_eq!(bs[3].kind, CANVAS_BLOCK_TEXT);
        assert!(bs[3].id > 0);
        assert_eq!(bs[4].angle, 0.0);
        doc_free(doc);
        pi.crop_h = 0.5;
        let doc = to_doc(&p);
        assert_eq!(blocks(doc)[0].crop_h, 0.5);
        doc_free(doc);
    }
    page_clear(p);
    let _ = std::fs::remove_file(&png);
    let _ = std::fs::remove_dir(&media);
    let _ = std::fs::remove_dir(&dir);
}
