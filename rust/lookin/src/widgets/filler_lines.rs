//! Vim's "~" filler lines below the end of a text view's buffer
//! (src/widgets/filler_lines.h): drawn over the view (a non-targetable
//! drawing area in an overlay), in the view's font, in its first column,
//! scrolling with the text; colour @accent_fg (Vim's NonText).

use crate::gtk_glue::{self, GtkWidget};
use crate::theme::palette::{self, PAL_ACCENT_FG};
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use gtk4::{cairo, graphene};
use std::ffi::c_void;

/// The view's data: its drawing area (not held: it goes with the overlay)
const KEY: &std::ffi::CStr = c"lookin-filler-lines";

struct FillerLines {
    area: gtk4::glib::WeakRef<gtk4::DrawingArea>,
}

unsafe extern "C" fn free_lines(p: *mut c_void) {
    drop(Box::from_raw(p as *mut FillerLines));
}

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

fn draw(view: &gtk4::TextView, area: &gtk4::DrawingArea, cr: &cairo::Context, height: i32) {
    if !view.is_mapped() {
        return;
    }
    let buffer = view.buffer();
    // The screen line after the last one of the buffer, and its height
    let last = view.iter_location(&buffer.end_iter());
    if last.height() <= 0 {
        return;
    }
    let (_, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, 0, last.y() + last.height());
    // In the first column of the view, over the gutter, as Vim draws them
    // whatever the number column or the horizontal scroll
    let Some(q) = view.compute_point(area, &graphene::Point::new(0.0, wy as f32)) else { return };
    // Not under the view's bottom edge (a horizontal scrollbar)
    let mut max_y = height as f64;
    if let Some(qb) = view.compute_point(area, &graphene::Point::new(0.0, view.height() as f32)) {
        max_y = max_y.min(qb.y() as f64);
    }
    let layout = view.create_pango_layout(Some("~"));
    let (r, g, b) = palette::rgb(PAL_ACCENT_FG);
    cr.set_source_rgb(r, g, b);
    let step = last.height() as f64;
    let mut y = q.y() as f64;
    while y + step <= max_y {
        if y >= 0.0 {
            cr.move_to(q.x() as f64, y);
            // SAFETY: a live context and layout
            unsafe { pango_cairo_show_layout(cr.to_raw_none().cast(), ToGlibPtr::<*mut gtk4::pango::ffi::PangoLayout>::to_glib_none(&layout).0.cast()) };
        }
        y += step;
    }
}

/// Scrolled, resized, edited or relaid out: redraw
fn queue_redraw(area: &gtk4::glib::WeakRef<gtk4::DrawingArea>) {
    if let Some(area) = area.upgrade() {
        if area.is_visible() {
            area.queue_draw();
        }
    }
}

/// The overlay to put in place of child (the widget showing view): child is
/// its child, the lines are drawn over it. Hidden until filler_lines_set().
///
/// # Safety
/// `child` is a widget, `view` a GtkTextView.
#[no_mangle]
pub unsafe extern "C" fn filler_lines_wrap(child: *mut GtkWidget, view: *mut GtkWidget) -> *mut GtkWidget {
    gtk_glue::adopt();
    let view = gtk_glue::borrow_c(view).clone().downcast::<gtk4::TextView>().expect("a GtkTextView");
    let child = gtk_glue::borrow_c(child).clone();
    let area = gtk4::DrawingArea::new();
    area.set_can_target(false);
    area.set_can_focus(false);
    area.set_visible(false);
    let weak_view = view.downgrade();
    area.set_draw_func(move |area, cr, _, height| {
        if let Some(view) = weak_view.upgrade() {
            draw(&view, area, cr, height);
        }
    });
    let lines = Box::into_raw(Box::new(FillerLines { area: area.downgrade() }));
    gtk_glue::set_data_full(&view, KEY, lines.cast(), Some(free_lines));

    let overlay = gtk4::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_vexpand(true);
    overlay.set_child(Some(&child));
    overlay.add_overlay(&area);

    if let Some(adj) = view.vadjustment() {
        let a = area.downgrade();
        adj.connect_value_changed(move |_| queue_redraw(&a));
        let a = area.downgrade();
        adj.connect_changed(move |_| queue_redraw(&a));
    }
    // A short text does not change the adjustments when lines come and go
    let a = area.downgrade();
    view.buffer().connect_changed(move |_| queue_redraw(&a));
    gtk_glue::to_c(overlay)
}

/// Show or hide the lines; ignored for a view not wrapped
///
/// # Safety
/// `view` is NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn filler_lines_set(view: *mut GtkWidget, shown: i32) {
    if view.is_null() {
        return;
    }
    gtk_glue::adopt();
    let lines = gtk_glue::get_data_ptr(&*gtk_glue::borrow_c(view), KEY) as *const FillerLines;
    let Some(area) = lines.as_ref().and_then(|l| l.area.upgrade()) else { return };
    area.set_visible(shown != 0);
    area.queue_draw();
}
