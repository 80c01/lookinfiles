//! canvas_crop: a cropped picture drawn, and the Crop dialog (its start
//! frame, the size label, a corner dragged, the frame moved, Reset, Apply,
//! Cancel, the destroy notify).

use crate::support::display::{no_display, render, window};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk_pixbuf::ffi as px;
use lookin::canvas::canvas_crop::*;
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_response, app_dialog_window_overlay_new};
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "canvas_crop",
    display: true,
    cases: &[("draw", draw), ("dialog", dialog)],
    init: Some(init),
    ..Suite::BASE
};

// AppResponse (src/widgets/dialog.h)
use lookin::widgets::dialog::{APP_RESPONSE_APPLY, APP_RESPONSE_CANCEL, APP_RESPONSE_OK, APP_RESPONSE_REJECT};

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

/// Logs "destroy <id>" when dropped with the callback holding it
struct Guard(isize);

impl Drop for Guard {
    fn drop(&mut self) {
        CALLS.with_borrow_mut(|c| c.push_str(&format!("destroy {};", self.0)));
    }
}

/// A callback logging its rectangle and id, and its drop
fn on_done(id: isize) -> CanvasCropCallback {
    let guard = Guard(id);
    Box::new(move |x, y, w, h| {
        let guard = &guard; // (the whole guard held, not its field)
        CALLS.with_borrow_mut(|c| c.push_str(&format!("done {x:.6} {y:.6} {w:.6} {h:.6} {};", guard.0)))
    })
}

fn win_of(w: *mut GtkWidget) -> Option<gtk4::Window> {
    // SAFETY: NULL or a live window
    (!w.is_null()).then(|| unsafe { glib::translate::from_glib_none(w.cast::<g::GtkWindow>()) })
}

/// A picture w x h: its left half red, its right half blue, in a folder of
/// its own (suites run at once by several runners never share it)
fn picture_new(w: i32, h: i32) -> PathBuf {
    let path = tmp_dir("test-canvas-crop-XXXXXX").join("picture.png");
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a new pixbuf of w x h, its pixels written inside it
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, w, h);
        let pixels = px::gdk_pixbuf_get_pixels(pb);
        let stride = px::gdk_pixbuf_get_rowstride(pb);
        for y in 0..h {
            for x in 0..w {
                let q = pixels.add((y * stride + 3 * x) as usize);
                *q = if x < w / 2 { 255 } else { 0 };
                *q.add(1) = 0;
                *q.add(2) = if x < w / 2 { 0 } else { 255 };
            }
        }
        assert!(px::gdk_pixbuf_save(pb, p.as_ptr(), c"png".as_ptr(), null_mut(), null::<c_char>()) != 0);
        glib::gobject_ffi::g_object_unref(pb.cast());
    }
    path
}

fn pixel(s: *mut cairo::cairo_surface_t, x: i32, y: i32) -> u32 {
    // SAFETY: (x, y) inside an ARGB32 image surface
    unsafe {
        cairo::cairo_surface_flush(s);
        let d = cairo::cairo_image_surface_get_data(s).add((y * cairo::cairo_image_surface_get_stride(s) + 4 * x) as usize);
        (d as *const u32).read_unaligned()
    }
}

fn draw_img(cr: *mut cairo::cairo_t, path: Option<&str>, x: f64, y: f64, w: f64, h: f64, dw: i32, dh: i32) {
    let (Some(path), false) = (path, cr.is_null()) else {
        return;
    };
    // SAFETY: a live cairo context
    let cr = unsafe { gtk4::cairo::Context::from_raw_none(cr) };
    canvas_draw_cropped_image(&cr, std::path::Path::new(path), x, y, w, h, dw, dh);
}

