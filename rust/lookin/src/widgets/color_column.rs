//! Vertical line at a column of a text view, like Vim's colorcolumn
//! (widgets/color_column.rs): drawn over the view (a non-targetable
//! drawing area in an overlay), at the left edge of that column in the
//! view's font, scrolling with the text. Colour: @editor_ruler.
//!
//! Rust API: `wrap()`, `set()`, `get()`, `hide_on_change()`; the
//! color_column_* functions are thin wrappers for the callers holding raw
//! pointers.

use crate::gtk_glue::{self, GtkWidget};
use crate::theme::palette::{self, PAL_EDITOR_RULER};
use gtk4::prelude::*;
use gtk4::{cairo, graphene, pango};
use std::cell::Cell;
use std::rc::Rc;

const KEY: &str = "lookin-color-column";
const LINE_WIDTH: f64 = 2.0;

/// The line of a view, kept on it (KEY)
struct ColorColumn {
    area: gtk4::glib::WeakRef<gtk4::DrawingArea>,
    column: Rc<Cell<i32>>,
}

/// Width of one character of the view's font, in pixels
fn char_width(view: &gtk4::TextView) -> f64 {
    let layout = view.create_pango_layout(Some("0000000000"));
    let (_, logical) = layout.extents();
    logical.width() as f64 / pango::SCALE as f64 / 10.0
}

fn draw(view: &gtk4::TextView, area: &gtk4::DrawingArea, cr: &cairo::Context, column: i32) {
    if column <= 0 || !view.is_mapped() {
        return;
    }
    // Start of the text: the first character's x, margins included
    let loc = view.iter_location(&view.buffer().start_iter());
    let bx = loc.x() + (char_width(view) * (column - 1) as f64 + 0.5) as i32;
    let (wx, _) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, bx, 0);
    // Not over the line numbers
    let left = view.gutter(gtk4::TextWindowType::Left).filter(|g| g.is_visible()).map_or(0, |g| g.width());
    if wx < left || wx > view.width() {
        return;
    }
    let Some(q) = view.compute_point(area, &graphene::Point::new(wx as f32, 0.0)) else { return };
    let (r, g, b) = palette::rgb(PAL_EDITOR_RULER);
    cr.set_source_rgb(r, g, b);
    cr.rectangle(q.x() as f64 - LINE_WIDTH / 2.0, q.y() as f64, LINE_WIDTH, view.height() as f64);
    let _ = cr.fill();
}

/// The line of view, None when not wrapped
fn of_view(view: &impl IsA<gtk4::Widget>) -> Option<Rc<ColorColumn>> {
    gtk_glue::rust_data::<_, ColorColumn>(view.upcast_ref::<gtk4::Widget>(), KEY)
}

/// The overlay to put in place of scroll (the GtkScrolledWindow holding
/// view): scroll is its child, the line is drawn over it
pub fn wrap(scroll: &impl IsA<gtk4::Widget>, view: &gtk4::TextView) -> gtk4::Overlay {
    gtk_glue::adopt();
    let column = Rc::new(Cell::new(0));
    let area = gtk4::DrawingArea::new();
    area.set_can_target(false);
    area.set_can_focus(false);
    area.set_visible(false);
    let weak_view = view.downgrade();
    let col = column.clone();
    area.set_draw_func(move |area, cr, _, _| {
        if let Some(view) = weak_view.upgrade() {
            draw(&view, area, cr, col.get());
        }
    });
    gtk_glue::set_rust_data(view, KEY, Rc::new(ColorColumn { area: area.downgrade(), column: column.clone() }));

    let overlay = gtk4::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_vexpand(true);
    overlay.set_child(Some(scroll));
    overlay.add_overlay(&area);

    // Scrolled, resized or relaid out (font, wrap, line numbers): redraw
    for adj in [view.hadjustment(), view.vadjustment()].into_iter().flatten() {
        for changed in [false, true] {
            let (a, col) = (area.downgrade(), column.clone());
            let redraw = move || {
                if let Some(a) = a.upgrade() {
                    if col.get() > 0 {
                        a.queue_draw();
                    }
                }
            };
            if changed {
                adj.connect_changed(move |_| redraw());
            } else {
                adj.connect_value_changed(move |_| redraw());
            }
        }
    }
    overlay
}

/// Column of the line (1-based), 0 hides it; ignored for a view not wrapped
pub fn set(view: &impl IsA<gtk4::Widget>, column: i32) {
    let Some(c) = of_view(view) else { return };
    gtk_glue::adopt();
    c.column.set(column.max(0));
    if let Some(area) = c.area.upgrade() {
        area.set_visible(c.column.get() > 0);
        area.queue_draw();
    }
}

/// Column of the line, 0 when hidden or not wrapped
pub fn get(view: &impl IsA<gtk4::Widget>) -> i32 {
    of_view(view).map_or(0, |c| c.column.get())
}

/// Any change of the buffer hides the line again
pub fn hide_on_change(view: &gtk4::TextView) {
    if of_view(view).is_none() {
        return;
    }
    gtk_glue::adopt();
    let weak = view.downgrade();
    view.buffer().connect_changed(move |_| {
        if let Some(view) = weak.upgrade() {
            set(&view, 0);
        }
    });
}

/// wrap() for C-shaped callers (floating overlay)
///
/// # Safety
/// `scroll` is a widget, `view` a GtkTextView.
pub unsafe extern "C" fn color_column_wrap(scroll: *mut GtkWidget, view: *mut GtkWidget) -> *mut GtkWidget {
    gtk_glue::adopt();
    let view = gtk_glue::borrow_c(view).clone().downcast::<gtk4::TextView>().expect("a GtkTextView");
    gtk_glue::to_c(wrap(&*gtk_glue::borrow_c(scroll), &view))
}

/// set() for C-shaped callers
///
/// # Safety
/// `view` is NULL or a widget.
pub unsafe extern "C" fn color_column_set(view: *mut GtkWidget, column: i32) {
    if !view.is_null() {
        set(&*gtk_glue::borrow_c(view), column);
    }
}

/// get() for C-shaped callers
///
/// # Safety
/// `view` is NULL or a widget.
pub unsafe extern "C" fn color_column_get(view: *mut GtkWidget) -> i32 {
    if view.is_null() {
        0
    } else {
        get(&*gtk_glue::borrow_c(view))
    }
}

/// hide_on_change() for C-shaped callers
///
/// # Safety
/// `view` is NULL or a widget.
pub unsafe extern "C" fn color_column_hide_on_change(view: *mut GtkWidget) {
    if view.is_null() {
        return;
    }
    if let Ok(view) = gtk_glue::borrow_c(view).clone().downcast::<gtk4::TextView>() {
        hide_on_change(&view);
    }
}
