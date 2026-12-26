//! filler_lines: the overlay over the view's scrolled window, the "~" lines
//! below a short text when shown, none when hidden or past a long text,
//! nothing for a view not wrapped. Needs a display.

use crate::support::gui::{last, render, visible, window};
use gtk4::prelude::*;
use gtk4::Widget;
use crate::support::display::no_display;
use crate::support::Suite;
use lookin::widgets::filler_lines::{set, wrap};

pub const SUITE: Suite = Suite {
    name: "filler_lines",
    display: true,
    cases: &[("wrapping", wrapping), ("lines", lines), ("long_text", long_text), ("not_wrapped", not_wrapped)],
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

fn wrapped(text: &str) -> Wrapped {
    let view = gtk4::TextView::new();
    set_text(&view, text);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_size_request(200, 200);
    let overlay = wrap(&scroll, &view);
    let area = last(&overlay);
    let win = window(&overlay);
    Wrapped { view, overlay, area, win }
}

fn painted(area: &Widget) -> usize {
    let mut s = render(area);
    crate::support::display::painted(&mut s)
}

fn wrapping() {
    if no_display() {
        return;
    }
    let w = wrapped("a\nb\n");
    assert!(w.overlay.hexpands());
    assert!(w.overlay.vexpands());
    assert!(w.overlay.child().unwrap().is::<gtk4::ScrolledWindow>());
    assert!(w.area.is::<gtk4::DrawingArea>());
    assert!(!w.area.can_target());
    assert!(!visible(&w.area));
    w.win.destroy();
}

fn lines() {
    if no_display() {
        return;
    }
    let w = wrapped("a\nb\n");
    set(&w.view, true);
    assert!(visible(&w.area));
    let shown = painted(&w.area);
    assert!(shown > 0);
    // More text: fewer lines below it, redrawn
    set_text(&w.view, "a\nb\nc\nd\ne\nf\ng\n");
    let fewer = painted(&w.area);
    assert!(fewer > 0);
    assert!(fewer < shown);
    set(&w.view, false);
    assert!(!visible(&w.area));
    w.win.destroy();
}

fn long_text() {
    if no_display() {
        return;
    }
    let text = "line\n".repeat(100);
    let w = wrapped(&text);
    set(&w.view, true);
    assert_eq!(painted(&w.area), 0);
    w.win.destroy();
}

fn not_wrapped() {
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    set(&view, true);
}

