//! The texts shown on the screen and where they are: the UI tests click on
//! them by name (ui_probe).

#![forbid(unsafe_code)]

use gtk4::gdk;
use gtk4::prelude::*;

/// A line "x y width height text" for each label, entry and line of a text
/// shown in the windows, in pixels of the window (a menu's too)
pub fn ui_labels() -> String {
    let mut out = String::new();
    for window in gtk4::Window::list_toplevels() {
        if window.is_mapped() {
            add(&window, (0.0, 0.0), &window, &mut out);
        }
    }
    out
}

/// Where the surface of a popover is in that of its parent
fn popup_offset(widget: &gtk4::Widget) -> Option<(f64, f64)> {
    let native = widget.downcast_ref::<gtk4::Popover>()?.upcast_ref::<gtk4::Native>();
    let popup = native.surface()?.downcast::<gdk::Popup>().ok()?;
    Some((f64::from(popup.position_x()), f64::from(popup.position_y())))
}

/// The lines of a text view on the screen; at: the corner of its surface
fn add_lines(view: &gtk4::TextView, at: (f64, f64), surface: &gtk4::Widget, out: &mut String) {
    let seen = view.visible_rect();
    let (mut line, _) = view.line_at_y(seen.y());
    loop {
        let mut end = line;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let (first, last) = (view.iter_location(&line), view.iter_location(&end));
        if first.y() >= seen.y() + seen.height() {
            return;
        }
        let (x, y) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, first.x(), first.y());
        let place = gtk4::graphene::Point::new(x as f32, y as f32);
        if let Some(p) = view.compute_point(surface, &place).filter(|_| end > line) {
            out.push_str(&format!(
                "{:.0} {:.0} {} {} {}\n",
                at.0 + f64::from(p.x()),
                at.1 + f64::from(p.y()),
                last.x() - first.x(),
                first.height(),
                line.visible_text(&end)
            ));
        }
        if !line.forward_line() {
            return;
        }
    }
}

/// The texts of widget and below; surface: that of the widgets here, its
/// corner at `at`
fn add(widget: &gtk4::Widget, at: (f64, f64), surface: &gtk4::Widget, out: &mut String) {
    let text = if let Some(label) = widget.downcast_ref::<gtk4::Label>() {
        Some(label.text())
    } else {
        widget.downcast_ref::<gtk4::Text>().map(|t| t.text())
    };
    if let (Some(text), Some(bounds)) = (text.filter(|t| !t.is_empty()), widget.compute_bounds(surface)) {
        // Shadows are in the surface of a window, not in the widget's place
        let (dx, dy) = surface.native().map_or((0.0, 0.0), |n| n.surface_transform());
        out.push_str(&format!(
            "{:.0} {:.0} {:.0} {:.0} {}\n",
            at.0 + dx + f64::from(bounds.x()),
            at.1 + dy + f64::from(bounds.y()),
            bounds.width(),
            bounds.height(),
            text.replace('\n', " ")
        ));
    }
    if let Some(view) = widget.downcast_ref::<gtk4::TextView>() {
        add_lines(view, at, surface, out);
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if c.is_mapped() {
            match popup_offset(&c) {
                Some((x, y)) => add(&c, (at.0 + x, at.1 + y), &c, out),
                None => add(&c, at, surface, out),
            }
        }
        child = c.next_sibling();
    }
}
