//! Export the Canvas page as a picture (src/canvas/canvas_export.h): the
//! blocks on the page surface, as drawn (theme colours, on the page
//! background), cropped to them with a margin. PNG at twice the page
//! scale, or SVG.

use crate::canvas::canvas_geometry::CanvasRect;
use crate::canvas::canvas_item::{canvas_item_bounds, canvas_item_of};
use crate::gettext::tr;
use crate::theme::palette::{palette_rgb, PAL_BG_VIEW};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::gsk::ffi as gsk;
use std::ffi::{c_char, c_int};

type Widget = gtk::GtkWidget;

const EXPORT_MARGIN: c_int = 24;
const PNG_SCALE: f64 = 2.0;

extern "C" {
    fn cairo_svg_surface_create(filename: *const c_char, width: f64, height: f64) -> *mut cairo::cairo_surface_t;
    fn cairo_surface_write_to_png(surface: *mut cairo::cairo_surface_t, filename: *const c_char) -> cairo::cairo_status_t;
}

/// Box around the blocks on the surface; None when there is none
unsafe fn blocks_box(surface: *mut Widget) -> Option<(c_int, c_int, c_int, c_int)> {
    let (mut x0, mut y0, mut x1, mut y1) = (c_int::MAX, c_int::MAX, c_int::MIN, c_int::MIN);
    let mut c = gtk::gtk_widget_get_first_child(surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if !it.is_null() {
            let mut b = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
            canvas_item_bounds(it, &mut b);
            x0 = x0.min(b.x);
            y0 = y0.min(b.y);
            x1 = x1.max(b.x.wrapping_add(b.w));
            y1 = y1.max(b.y.wrapping_add(b.h));
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    if x0 == c_int::MAX {
        return None;
    }
    let x = x0.wrapping_sub(EXPORT_MARGIN).max(0);
    let y = y0.wrapping_sub(EXPORT_MARGIN).max(0);
    Some((x, y, x1.wrapping_add(EXPORT_MARGIN).wrapping_sub(x), y1.wrapping_add(EXPORT_MARGIN).wrapping_sub(y)))
}

unsafe fn set_error(error: *mut *mut gl::GError, code: c_int, message: *const c_char) {
    gl::g_set_error_literal(error, gio::g_io_error_quark(), code, message);
}

/// Write the picture of surface (a page shown in the window) to path.
/// FALSE with error set when the page is empty or cannot be drawn.
///
/// # Safety
/// `surface` a widget, `path` a C string, `error` NULL or a GError return
/// location.
#[no_mangle]
pub unsafe extern "C" fn canvas_export_picture(surface: *mut Widget, path: *const c_char, svg: gl::gboolean,
                                               error: *mut *mut gl::GError) -> gl::gboolean {
    let Some((x, y, w, h)) = blocks_box(surface) else {
        set_error(error, gio::G_IO_ERROR_FAILED, tr("The canvas is empty.").as_ptr());
        return 0;
    };
    let svg = svg != 0;
    // The page as drawn on screen, at its own scale (not the view's zoom)
    let paintable = gtk::gtk_widget_paintable_new(surface);
    let snapshot = gtk::gtk_snapshot_new();
    gdk::gdk_paintable_snapshot(paintable.cast(), snapshot.cast(), gtk::gtk_widget_get_width(surface) as f64,
                                gtk::gtk_widget_get_height(surface) as f64);
    let node = gtk::gtk_snapshot_free_to_node(snapshot);
    gobject::g_object_unref(paintable.cast());
    if node.is_null() {
        set_error(error, gio::G_IO_ERROR_FAILED, tr("The canvas is not shown.").as_ptr());
        return 0;
    }

    let scale = if svg { 1.0 } else { PNG_SCALE };
    let target = if svg {
        cairo_svg_surface_create(path, w as f64, h as f64)
    } else {
        cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, (w as f64 * scale) as c_int,
                                          (h as f64 * scale) as c_int)
    };
    let cr = cairo::cairo_create(target);
    cairo::cairo_scale(cr, scale, scale);
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(PAL_BG_VIEW as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
    cairo::cairo_paint(cr);
    cairo::cairo_translate(cr, -x as f64, -y as f64);
    gsk::gsk_render_node_draw(node, cr.cast());
    cairo::cairo_destroy(cr);
    gsk::gsk_render_node_unref(node);

    let mut status = cairo::cairo_surface_status(target);
    if status == cairo::STATUS_SUCCESS && !svg {
        status = cairo_surface_write_to_png(target, path);
    }
    cairo::cairo_surface_finish(target);
    if status == cairo::STATUS_SUCCESS {
        status = cairo::cairo_surface_status(target);
    }
    cairo::cairo_surface_destroy(target);
    if status != cairo::STATUS_SUCCESS {
        set_error(error, gio::G_IO_ERROR_FAILED, cairo::cairo_status_to_string(status));
        return 0;
    }
    1
}
