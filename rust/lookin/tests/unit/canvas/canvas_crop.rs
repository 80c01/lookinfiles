//! canvas_crop: a cropped picture drawn, and the Crop dialog (its start
//! frame, the size label, a corner dragged, the frame moved, Reset, Apply,
//! Cancel, the destroy notify).

use crate::support::display::no_display;
use crate::support::gui::{all_of, controller, find, label_text, render, surface_pixel as pixel, window};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::cairo::{Context, Format, ImageSurface, Operator};
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk4::glib::Bytes;
use gtk4::prelude::*;
use gtk4::{DrawingArea, GestureDrag, Label, Window};
use lookin::canvas::canvas_crop::*;
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::{Path, PathBuf};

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

/// A picture w x h: its left half red, its right half blue, in a folder of
/// its own (suites run at once by several runners never share it)
fn picture_new(w: i32, h: i32) -> PathBuf {
    let path = tmp_dir("test-canvas-crop-XXXXXX").join("picture.png");
    let row: Vec<u8> = (0..w).flat_map(|x| if x < w / 2 { [255, 0, 0] } else { [0, 0, 255] }).collect();
    let pixels = Bytes::from_owned(row.repeat(h as usize));
    Pixbuf::from_bytes(&pixels, Colorspace::Rgb, false, 8, w, h, 3 * w).savev(&path, "png", &[]).expect("saved");
    path
}

#[allow(clippy::too_many_arguments)]
fn draw_img(cr: &Context, path: &str, x: f64, y: f64, w: f64, h: f64, dw: i32, dh: i32) {
    canvas_draw_cropped_image(cr, Path::new(path), x, y, w, h, dw, dh);
}

fn draw() {
    if no_display() {
        return;
    }
    let path = picture_new(40, 20);
    let p = path.to_str().unwrap();
    let s = &ImageSurface::create(Format::ARgb32, 10, 10).unwrap();
    let cr = &Context::new(s).unwrap();
    // Nothing: a missing file, no size
    draw_img(cr, "/nonexistent/picture.png", 0.0, 0.0, 1.0, 1.0, 10, 10);
    draw_img(cr, p, 0.0, 0.0, 1.0, 1.0, 0, 10);
    draw_img(cr, p, 0.0, 0.0, 1.0, 1.0, 10, -1);
    assert_eq!(pixel(s, 5, 5), 0);
    // The right half, scaled to the whole surface: blue
    draw_img(cr, p, 0.5, 0.0, 0.5, 1.0, 10, 10);
    assert_eq!(pixel(s, 0, 0), 0xff0000ff);
    assert_eq!(pixel(s, 9, 9), 0xff0000ff);
    // The whole picture: red then blue
    draw_img(cr, p, 0.0, 0.0, 1.0, 1.0, 10, 10);
    assert_eq!(pixel(s, 1, 5), 0xffff0000);
    assert_eq!(pixel(s, 8, 5), 0xff0000ff);
    // Out of the picture: clamped to its last column
    draw_img(cr, p, 1.5, -1.0, 2.0, 3.0, 10, 10);
    assert_eq!(pixel(s, 1, 1), 0xff0000ff);
    // Only the destination size is painted
    cr.set_operator(Operator::Clear);
    cr.paint().unwrap();
    cr.set_operator(Operator::Over);
    draw_img(cr, p, 0.0, 0.0, 0.5, 1.0, 4, 3);
    assert_eq!(pixel(s, 3, 2), 0xffff0000);
    assert_eq!(pixel(s, 4, 2), 0);
    assert_eq!(pixel(s, 3, 3), 0);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(path.parent().unwrap());
}

/// The dialog and its parts
struct Crop {
    dialog: AppDialog,
    area: DrawingArea,
    size: Label,
    drag: GestureDrag,
}

fn settle(area: &DrawingArea) {
    drop(render(area));
}

