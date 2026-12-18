//! canvas_export: the page written as PNG (twice its size, the blocks' box
//! with a margin of 24, not past the page's top-left corner, the page's
//! background) and as SVG; an empty page, a path that cannot be written; a
//! bare surface with a widget that is not a block (the background painted
//! under the blocks, the SVG not scaled).

use crate::support::canvas_page_test::{page_test_close, page_test_open, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gdk_pixbuf::ffi as px;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_export::canvas_export_picture;
use lookin::canvas::canvas_geometry::CanvasRect;
use lookin::canvas::canvas_item::{canvas_item_add, canvas_item_bounds};
use lookin::canvas::canvas_page::{canvas_page_deselect, canvas_page_remove_selected, canvas_page_select_all};
use lookin::canvas::canvas_page_private::{CANVAS_FILL_SOLID, CANVAS_SHAPE_ELLIPSE, CANVAS_SHAPE_RECT};
use lookin::theme::palette::palette_rgb;
use std::path::Path;
use std::ptr::{null, null_mut};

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
    // SAFETY: a new document handed to page_test_open()
    unsafe {
        let doc = canvas_doc_new();
        let b = canvas_doc_add_shape(doc, x, y, 80, 60, CANVAS_SHAPE_RECT);
        (*b).fill_style = CANVAS_FILL_SOLID;
        canvas_doc_add_shape(doc, x + 200, y + 100, 40, 40, CANVAS_SHAPE_ELLIPSE);
        let t = page_test_open(doc);
        canvas_page_deselect(t.page);
        page_test_run(100);
        t
    }
}

/// canvas_export_picture(), the error's message when it fails
fn export(surface: *mut g::GtkWidget, path: &Path, svg: bool) -> Result<(), (u32, i32, String)> {
    let p = cstr(path.to_str().unwrap());
    let mut err: *mut glib::ffi::GError = null_mut();
    // SAFETY: a live surface, a C string, an error location
    unsafe {
        if canvas_export_picture(surface.cast(), p.as_ptr(), svg.into(), &mut err) != 0 {
            assert!(err.is_null());
            return Ok(());
        }
        assert!(!err.is_null());
        let e = ((*err).domain, (*err).code, borrowed((*err).message).unwrap_or("").to_string());
        glib::ffi::g_error_free(err);
        Err(e)
    }
}

/// A picture read back (unref it)
fn load(path: &Path) -> *mut px::GdkPixbuf {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a C string
    let pb = unsafe { px::gdk_pixbuf_new_from_file(p.as_ptr(), null_mut()) };
    assert!(!pb.is_null());
    pb
}

fn bg() -> (i32, i32, i32) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    // SAFETY: valid locations
    unsafe { palette_rgb(PAL_BG_VIEW, &mut r, &mut g, &mut b) };
    ((r * 255.0 + 0.5) as i32, (g * 255.0 + 0.5) as i32, (b * 255.0 + 0.5) as i32)
}

/// The pixel at (x, y): its first channels
fn pixel(pb: *mut px::GdkPixbuf, x: i32, y: i32) -> [i32; 4] {
    // SAFETY: (x, y) inside the picture
    unsafe {
        let p = px::gdk_pixbuf_get_pixels(pb).add((y * px::gdk_pixbuf_get_rowstride(pb) + x * px::gdk_pixbuf_get_n_channels(pb)) as usize);
        let a = if px::gdk_pixbuf_get_has_alpha(pb) != 0 { *p.add(3) as i32 } else { 255 };
        [*p as i32, *p.add(1) as i32, *p.add(2) as i32, a]
    }
}

/// The colour at (x, y) of pb is the page's background
fn is_bg(pb: *mut px::GdkPixbuf, x: i32, y: i32) -> bool {
    let (r, g, b) = bg();
    let p = pixel(pb, x, y);
    (p[0] - r).abs() <= 1 && (p[1] - g).abs() <= 1 && (p[2] - b).abs() <= 1
}

fn size(pb: *mut px::GdkPixbuf) -> (i32, i32) {
    // SAFETY: a live picture
    unsafe { (px::gdk_pixbuf_get_width(pb), px::gdk_pixbuf_get_height(pb)) }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case owns
    unsafe { glib::gobject_ffi::g_object_unref(p.cast()) };
}

fn surface(t: &PageTest) -> *mut g::GtkWidget {
    // SAFETY: the test's page
    unsafe { (*t.page).surface }
}

fn png() {
    if no_display() {
        return;
    }
    let t = open_page(100, 120);
    let path = t.base.join("out.png");
    assert_eq!(export(surface(&t), &path, false), Ok(()));
    let pb = load(&path);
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
    unref(pb);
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
    let pb = load(&path);
    assert_eq!(size(pb), ((250 + 24) * 2, (145 + 24) * 2));
    unref(pb);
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
    // SAFETY: the test's page
    unsafe {
        canvas_page_select_all(t.page);
        canvas_page_remove_selected(t.page);
    }
    let path = t.base.join("empty.png");
    // SAFETY: a quark
    let io = unsafe { gtk4::gio::ffi::g_io_error_quark() };
    assert_eq!(export(surface(&t), &path, false), Err((io, gtk4::gio::ffi::G_IO_ERROR_FAILED, "The canvas is empty.".to_string())));
    assert!(!path.exists());
    page_test_close(t);
}

fn bare() {
    if no_display() {
        return;
    }
    // A surface that draws no background of its own, a widget that is not
    // a block first on it
    // SAFETY: GTK started; the objects live until the end of the case
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 300);
        let fixed = g::gtk_fixed_new();
        g::gtk_window_set_child(win.cast(), fixed);
        g::gtk_fixed_put(fixed.cast(), g::gtk_label_new(c"not a block".as_ptr()), 0.0, 0.0);
        let doc = canvas_doc_new();
        let blk = canvas_doc_add_shape(doc, 100, 80, 60, 40, CANVAS_SHAPE_RECT);
        (*blk).fill_style = CANVAS_FILL_SOLID;
        let it = canvas_item_add(null_mut(), fixed.cast(), null(), blk, None, 0);
        g::gtk_window_present(win.cast());
        page_test_run(150);
        let mut bx = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_item_bounds(it, &mut bx);
        let base = tmp_dir("canvas-export-XXXXXX");
        let path = base.join("bare.png");
        assert!(export(fixed, &path, false).is_ok());
        let pb = load(&path);
        // The box of the block alone, the page's background painted under it
        assert_eq!(size(pb), ((bx.w + 48) * 2, (bx.h + 48) * 2));
        assert!(is_bg(pb, 2, 2));
        assert!(!is_bg(pb, (24 + 30) * 2, (24 + 20) * 2));
        unref(pb);
        std::fs::remove_file(&path).unwrap();
        // SVG at the page's scale: the block not drawn past its place
        let path = base.join("bare.svg");
        assert!(export(fixed, &path, true).is_ok());
        let pb = load(&path);
        assert_eq!(size(pb).0, bx.w + 48);
        assert!(is_bg(pb, 2, 2));
        assert!(!is_bg(pb, 24 + 30, 24 + 20));
        assert!(is_bg(pb, 24 + bx.w + 10, 24 + 20));
        unref(pb);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&base).unwrap();
        g::gtk_window_destroy(win.cast());
        page_test_run(20);
        canvas_doc_free(doc);
    }
}
