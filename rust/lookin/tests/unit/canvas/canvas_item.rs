//! canvas_item: blocks made into items on a page surface (a text box with
//! its runs, a picture, shapes with a label or as lines, a table; minimum
//! sizes, an unknown kind), their frames (grip, resize handles and their
//! sides, cursors), placed and turned, bounds, locked, centred, the label
//! typed in, styles typed with pending ones, the change callback, the
//! selection cleared, the focus, a cropped picture as drawn, the note
//! folder of pictures, and the items back as a document (crops, angles,
//! ids).

use crate::support::display::no_display;
use crate::support::{iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::translate::{IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_geometry::CanvasRect;
use lookin::canvas::canvas_item::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_text::{canvas_text_apply_styles, canvas_text_styles_at};
use std::cell::RefCell;

use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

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

/// The change callback of the items of page n
fn on_change(n: isize) -> CanvasItemNotify {
    Some(Rc::new(move || CALLS.with_borrow_mut(|c| c.push_str(&format!("change {n};")))))
}

struct Page {
    win: gtk4::Window,
    fixed: gtk4::Fixed,
    other: gtk4::Button,
}

fn page_init() -> Page {
    let win = gtk4::Window::new();
    win.set_default_size(600, 500);
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let other = gtk4::Button::with_label("other");
    bx.append(&other);
    let fixed = gtk4::Fixed::new();
    fixed.set_vexpand(true);
    bx.append(&fixed);
    win.set_child(Some(&bx));
    Page { win, fixed, other }
}

fn page_show(p: &Page) {
    p.win.present();
    for _ in 0..100 {
        iterate(false);
    }
    while p.fixed.width() == 0 {
        iterate(true);
    }
    for _ in 0..50 {
        iterate(false);
    }
}

fn page_clear(p: Page) {
    p.win.destroy();
}

/// A block of page n on the surface, its pictures read from dir
fn add_in(p: &Page, dir: &Path, b: &CanvasBlock, n: isize) -> Option<CanvasItemRef> {
    canvas_item_new(Weak::new(), &p.fixed, Some(dir), b, on_change(n))
}

fn add(p: &Page, b: &CanvasBlock, n: isize) -> CanvasItemRef {
    add_in(p, Path::new("/nonexistent"), b, n).expect("an item")
}

fn frame(it: &CanvasItemRef) -> gtk4::Widget {
    it.borrow().frame_widget().expect("a frame")
}

fn content(it: &CanvasItemRef) -> gtk4::Widget {
    it.borrow().content_widget().expect("a content")
}

/// The label of a shape (None: none)
fn label(it: &CanvasItemRef) -> Option<gtk4::Widget> {
    it.borrow().label.clone().map(|l| l.upcast())
}

fn lp(it: &CanvasItemRef) -> gtk4::Widget {
    label(it).expect("a label")
}

fn same(a: &CanvasItemRef, b: &CanvasItemRef) -> bool {
    Rc::ptr_eq(a, b)
}

/// The widgets of type Box under w (w too), in order
fn collect_boxes(w: &gtk4::Widget, out: &mut Vec<gtk4::Widget>) {
    if w.is::<gtk4::Box>() {
        out.push(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        collect_boxes(&x, out);
        c = x.next_sibling();
    }
}

fn with_class(w: &gtk4::Widget, cls: &str) -> Option<gtk4::Widget> {
    if w.has_css_class(cls) {
        return Some(w.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(f) = with_class(&x, cls) {
            return Some(f);
        }
        c = x.next_sibling();
    }
    None
}

fn count_class(w: &gtk4::Widget, cls: &str, visible_only: bool) -> u32 {
    let mut n = (w.has_css_class(cls) && (!visible_only || w.get_visible())) as u32;
    let mut c = w.first_child();
    while let Some(x) = c {
        n += count_class(&x, cls, visible_only);
        c = x.next_sibling();
    }
    n
}

fn cursor_name(w: &gtk4::Widget) -> Option<String> {
    w.cursor().and_then(|c| c.name()).map(|n| n.to_string())
}

fn styles_at(b: &gtk4::TextBuffer, offset: i32) -> u32 {
    canvas_text_styles_at(b, &b.iter_at_offset(offset))
}

fn focus_of(p: &Page) -> Option<gtk4::Widget> {
    gtk4::prelude::RootExt::focus(&p.win)
}

fn to_doc(p: &Page) -> CanvasDoc {
    canvas_items_doc(p.fixed.upcast_ref())
}

fn blocks(doc: &mut CanvasDoc) -> Vec<&mut CanvasBlock> {
    doc.blocks.iter_mut().collect()
}

fn bounds(it: &CanvasItemRef) -> CanvasRect {
    canvas_item_bounds(it)
}

fn text() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    let mut d = CanvasDoc::new();
    let b = d.add_text(30, -5, 40, "Hello world\nnext");
    b.centered = true;
    b.id = 7;
    b.group = 2;
    b.add_run(0, 5, CANVAS_STYLE_BOLD);
    let it = add(&p, b, 1);
    let fr = frame(&it);
    let ct = content(&it);
    assert!(canvas_item_find(&ct).is_some_and(|x| same(&x, &it)));
    assert!(canvas_item_find(&fr).is_some_and(|x| same(&x, &it)));
    assert!(canvas_item_find(p.fixed.upcast_ref()).is_none());
    {
        let i = it.borrow();
        assert_eq!(i.kind, CANVAS_BLOCK_TEXT);
        assert_eq!(i.id, 7);
        assert_eq!(i.group, 2);
        assert_eq!(i.active_point, -1);
        // Below the minimum width; placed at y 0 at least
        assert_eq!(i.w, MIN_TEXT_WIDTH);
        assert_eq!(i.y, 0);
    }
    assert_eq!(fr.size_request(), (MIN_TEXT_WIDTH, -1));
    let (fx, fy) = p.fixed.child_transform(&fr).map_or((0.0, 0.0), |t| t.to_translate());
    assert_eq!(fx, 30.0);
    assert_eq!(fy, 0.0);
    assert!(canvas_item_centered(&it.borrow()));
    canvas_item_set_centered(&it.borrow(), false);
    assert!(!canvas_item_centered(&it.borrow()));
    assert!(!canvas_item_rotatable(&it.borrow()));
    // Its grip and one resize handle, bottom right
    let grip = with_class(&fr, "canvas-grip").expect("a grip");
    assert_eq!(cursor_name(&grip).as_deref(), Some("move"));
    assert_eq!(grip.tooltip_text().as_deref(), Some("Drag to Move (Esc, then Arrows)"));
    assert_eq!(count_class(&fr, "canvas-corner", false), 1);
    let corner = with_class(&fr, "canvas-corner").expect("a corner");
    assert_eq!(canvas_item_handle_side(&corner), Some((1, 1)));
    assert_eq!(cursor_name(&corner).as_deref(), Some("nwse-resize"));
    assert_eq!(corner.tooltip_text().as_deref(), Some("Drag to Resize"));
    assert_eq!(canvas_item_handle_side(&grip), None);
    assert!(fr.is_focusable());
    assert!(fr.has_css_class("canvas-block"));
    assert!(ct.has_css_class("canvas-text"));

    // Typed: the change called; after a styled run, styled the same
    page_show(&p);
    calls_clear();
    let buf = it.borrow().buffer.clone().expect("a buffer");
    buf.place_cursor(&buf.iter_at_offset(5));
    buf.insert_at_cursor("XY");
    assert_eq!(calls(), "change 1;change 1;"); // the text, then its style
    assert_eq!(styles_at(&buf, 6), CANVAS_STYLE_BOLD);
    // Pending styles toggle the ones of the text before
    it.borrow_mut().pending = CANVAS_STYLE_BOLD | CANVAS_STYLE_ITALIC;
    buf.insert_at_cursor("z");
    assert_eq!(styles_at(&buf, 7), CANVAS_STYLE_ITALIC);
    assert_eq!(it.borrow().pending, 0);
    assert_eq!(it.borrow().insert_styles, 0);
    // The cursor moved: pending styles dropped
    it.borrow_mut().pending = CANVAS_STYLE_CODE;
    buf.place_cursor(&buf.iter_at_offset(0));
    assert_eq!(it.borrow().pending, 0);
    // At a line start: not the style of the line before
    canvas_text_apply_styles(&buf, 12, 15, CANVAS_STYLE_STRIKE);
    let mut at = buf.iter_at_line_offset(1, 0).expect("line 1");
    buf.insert(&mut at, "q");
    let at = buf.iter_at_line_offset(1, 0).expect("line 1");
    assert_eq!(canvas_text_styles_at(&buf, &at), 0);
    // A style applied: the change called
    calls_clear();
    canvas_text_apply_styles(&buf, 0, 2, CANVAS_STYLE_UNDERLINE);
    assert_ne!(calls(), "");

    // Back as a document: the runs and the centring
    canvas_item_set_centered(&it.borrow(), true);
    let mut doc = to_doc(&p);
    let bs = blocks(&mut doc);
    assert_eq!(bs.len(), 1);
    let back = &bs[0];
    assert_eq!(Some(back.text.as_str()), Some("HelloXYz world\nqnext"));
    assert!(back.centered);
    assert_eq!(back.id, 7);
    assert_eq!(back.group, 2);
    assert_eq!(back.w, MIN_TEXT_WIDTH);
    assert!(!back.runs.is_empty());
    let r0 = back.runs[0];
    assert_eq!(r0.start, 0);
    assert_eq!(r0.end, 2);
    assert_eq!(r0.styles, CANVAS_STYLE_BOLD | CANVAS_STYLE_UNDERLINE);

    // A selection cleared
    buf.select_range(&buf.iter_at_offset(4), &buf.iter_at_offset(1));
    canvas_item_clear_text_selection(&it);
    assert!(!buf.has_selection());
    assert_eq!(buf.iter_at_mark(&buf.get_insert()).offset(), 4);

    // Edited: the text view has the focus; selected: the frame
    canvas_item_edit(&it);
    assert_eq!(focus_of(&p), Some(ct.clone()));
    canvas_item_select(&it);
    assert_eq!(focus_of(&p), Some(fr.clone()));

    // Locked: no move cursor, the class; unlocked again
    canvas_item_set_locked(&it, true);
    assert_ne!(it.borrow().locked, 0);
    assert_eq!(cursor_name(&grip), None);
    assert_eq!(cursor_name(&corner), None);
    assert!(fr.has_css_class("canvas-locked"));
    canvas_item_set_locked(&it, false);
    assert_eq!(cursor_name(&grip).as_deref(), Some("move"));
    assert_eq!(cursor_name(&corner).as_deref(), Some("nwse-resize"));
    assert!(!fr.has_css_class("canvas-locked"));
    page_clear(p);
}

fn label_text(it: &CanvasItemRef) -> Option<String> {
    canvas_item_label(&it.borrow())
}

fn shapes() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    let mut d = CanvasDoc::new();
    // A rectangle with a label, turned
    let b = d.add_shape(100, 80, 120, 10, CANVAS_SHAPE_RECT);
    b.stroke_color = String::new();
    b.stroke_width = 0;
    b.angle = 450.0;
    b.text = "Label".to_string();
    b.locked = true;
    let rect = add(&p, b, 2);
    let rf = frame(&rect);
    let rc = content(&rect);
    {
        let r = rect.borrow();
        assert_eq!(r.stroke_color, "fg");
        assert_eq!(r.stroke_width, 2);
        assert_eq!(r.h, MIN_SHAPE_SIZE);
        assert!((r.aspect - 120.0 / MIN_SHAPE_SIZE as f64).abs() <= 1e-9);
        assert_eq!(r.angle, 90.0);
        assert_ne!(r.locked, 0);
        assert!(canvas_item_rotatable(&r));
    }
    assert!(rf.has_css_class("canvas-locked"));
    assert!(with_class(&rf, "canvas-grip").is_none());
    assert_eq!(count_class(&rf, "canvas-corner", true), 8);
    assert_eq!(cursor_name(&rc), None);
    assert_eq!(rc.size_request(), (120, MIN_SHAPE_SIZE));
    // Its handles, side by side: the side of each
    let mut corners = Vec::new();
    collect_boxes(&rf, &mut corners);
    let mut sides = String::new();
    for c in &corners {
        if let Some((sx, sy)) = canvas_item_handle_side(c) {
            sides.push_str(&format!(
                "{sx},{sy} {} {},{};",
                cursor_name(c).as_deref().unwrap_or("(null)"),
                c.halign().into_glib(),
                c.valign().into_glib()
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
    canvas_item_set_locked(&rect, false);
    let mut sides = String::new();
    for c in &corners {
        if canvas_item_handle_side(c).is_some() {
            sides.push_str(&format!("{};", cursor_name(c).as_deref().unwrap_or("(null)")));
        }
    }
    assert_eq!(sides, "nwse-resize;ns-resize;nesw-resize;ew-resize;ew-resize;nesw-resize;ns-resize;nwse-resize;");
    assert_eq!(cursor_name(&rc).as_deref(), Some("move"));
    // The label
    assert!(label(&rect).is_some());
    assert!(lp(&rect).get_visible());
    assert!(!lp(&rect).can_target());
    assert_eq!(label_text(&rect).as_deref(), Some("Label"));

    // An ellipse without a label: hidden until edited
    let b = d.add_shape(300, 300, 100, 60, CANVAS_SHAPE_ELLIPSE);
    let ell = add(&p, b, 3);
    assert!(label(&ell).is_some());
    assert!(!lp(&ell).get_visible());
    assert_eq!(label_text(&ell), None);
    // A line: no label, handles hidden, its cursor left to canvas_line
    let b = d.add_shape(10, 300, 100, 60, CANVAS_SHAPE_ARROW);
    let pts = [CanvasPoint { x: 0.0, y: 0.0 }, CanvasPoint { x: 100.0, y: 60.0 }];
    b.points.extend_from_slice(&pts[..2]);
    b.angle = 30.0;
    let line = add(&p, b, 4);
    let lf = frame(&line);
    let lc = content(&line);
    assert!(label(&line).is_none());
    assert_eq!(line.borrow().angle, 0.0);
    assert!(!canvas_item_rotatable(&line.borrow()));
    assert!(lf.has_css_class("canvas-line"));
    assert_eq!(count_class(&lf, "canvas-corner", true), 0);
    assert_eq!(cursor_name(&lc), None);
    assert_eq!(line.borrow().points.len(), 2);
    canvas_item_set_locked(&line, true);
    canvas_item_set_locked(&line, false);
    assert_eq!(cursor_name(&lc), None);
    // A pencil stroke: no label either
    let b = d.add_shape(10, 10, 50, 50, CANVAS_SHAPE_FREEHAND);
    let pencil = add(&p, b, 5);
    assert!(label(&pencil).is_none());
    page_show(&p);

    // Bounds: turned a quarter, the box on its side
    let rb = bounds(&rect);
    assert_eq!(rb.w, MIN_SHAPE_SIZE);
    assert_eq!(rb.h, 120);
    assert_eq!(rb.x, 100 + 60 - MIN_SHAPE_SIZE / 2);
    let lb = bounds(&line);
    assert_eq!(lb.x, line.borrow().x);
    assert!(lb.w >= line.borrow().w);
    // Placed turned: the frame turned around its centre
    let mt = rf.compute_transform(&p.fixed).expect("a transform");
    let out = mt.transform_point(&gtk4::graphene::Point::new(0.0, 0.0));
    assert!((out.x() as f64 - (100.0 + 60.0 + MIN_SHAPE_SIZE as f64 / 2.0)).abs() <= 0.01);
    assert!((out.y() as f64 - (80.0 + MIN_SHAPE_SIZE as f64 / 2.0 - 60.0)).abs() <= 0.01);
    {
        let mut r = rect.borrow_mut();
        r.angle = 0.0;
        r.x = -50;
    }
    canvas_item_place(&rect);
    assert_eq!(rect.borrow().x, 0);

    // Edited: the label shown and focused; in_label for it and inside it
    canvas_item_edit(&ell);
    let el = lp(&ell);
    assert!(el.get_visible());
    assert!(el.can_target());
    assert!(el.has_focus());
    assert!(canvas_item_in_label(&ell.borrow(), Some(&el)));
    if let Some(inside) = el.first_child() {
        assert!(canvas_item_in_label(&ell.borrow(), Some(&inside)));
    }
    assert!(!canvas_item_in_label(&ell.borrow(), Some(&content(&ell))));
    assert!(!canvas_item_in_label(&ell.borrow(), None));
    assert!(!canvas_item_in_label(&rect.borrow(), Some(&lp(&rect))));
    assert!(!canvas_item_in_label(&line.borrow(), Some(&lc)));
    // Left empty: hidden again, not a target
    p.other.grab_focus();
    assert!(!el.get_visible());
    assert!(!el.can_target());
    // Typed in: kept shown
    canvas_item_edit(&ell);
    calls_clear();
    let lbuf = el.downcast_ref::<gtk4::TextView>().expect("a text view").buffer();
    lbuf.insert_at_cursor("Hi");
    assert_eq!(calls(), "change 3;");
    p.other.grab_focus();
    assert!(el.get_visible());
    // A selection in it cleared
    let (si, ei) = lbuf.bounds();
    lbuf.select_range(&si, &ei);
    canvas_item_clear_text_selection(&ell);
    assert!(!lbuf.has_selection());
    // A line: the focus leaving drops its point
    line.borrow_mut().active_point = 1;
    lf.grab_focus();
    p.other.grab_focus();
    assert_eq!(line.borrow().active_point, -1);
    // A shape edited without a label: selected
    canvas_item_edit(&pencil);
    assert_eq!(focus_of(&p), Some(frame(&pencil)));

    // Back as a document
    rect.borrow_mut().angle = 45.0;
    let mut doc = to_doc(&p);
    let bs = blocks(&mut doc);
    assert_eq!(bs.len(), 4);
    let br = &bs[0];
    assert_eq!(br.shape_type, CANVAS_SHAPE_RECT);
    assert_eq!(Some(br.stroke_color.as_str()), Some("fg"));
    assert_eq!(br.angle, 45.0);
    assert_eq!(Some(br.text.as_str()), Some("Label"));
    assert_eq!(br.x, 0);
    assert!(!br.locked);
    assert_eq!(Some(bs[1].text.as_str()), Some("Hi"));
    let bl = &bs[2];
    assert_eq!(bl.shape_type, CANVAS_SHAPE_ARROW);
    assert_eq!(bl.points.len(), 2);
    assert_eq!(bl.angle, 0.0);
    assert!(bl.text.is_empty());
    page_clear(p);
}

fn others() {
    if no_display() {
        return;
    }
    calls_clear();
    let p = page_init();
    let mut d = CanvasDoc::new();
    // A picture: minimum size, crop of the whole picture by default
    let b = d.add_image(5, 6, 10, 200, "media/0001.png");
    b.crop_x = 0.25;
    b.crop_w = 0.0;
    b.start_id = 3;
    b.end_id = 4;
    let pic = add(&p, b, 6);
    {
        let pi = pic.borrow();
        assert_eq!(pi.w, MIN_IMAGE_SIZE);
        assert_eq!(pi.h, 200);
        assert_eq!(pi.crop_w, 1.0);
        assert_eq!(pi.crop_h, 1.0);
        assert_eq!(pi.crop_x, 0.25);
        assert!((pi.aspect - MIN_IMAGE_SIZE as f64 / 200.0).abs() <= 1e-9);
        assert_eq!(pi.start_id, 3);
        assert_eq!(pi.end_id, 4);
    }
    assert_eq!(cursor_name(&content(&pic)).as_deref(), Some("move"));
    assert!(with_class(&frame(&pic), "canvas-grip").is_some());
    canvas_item_set_locked(&pic, true);
    assert_eq!(cursor_name(&content(&pic)), None);
    canvas_item_set_dir(&pic, Some(Path::new("/elsewhere")));
    // A table: its minimum size, its cells
    let b = d.add_table(50, 60, 2, 3);
    b.set_cell(1, 2, "cell");
    b.set_col_width(1, 77);
    let cols_w = b.w; // the columns' widths with the borders
    b.w = 10;
    b.h = 300;
    let tbl = add(&p, b, 7);
    assert_eq!(tbl.borrow().w, 80);
    assert_eq!(tbl.borrow().h, 300);
    let tb = lookin::canvas::canvas_table::canvas_table_block(&content(&tbl)).unwrap();
    assert_eq!(tb.cell(1, 2), "cell");
    assert_eq!(frame(&tbl).size_request(), (80, 300));
    // An unknown kind: nothing
    let b = d.add_text(0, 0, 100, "x");
    b.kind = 9;
    assert!(add_in(&p, Path::new("/nonexistent"), b, 8).is_none());
    page_show(&p);
    assert_eq!(calls(), "");

    let mut doc = to_doc(&p);
    let bs = blocks(&mut doc);
    assert_eq!(bs.len(), 2);
    let bp = &bs[0];
    assert_eq!(bp.kind, CANVAS_BLOCK_IMAGE);
    assert_eq!(Some(bp.src.as_str()), Some("media/0001.png"));
    assert_eq!(bp.crop_x, 0.25);
    assert_eq!(bp.crop_w, 1.0);
    assert!(bp.locked);
    assert_eq!(bp.start_id, 3);
    let bt = &bs[1];
    assert_eq!(bt.kind, CANVAS_BLOCK_TABLE);
    assert_eq!(bt.table_rows, 2);
    assert_eq!(bt.table_cols, 3);
    assert_eq!(bt.w, cols_w); // set by the columns' widths
    assert_eq!(Some(bt.cell(1, 2)), Some("cell"));
    assert_eq!(bt.col_width(1), 77);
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
    let mut d = CanvasDoc::new();
    // A note folder with a picture: red on its left half, blue on its right
    let dir = tmp_dir("canvas-item-XXXXXX");
    let media = dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    let png = media.join("two.png");
    let pb = gtk4::gdk_pixbuf::Pixbuf::from_bytes(&gtk4::glib::Bytes::from(&[255u8, 0, 0, 0, 0, 255]),
                                                  gtk4::gdk_pixbuf::Colorspace::Rgb, false, 8, 2, 1, 6);
    pb.savev(&png, "png", &[]).expect("saved");
    // Its right half cropped: blue all over; its height at least 24
    let b = d.add_image(10, 10, 60, 10, "media/two.png");
    b.crop_x = 0.5;
    b.crop_w = 0.5;
    b.crop_y = 0.0;
    b.crop_h = 1.0;
    let pic = add_in(&p, &dir, b, 1).expect("a picture");
    assert_eq!(pic.borrow().h, MIN_IMAGE_SIZE);
    // A shape narrower than 16, a diamond: turned
    let b = d.add_shape(200, 10, 40, 40, CANVAS_SHAPE_DIAMOND);
    b.w = 4; // (canvas_doc_add_shape() keeps 16 too)
    let dia = add(&p, b, 2);
    assert_eq!(dia.borrow().w, MIN_SHAPE_SIZE);
    assert!(canvas_item_rotatable(&dia.borrow()));
    // A table lower than 40
    let b = d.add_table(300, 10, 1, 1);
    b.h = 10;
    let tbl = add(&p, b, 3);
    assert_eq!(tbl.borrow().h, 40);
    // A text box (no id: the document gives one) and a line
    let b = d.add_text(10, 200, 120, "one\ntwo\nthree");
    b.id = 0;
    let text = add(&p, b, 4);
    let b = d.add_shape(300, 200, 100, 60, CANVAS_SHAPE_LINE);
    let pts = [CanvasPoint { x: 0.0, y: 0.0 }, CanvasPoint { x: 100.0, y: 60.0 }];
    b.points.extend_from_slice(&pts[..2]);
    let line = add(&p, b, 5);
    page_show(&p);
    let tf = frame(&text);
    let pc = content(&pic);
    let end = Instant::now() + Duration::from_secs(3);
    while (tf.height() == 0 || pc.width() == 0) && Instant::now() < end {
        iterate(false);
    }
    let pcp: *mut GtkWidget = pc.to_glib_none().0;
    assert_eq!(pixel_at(pcp, pc.width() / 4, pc.height() / 2), 0x0000ff);
    // Its note folder only for a picture
    canvas_item_set_dir(&text, Some(Path::new("/elsewhere")));
    assert!(text.borrow().dir.is_none());
    canvas_item_set_dir(&pic, Some(&dir));
    assert_eq!(pic.borrow().dir.as_deref(), Some(dir.as_path()));
    // Bounds: the frame's height for a text box; a line never turned
    let r = bounds(&text);
    assert_eq!(r.h, tf.height());
    assert!(r.h > text.borrow().h);
    line.borrow_mut().angle = 45.0;
    let r = bounds(&line);
    assert_eq!(r.x, line.borrow().x);
    assert_eq!(r.y, line.borrow().y);
    // Back as a document: the crop, no angle for the line, an id
    let mut doc = to_doc(&p);
    let bs = blocks(&mut doc);
    assert_eq!(bs[0].crop_x, 0.5);
    assert_eq!(bs[0].crop_h, 1.0);
    assert_eq!(bs[3].kind, CANVAS_BLOCK_TEXT);
    assert!(bs[3].id > 0);
    assert_eq!(bs[4].angle, 0.0);
    pic.borrow_mut().crop_h = 0.5;
    let mut doc = to_doc(&p);
    assert_eq!(blocks(&mut doc)[0].crop_h, 0.5);
    page_clear(p);
    let _ = std::fs::remove_file(&png);
    let _ = std::fs::remove_dir(&media);
    let _ = std::fs::remove_dir(&dir);
}