fn draw() {
    if no_display() {
        return;
    }
    let path = picture_new(40, 20);
    let p = path.to_str().unwrap();
    // SAFETY: a new surface and context, destroyed at the end
    unsafe {
        let s = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, 10, 10);
        let cr = cairo::cairo_create(s);
        // Nothing: no cairo, no file, a missing one, no size
        draw_img(null_mut(), Some(p), 0.0, 0.0, 1.0, 1.0, 10, 10);
        draw_img(cr, None, 0.0, 0.0, 1.0, 1.0, 10, 10);
        draw_img(cr, Some("/nonexistent/picture.png"), 0.0, 0.0, 1.0, 1.0, 10, 10);
        draw_img(cr, Some(p), 0.0, 0.0, 1.0, 1.0, 0, 10);
        draw_img(cr, Some(p), 0.0, 0.0, 1.0, 1.0, 10, -1);
        assert_eq!(pixel(s, 5, 5), 0);
        // The right half, scaled to the whole surface: blue
        draw_img(cr, Some(p), 0.5, 0.0, 0.5, 1.0, 10, 10);
        assert_eq!(pixel(s, 0, 0), 0xff0000ff);
        assert_eq!(pixel(s, 9, 9), 0xff0000ff);
        // The whole picture: red then blue
        draw_img(cr, Some(p), 0.0, 0.0, 1.0, 1.0, 10, 10);
        assert_eq!(pixel(s, 1, 5), 0xffff0000);
        assert_eq!(pixel(s, 8, 5), 0xff0000ff);
        // Out of the picture: clamped to its last column
        draw_img(cr, Some(p), 1.5, -1.0, 2.0, 3.0, 10, 10);
        assert_eq!(pixel(s, 1, 1), 0xff0000ff);
        // Only the destination size is painted
        cairo::cairo_set_operator(cr, cairo::OPERATOR_CLEAR);
        cairo::cairo_paint(cr);
        cairo::cairo_set_operator(cr, cairo::OPERATOR_OVER);
        draw_img(cr, Some(p), 0.0, 0.0, 0.5, 1.0, 4, 3);
        assert_eq!(pixel(s, 3, 2), 0xffff0000);
        assert_eq!(pixel(s, 4, 2), 0);
        assert_eq!(pixel(s, 3, 3), 0);
        cairo::cairo_destroy(cr);
        cairo::cairo_surface_destroy(s);
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(path.parent().unwrap());
}

struct Crop {
    win: *mut GtkWidget,
    dialog: *mut GtkWidget,
    area: *mut GtkWidget,
    size: *mut GtkWidget,
    drag: *mut g::GtkGesture,
}

fn label_text(w: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("").to_string()
}

