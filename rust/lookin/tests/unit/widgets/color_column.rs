//! color_column: the overlay over the scrolled window, the column set, read
//! and cleared, the line drawn at the column (further right for a larger
//! column), none at 0 or past the view, hidden on a buffer change when
//! asked, nothing for a view not wrapped. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{last, render, visible, window};
use crate::support::Suite;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::widgets::color_column::{get, hide_on_change, set, wrap};

pub const SUITE: Suite = Suite {
    name: "color_column",
    display: true,
    cases: &[
        ("wrapping", wrapping),
        ("column", column),
        ("hidden_by_change", hidden_by_change),
        ("not_wrapped", not_wrapped),
    ],
    ..Suite::BASE
};

struct Wrapped {
    view: gtk4::TextView,
    overlay: gtk4::Overlay,
    area: Widget,
    win: gtk4::Window,
}

fn set_text(view: &gtk4::TextView, text: &str) {
    view.buffer().set_text(text);
}

fn wrapped() -> Wrapped {
    let view = gtk4::TextView::new();
    view.set_monospace(true);
    set_text(&view, "int main(void) {\n}\n");
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_size_request(300, 120);
    let overlay = wrap(&scroll, &view);
    let area = last(&overlay);
    let win = window(&overlay);
    Wrapped { view, overlay, area, win }
}

/// The x of the line drawn (its first painted column), -1 if none
fn line_x(area: &Widget) -> i32 {
    let mut s = render(area);
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    let y = h / 2;
    (0..w)
        .find(|x| {
            let o = y * stride + x * 4;
            u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) >> 24 != 0
        })
        .map_or(-1, |x| x as i32)
}

fn wrapping() {
    if no_display() {
        return;
    }
    let w = wrapped();
    assert!(w.overlay.hexpands());
    assert!(w.overlay.vexpands());
    assert!(w.overlay.child().unwrap().is::<gtk4::ScrolledWindow>());
    assert!(w.area.is::<gtk4::DrawingArea>());
    assert!(!w.area.can_target());
    assert!(!visible(&w.area));
    assert_eq!(get(&w.view), 0);
    w.win.destroy();
}

fn column() {
    if no_display() {
        return;
    }
    let w = wrapped();
    set(&w.view, 5);
    assert_eq!(get(&w.view), 5);
    assert!(visible(&w.area));
    let x5 = line_x(&w.area);
    assert!(x5 > 0);
    set(&w.view, 11);
    let x11 = line_x(&w.area);
    assert!(x11 > x5);
    // Six characters further (in the font of the view's layout)
    let layout = w.view.create_pango_layout(Some("0000000000"));
    let ten = layout.pixel_size().0;
    assert!((x11 - x5 - ten * 6 / 10).abs() <= 1);
    // Past the view: not drawn
    set(&w.view, 500);
    assert_eq!(line_x(&w.area), -1);
    set(&w.view, -3);
    assert_eq!(get(&w.view), 0);
    assert!(!visible(&w.area));
    w.win.destroy();
}

fn hidden_by_change() {
    if no_display() {
        return;
    }
    let w = wrapped();
    set(&w.view, 8);
    hide_on_change(&w.view);
    assert_eq!(get(&w.view), 8);
    set_text(&w.view, "other text");
    assert_eq!(get(&w.view), 0);
    assert!(!visible(&w.area));
    w.win.destroy();
}

fn not_wrapped() {
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    set(&view, 40);
    assert_eq!(get(&view), 0);
    hide_on_change(&view);
    set_text(&view, "x");
}
