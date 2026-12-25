//! canvas_export: the page written as PNG (twice its size, the blocks' box
//! with a margin of 24, not past the page's top-left corner, the page's
//! background) and as SVG; an empty page, a path that cannot be written; a
//! bare surface with a widget that is not a block (the background painted
//! under the blocks, the SVG not scaled).

use crate::support::canvas_page_test::{page_test_close, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk_pixbuf::Pixbuf;
use gtk4::gio::IOErrorEnum;
use gtk4::prelude::*;
use gtk4::{Fixed, Label, Window};
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_export::canvas_export_picture;
use lookin::canvas::canvas_item::{canvas_item_bounds, canvas_item_new};
use lookin::canvas::canvas_page::{canvas_page_deselect, canvas_page_remove_selected, canvas_page_select_all};
use lookin::canvas::canvas_page_private::{CANVAS_FILL_SOLID, CANVAS_SHAPE_ELLIPSE, CANVAS_SHAPE_RECT};
use lookin::theme::palette::palette_rgb;
use std::path::Path;
use std::rc::Weak;

pub const SUITE: Suite = Suite {
    name: "canvas_export",
    display: true,
    cases: &[("png", png), ("edge_svg", edge_svg), ("bare", bare)],
    init: Some(init),
    ..Suite::BASE
};

// PaletteRole (src/theme/palette.h)
const PAL_BG_VIEW: i32 = 2;

fn init() {
    setenv("LANGUAGE", "C");
}

fn open_page(x: i32, y: i32) -> PageTest {
    let mut doc = CanvasDoc::new();
    let b = doc.add_shape(x, y, 80, 60, CANVAS_SHAPE_RECT);
    b.fill_style = CANVAS_FILL_SOLID;
    doc.add_shape(x + 200, y + 100, 40, 40, CANVAS_SHAPE_ELLIPSE);
    let t = page_test_open(doc);
    canvas_page_deselect(&t.page);
    page_test_run(100);
    t
}

/// canvas_export_picture(), the error's message when it fails
fn export(surface: &Fixed, path: &Path, svg: bool) -> Result<(), (Option<IOErrorEnum>, String)> {
    canvas_export_picture(surface.upcast_ref(), path, svg).map_err(|e| (e.kind(), e.message().to_string()))
}

/// A picture read back
fn load(path: &Path) -> Pixbuf {
    Pixbuf::from_file(path).expect("a picture")
}

fn bg() -> (i32, i32, i32) {
    let (r, g, b) = palette_rgb(PAL_BG_VIEW);
    ((r * 255.0 + 0.5) as i32, (g * 255.0 + 0.5) as i32, (b * 255.0 + 0.5) as i32)
}

/// The pixel at (x, y): its first channels
fn pixel(pb: &Pixbuf, x: i32, y: i32) -> [i32; 4] {
    let (pixels, at) = (pb.read_pixel_bytes(), (y * pb.rowstride() + x * pb.n_channels()) as usize);
    let p = |i: usize| pixels[at + i] as i32;
    [p(0), p(1), p(2), if pb.has_alpha() { p(3) } else { 255 }]
}

/// The colour at (x, y) of pb is the page's background
fn is_bg(pb: &Pixbuf, x: i32, y: i32) -> bool {
    let (r, g, b) = bg();
    let p = pixel(pb, x, y);
    (p[0] - r).abs() <= 1 && (p[1] - g).abs() <= 1 && (p[2] - b).abs() <= 1
}

fn size(pb: &Pixbuf) -> (i32, i32) {
    (pb.width(), pb.height())
}

fn surface(t: &PageTest) -> &Fixed {
    t.page.surface()
}

fn png() {
    if no_display() {
        return;
    }
    let t = open_page(100, 120);
    let path = t.base.join("out.png");
    assert_eq!(export(surface(&t), &path, false), Ok(()));
    let pb = &load(&path);
    // The box (100, 120) - (340, 260), 24 around, twice as big
    assert_eq!(size(pb), ((240 + 48) * 2, (140 + 48) * 2));
    // The corner: the page's background
    let (r, g, b) = bg();
    let c = pixel(pb, 0, 0);
    assert!((c[0] - r).abs() <= 1);
    assert!((c[1] - g).abs() <= 1);
    assert!((c[2] - b).abs() <= 1);
    assert_eq!(c[3], 255);
    // The filled rectangle drawn inside: not the background there
    let i = pixel(pb, (24 + 40) * 2, (24 + 30) * 2);
    assert!((i[0] - c[0]).abs() + (i[1] - c[1]).abs() + (i[2] - c[2]).abs() > 10);
    page_test_close(t);
}

fn edge_svg() {
    if no_display() {
        return;
    }
    // Near the page's corner: the margin cut there
    let t = open_page(10, 5);
    let path = t.base.join("out.png");
    assert!(export(surface(&t), &path, false).is_ok());
    let pb = &load(&path);
    assert_eq!(size(pb), ((250 + 24) * 2, (145 + 24) * 2));
    // SVG: at the page's scale
    let path = t.base.join("out.svg");
    assert_eq!(export(surface(&t), &path, true), Ok(()));
    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.contains("<svg"));
    assert!(svg.contains("width=\"274\""));
    assert!(svg.contains("height=\"169\""));
    // A folder that does not exist: an error
    let path = t.base.join("no").join("such").join("out.png");
    assert!(export(surface(&t), &path, false).is_err());
    // Empty: an error
    canvas_page_select_all(&t.page);
    canvas_page_remove_selected(&t.page);
    let path = t.base.join("empty.png");
    assert_eq!(export(surface(&t), &path, false), Err((Some(IOErrorEnum::Failed), "The canvas is empty.".to_string())));
    assert!(!path.exists());
    page_test_close(t);
}

fn bare() {
    if no_display() {
        return;
    }
    // A surface that draws no background of its own, a widget that is not
    // a block first on it
    let win = Window::new();
    win.set_default_size(400, 300);
    let fixed = &Fixed::new();
    win.set_child(Some(fixed));
    fixed.put(&Label::new(Some("not a block")), 0.0, 0.0);
    let mut doc = CanvasDoc::new();
    let blk = doc.add_shape(100, 80, 60, 40, CANVAS_SHAPE_RECT);
    blk.fill_style = CANVAS_FILL_SOLID;
    let it = canvas_item_new(Weak::new(), fixed, None, blk, None).expect("a block");
    win.present();
    page_test_run(150);
    let bx = canvas_item_bounds(&it);
    let base = tmp_dir("canvas-export-XXXXXX");
    let path = base.join("bare.png");
    assert!(export(fixed, &path, false).is_ok());
    let pb = &load(&path);
    // The box of the block alone, the page's background painted under it
    assert_eq!(size(pb), ((bx.w + 48) * 2, (bx.h + 48) * 2));
    assert!(is_bg(pb, 2, 2));
    assert!(!is_bg(pb, (24 + 30) * 2, (24 + 20) * 2));
    std::fs::remove_file(&path).unwrap();
    // SVG at the page's scale: the block not drawn past its place
    let path = base.join("bare.svg");
    assert!(export(fixed, &path, true).is_ok());
    let pb = &load(&path);
    assert_eq!(size(pb).0, bx.w + 48);
    assert!(is_bg(pb, 2, 2));
    assert!(!is_bg(pb, 24 + 30, 24 + 20));
    assert!(is_bg(pb, 24 + bx.w + 10, 24 + 20));
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&base).unwrap();
    win.destroy();
    page_test_run(20);
}