fn show_crop(win: &Window, path: &str, x: f64, y: f64, w: f64, h: f64, id: isize) -> Option<Crop> {
    canvas_crop_dialog_show(Some(win), Some(Path::new(path)), x, y, w, h, on_done(id));
    let dialog: AppDialog = find(win)?;
    let area: DrawingArea = find(&dialog).expect("the area");
    let size = all_of::<Label>(&dialog).into_iter().find(|l| l.text().contains("pixels")).expect("the size");
    let drag = controller(&area);
    settle(&area);
    Some(Crop { dialog, area, size, drag })
}

fn size_text(c: &Crop) -> String {
    label_text(&c.size)
}

/// Where the picture (pw x ph) is shown in the area: scale and origin
fn placement(c: &Crop, pw: i32, ph: i32) -> (f64, f64, f64) {
    let (w, h) = (c.area.width() as f64, c.area.height() as f64);
    let scale = ((w - 28.0) / pw as f64).min((h - 28.0) / ph as f64);
    (scale, (w - pw as f64 * scale) / 2.0, (h - ph as f64 * scale) / 2.0)
}

fn drag(c: &Crop, x: f64, y: f64, dx: f64, dy: f64) {
    c.drag.emit_by_name::<()>("drag-begin", &[&x, &y]);
    c.drag.emit_by_name::<()>("drag-update", &[&dx, &dy]);
    c.drag.emit_by_name::<()>("drag-end", &[&dx, &dy]);
}

fn respond(c: &Crop, r: c_int) {
    c.dialog.response(r);
}

/// An answer that closes the dialog, its last references dropped with c
fn close(c: Crop, r: c_int) {
    respond(&c, r);
}

fn dialog() {
    if no_display() {
        return;
    }
    calls_clear();
    let path = picture_new(40, 20);
    let p = path.to_str().unwrap();
    let win = window(window_overlay_new(Some(Label::new(Some("page")).upcast_ref())));
    // No picture, no window: no dialog, the data freed
    assert!(show_crop(&win, "/nonexistent/picture.png", 0.0, 0.0, 1.0, 1.0, 1).is_none());
    canvas_crop_dialog_show(None, Some(&path), 0.0, 0.0, 1.0, 1.0, on_done(2));
    canvas_crop_dialog_show(Some(&win), None, 0.0, 0.0, 1.0, 1.0, on_done(3));
    assert_eq!(calls(), "destroy 1;destroy 2;destroy 3;");
    calls_clear();

    // A frame of a quarter of the picture, its size shown
    let c = show_crop(&win, p, 0.25, 0.25, 0.5, 0.5, 4).expect("the dialog");
    assert_eq!(size_text(&c), "20 × 10 pixels");
    assert!(c.area.width() >= 360);
    assert!(c.area.height() >= 240);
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
    assert!(find::<AppDialog>(&win).is_some());
    assert_eq!(calls(), "");
    // Top left corner dragged right and down by a quarter
    settle(&c.area);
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
    close(c, APP_RESPONSE_APPLY);
    assert_eq!(calls(), "done 0.500000 0.250000 0.500000 0.750000 4;destroy 4;");
    assert!(find::<AppDialog>(&win).is_none());
    calls_clear();

    // A frame out of the picture: the whole picture; Cancel gives nothing
    let c = show_crop(&win, p, 0.5, 0.5, 0.75, 0.2, 5).expect("the dialog");
    assert_eq!(size_text(&c), "40 × 20 pixels");
    close(c, APP_RESPONSE_CANCEL);
    assert_eq!(calls(), "destroy 5;");
    calls_clear();
    // OK applies too; a frame inside the picture but for rounding kept,
    // cut at its side
    let c = show_crop(&win, p, 0.5, 0.0, 0.50008, 1.0, 6).expect("the dialog");
    assert_eq!(size_text(&c), "20 × 20 pixels");
    close(c, APP_RESPONSE_OK);
    assert_eq!(calls(), "done 0.500000 0.000000 0.500000 1.000000 6;destroy 6;");

    win.destroy();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(path.parent().unwrap());
}
