//! The "+" add button drawn with the palette (src/widgets/add_button.h): a
//! rounded box (window background, strong border; on hover a selected tint
//! and an accent border) around a plus sign.

use crate::gtk_glue::{self, GtkWidget};
use crate::theme::palette::{self, PAL_ACCENT, PAL_BG_BAR, PAL_BG_SELECTED, PAL_BG_WINDOW, PAL_BORDER_STRONG, PAL_FG_BRIGHT, PAL_FG_MUTED};
use gtk4::cairo;
use gtk4::prelude::*;
use std::f64::consts::PI;
use std::ffi::{c_char, CStr};

/// ADD_BUTTON_WIDTH, ADD_BUTTON_HEIGHT
const WIDTH: i32 = 22;
const HEIGHT: i32 = 20;

/// Palette colour a, mixed with t of colour b
fn set_source_mix(cr: &cairo::Context, a: usize, b: usize, t: f64) {
    let (ar, ag, ab) = palette::rgb(a);
    let (br, bg, bb) = palette::rgb(b);
    cr.set_source_rgb(ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t);
}

/// The button in the box x, y, w, h (cairo errors are kept in the context,
/// as in C)
pub fn draw(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, hover: bool) {
    let r = 3.0f64.min(w.min(h) * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
    if hover {
        set_source_mix(cr, PAL_BG_BAR, PAL_BG_SELECTED, 0.4);
    } else {
        set_source_mix(cr, PAL_BG_WINDOW, PAL_BG_WINDOW, 0.0);
    }
    let _ = cr.fill_preserve();
    let border = if hover { PAL_ACCENT } else { PAL_BORDER_STRONG };
    set_source_mix(cr, border, border, 0.0);
    cr.set_line_width(if hover { 1.3 } else { 1.0 });
    let _ = cr.stroke();

    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let arm = 4.0;
    let fg = if hover { PAL_FG_BRIGHT } else { PAL_FG_MUTED };
    set_source_mix(cr, fg, fg, 0.0);
    cr.set_line_width(1.6);
    cr.move_to(cx - arm, cy);
    cr.line_to(cx + arm, cy);
    cr.move_to(cx, cy - arm);
    cr.line_to(cx, cy + arm);
    let _ = cr.stroke();
}

/// Draw the button in the box x, y, w, h
///
/// # Safety
/// `cr` is a live cairo context.
#[no_mangle]
pub unsafe extern "C" fn add_button_draw(cr: *mut cairo::ffi::cairo_t, x: f64, y: f64, w: f64, h: f64, hover: i32) {
    draw(&cairo::Context::from_raw_none(cr), x, y, w, h, hover != 0);
}

/// A frameless button showing it, lit while the pointer is over it
pub fn new(tooltip: Option<&str>) -> gtk4::Button {
    let button = gtk4::Button::new();
    button.set_has_frame(false);
    button.add_css_class("tab-add-btn");
    button.set_valign(gtk4::Align::Center);
    if tooltip.is_some() {
        button.set_tooltip_text(tooltip);
    }
    let area = gtk4::DrawingArea::new();
    area.set_content_width(WIDTH);
    area.set_content_height(HEIGHT);
    let weak = button.downgrade();
    area.set_draw_func(move |_, cr, width, height| {
        let hover = weak.upgrade().is_some_and(|b| b.state_flags().contains(gtk4::StateFlags::PRELIGHT));
        // Inside the area: half a pixel in, so the border is not cut
        draw(cr, 0.5, 0.5, width as f64 - 1.0, height as f64 - 1.0, hover);
    });
    button.set_child(Some(&area));
    button.connect_state_flags_changed(move |_, _| area.queue_draw());
    button
}

/// A frameless GtkButton showing it (ADD_BUTTON_WIDTH x ADD_BUTTON_HEIGHT),
/// lit while the pointer is over it; CSS class tab-add-btn
///
/// # Safety
/// `tooltip` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn add_button_new(tooltip: *const c_char) -> *mut GtkWidget {
    gtk_glue::adopt();
    let tooltip = if tooltip.is_null() { None } else { Some(CStr::from_ptr(tooltip).to_string_lossy()) };
    gtk_glue::to_c(new(tooltip.as_deref()))
}