fn find(w: *mut GtkWidget, ty: glib::ffi::GType, text: Option<&str>) -> *mut GtkWidget {
    // SAFETY: a live widget tree
    unsafe {
        let is = |t| glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) != 0;
        if is(ty) && text.is_none_or(|t| is(g::gtk_label_get_type()) && label_text(w).contains(t)) {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find(c, ty, text);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn settle(w: *mut GtkWidget) {
    // SAFETY: a mapped widget
    drop(unsafe { render(w) });
}

fn dialog_type() -> glib::ffi::GType {
    app_dialog_get_type()
}

fn open_crop(c: &mut Crop, path: &str, x: f64, y: f64, w: f64, h: f64, id: isize) -> bool {
    // SAFETY: GTK started; the window lives until the end of the case
    unsafe {
        if c.win.is_null() {
            c.win = window(app_dialog_window_overlay_new(g::gtk_label_new(c"page".as_ptr())));
        }
        canvas_crop_dialog_show(win_of(c.win).as_ref(), Some(std::path::Path::new(path)), x, y, w, h, on_done(id));
        let d = find(c.win, dialog_type(), None);
        c.dialog = d;
        if d.is_null() {
            return false;
        }
        c.area = find(d, g::gtk_drawing_area_get_type(), None);
        c.size = find(d, g::gtk_label_get_type(), Some("pixels"));
        let ctl = g::gtk_widget_observe_controllers(c.area);
        c.drag = null_mut();
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(ctl) {
            let o = gtk4::gio::ffi::g_list_model_get_item(ctl, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(o.cast(), g::gtk_gesture_drag_get_type()) != 0 {
                c.drag = o.cast();
            }
            glib::gobject_ffi::g_object_unref(o.cast());
        }
        glib::gobject_ffi::g_object_unref(ctl.cast());
    }
    settle(c.area);
    true
}

fn size_text(c: &Crop) -> String {
    label_text(c.size)
}

/// Where the picture (pw x ph) is shown in the area: scale and origin
fn placement(c: &Crop, pw: i32, ph: i32) -> (f64, f64, f64) {
    // SAFETY: the live area
    let (w, h) = unsafe { (g::gtk_widget_get_width(c.area), g::gtk_widget_get_height(c.area)) };
    let scale = ((w as f64 - 28.0) / pw as f64).min((h as f64 - 28.0) / ph as f64);
    (scale, (w as f64 - pw as f64 * scale) / 2.0, (h as f64 - ph as f64 * scale) / 2.0)
}

fn drag(c: &Crop, x: f64, y: f64, dx: f64, dy: f64) {
    // SAFETY: the live drag gesture; its signals take two doubles
    unsafe {
        let o: *mut glib::gobject_ffi::GObject = c.drag.cast();
        glib::gobject_ffi::g_signal_emit_by_name(o, c"drag-begin".as_ptr(), x, y);
        glib::gobject_ffi::g_signal_emit_by_name(o, c"drag-update".as_ptr(), dx, dy);
        glib::gobject_ffi::g_signal_emit_by_name(o, c"drag-end".as_ptr(), dx, dy);
    }
}

fn respond(c: &Crop, r: c_int) {
    // SAFETY: the live dialog
    unsafe { app_dialog_response(c.dialog.cast(), r) };
}

fn dialog() {
    if no_display() {
        return;
    }
    calls_clear();
    let path = picture_new(40, 20);
    let p = path.to_str().unwrap();
    let mut c = Crop { win: null_mut(), dialog: null_mut(), area: null_mut(), size: null_mut(), drag: null_mut() };
    // No picture, no window: no dialog, the data freed
    assert!(!open_crop(&mut c, "/nonexistent/picture.png", 0.0, 0.0, 1.0, 1.0, 1));
    canvas_crop_dialog_show(None, Some(&path), 0.0, 0.0, 1.0, 1.0, on_done(2));
    canvas_crop_dialog_show(win_of(c.win).as_ref(), None, 0.0, 0.0, 1.0, 1.0, on_done(3));
    assert_eq!(calls(), "destroy 1;destroy 2;destroy 3;");
    calls_clear();

    // A frame of a quarter of the picture, its size shown
    assert!(open_crop(&mut c, p, 0.25, 0.25, 0.5, 0.5, 4));
    assert_eq!(size_text(&c), "20 × 10 pixels");
    // SAFETY: the live area
    unsafe {
        assert!(g::gtk_widget_get_width(c.area) >= 360);
        assert!(g::gtk_widget_get_height(c.area) >= 240);
    }
    assert!(!c.drag.is_null());
    let (scale, ox, oy) = placement(&c, 40, 20);
    // Its bottom right corner dragged half way in: 10 wide, 5 high
    let (bx, by) = (ox + 0.75 * 40.0 * scale, oy + 0.75 * 20.0 * scale);
    drag(&c, bx + 3.0, by - 2.0, -0.25 * 40.0 * scale, -0.125 * 20.0 * scale);
    assert_eq!(size_text(&c), "10 × 8 pixels");
    // Dragged past the opposite corner: 8 pixels at least
    drag(&c, ox + 0.5 * 40.0 * scale, oy + 0.625 * 20.0 * scale, -400.0, -400.0);
    assert_eq!(size_text(&c), "8 × 8 pixels");
    // Reset: the whole picture, the dialog still open
    respond(&c, APP_RESPONSE_REJECT);
    assert_eq!(size_text(&c), "40 × 20 pixels");
    assert!(!find(c.win, dialog_type(), None).is_null());
    assert_eq!(calls(), "");
    // Top left corner dragged right and down by a quarter
    settle(c.area);
    drag(&c, ox - 4.0, oy + 4.0, 0.25 * 40.0 * scale, 0.25 * 20.0 * scale);
    assert_eq!(size_text(&c), "30 × 15 pixels");
    // The frame moved far left and up: kept in the picture
    drag(&c, ox + 0.6 * 40.0 * scale, oy + 0.6 * 20.0 * scale, -1000.0, -1000.0);
    assert_eq!(size_text(&c), "30 × 15 pixels");
    // A press outside the frame and the picture: nothing
    drag(&c, 2.0, 2.0, 50.0, 50.0);
    assert_eq!(size_text(&c), "30 × 15 pixels");
    // Moved far right and down: kept in the picture
    drag(&c, ox + 0.3 * 40.0 * scale, oy + 0.3 * 20.0 * scale, 1000.0, 1000.0);
    assert_eq!(size_text(&c), "30 × 15 pixels");
    // Its bottom left corner dragged right by a quarter
    drag(&c, ox + 0.25 * 40.0 * scale, oy + 20.0 * scale, 0.25 * 40.0 * scale, 0.0);
    assert_eq!(size_text(&c), "20 × 15 pixels");
    // Above the frame, in the picture: nothing either
    drag(&c, ox + 0.7 * 40.0 * scale, oy + 0.1 * 20.0 * scale, -1000.0, 0.0);
    // Apply: the frame given back, the dialog gone
    respond(&c, APP_RESPONSE_APPLY);
    assert_eq!(calls(), "done 0.500000 0.250000 0.500000 0.750000 4;destroy 4;");
    assert!(find(c.win, dialog_type(), None).is_null());
    calls_clear();

    // A frame out of the picture: the whole picture; Cancel gives nothing
    assert!(open_crop(&mut c, p, 0.5, 0.5, 0.75, 0.2, 5));
    assert_eq!(size_text(&c), "40 × 20 pixels");
    respond(&c, APP_RESPONSE_CANCEL);
    assert_eq!(calls(), "destroy 5;");
    calls_clear();
    // OK applies too; a frame inside the picture but for rounding kept,
    // cut at its side
    assert!(open_crop(&mut c, p, 0.5, 0.0, 0.50008, 1.0, 6));
    assert_eq!(size_text(&c), "20 × 20 pixels");
    respond(&c, APP_RESPONSE_OK);
    assert_eq!(calls(), "done 0.500000 0.000000 0.500000 1.000000 6;destroy 6;");

    // SAFETY: the case's window
    unsafe { g::gtk_window_destroy(c.win.cast()) };
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(path.parent().unwrap());
}
