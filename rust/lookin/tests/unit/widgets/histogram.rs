//! histogram: the chart's size, activation by click and keys (Left /
//! Right / Home / End, Enter; not with Control), the tooltip of the group,
//! the selection and its bounds, the bars drawn in their colours, the pair
//! side by side or one over the other and its handler. Needs a display:
//! skipped without one.

use crate::support::display::no_display;
use crate::support::gui::{controller, is, key, press, render, tooltip_at, window};
use crate::support::Suite;
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::theme::palette::*;
use lookin::widgets::histogram::*;
use std::cell::RefCell;
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "histogram",
    display: true,
    cases: &[("size", size), ("activate", activate), ("draw", draw), ("pair", pair)],
    ..Suite::BASE
};

/// HISTOGRAM_PAIR_MIN_WIDTH (histogram.rs)
const HISTOGRAM_PAIR_MIN_WIDTH: c_int = 280;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn on_activate(bin: u32) {
    CALLS.with(|c| c.borrow_mut().push_str(&format!("a{bin} ")));
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn bins() -> Vec<HistogramGroup> {
    let g = |label: &CStr, tip: Option<&CStr>, count, size| HistogramGroup {
        label: Some(label.into()),
        tip: tip.map(Into::into),
        count,
        size,
    };
    vec![
        g(c"1k", Some(c"small files"), 10, 100),
        g(c"1M", None, 5, 50000),
        g(c"1G", Some(c"big"), 0, 0),
        g(c"more", Some(c"the rest"), 1, 1),
    ]
}

fn set(c: &Widget, n: usize) {
    let mut b = bins();
    b.truncate(n);
    histogram_show(c, b);
}

fn size() {
    if no_display() {
        return;
    }
    let c = &histogram_chart();
    assert!(is::<gtk4::DrawingArea>(c));
    assert!(c.has_css_class("histogram"));
    let (min, nat, ..) = c.measure(gtk4::Orientation::Vertical, -1);
    assert_eq!(min, 48);
    assert_eq!(nat, 120);
    let (_, nat, ..) = c.measure(gtk4::Orientation::Horizontal, -1);
    assert_eq!(nat, 0);
    assert!(!c.is_focusable());
}

fn activate() {
    if no_display() {
        return;
    }
    CALLS.with(|c| c.borrow_mut().clear());
    let c = &histogram_chart();
    c.set_size_request(400, 120);
    let win = window(c);
    set(c, 4);
    // Laid out (the clicks need its width)
    drop(render(c));
    // No handler: keys and clicks do nothing
    assert!(!key(c, gdk::GDK_KEY_Return, 0));
    histogram_on_activate(c, on_activate);
    assert!(c.is_focusable());
    assert!(key(c, gdk::GDK_KEY_Right, 0));
    assert!(key(c, gdk::GDK_KEY_Right, 0));
    assert!(key(c, gdk::GDK_KEY_Return, 0));
    assert!(key(c, gdk::GDK_KEY_End, 0));
    assert!(key(c, gdk::GDK_KEY_Right, 0)); // stays on the last
    assert!(key(c, gdk::GDK_KEY_space, 0));
    assert!(key(c, gdk::GDK_KEY_Home, 0));
    assert!(key(c, gdk::GDK_KEY_KP_Enter, 0));
    assert!(!key(c, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert!(!key(c, gdk::GDK_KEY_a, 0));
    assert_eq!(calls(), "a2 a3 a0 ");
    // Fewer groups: the focus goes to the new last one
    assert!(key(c, gdk::GDK_KEY_End, 0));
    set(c, 2);
    assert!(key(c, gdk::GDK_KEY_Return, 0));
    assert_eq!(calls(), "a2 a3 a0 a1 ");
    set(c, 4);
    // A click on the second quarter, below the legend; none above it
    CALLS.with(|c| c.borrow_mut().clear());
    let click = &controller::<gtk4::GestureClick>(c);
    press(click, 1, 150.0, 60.0);
    press(click, 1, 150.0, 5.0);
    press(click, 1, 399.0, 60.0);
    assert_eq!(calls(), "a1 a3 ");
    // The tooltip of the group under the pointer, none without a tip
    assert!(tooltip_at(c, 10, 60));
    assert!(!tooltip_at(c, 150, 60));
    assert!(!tooltip_at(c, 10, 5));
    histogram_off_activate(c);
    assert!(!c.is_focusable());
    win.destroy();
}

/// Pixels of the render close to role's colour
fn count_colour(s: &mut gtk4::cairo::ImageSurface, role: usize) -> i32 {
    let (r, gr, b) = palette_rgb(role as c_int);
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            let o = y * stride + x * 4;
            let p = u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
            let a = (p >> 24) as i32;
            if a < 200 {
                continue;
            }
            let pr = ((p >> 16) & 0xff) as i32 * 255 / a;
            let pg = ((p >> 8) & 0xff) as i32 * 255 / a;
            let pb = (p & 0xff) as i32 * 255 / a;
            if (pr - (r * 255.0) as i32).abs() < 12
                && (pg - (gr * 255.0) as i32).abs() < 12
                && (pb - (b * 255.0) as i32).abs() < 12
            {
                n += 1;
            }
        }
    }
    n
}

fn draw() {
    if no_display() {
        return;
    }
    let c = &histogram_chart();
    c.set_size_request(200, 120);
    let win = window(c);
    let mut s = render(c);
    // No group: only the legend's swatches
    let blue = count_colour(&mut s, PAL_ICON_BLUE);
    assert!(blue > 0);
    drop(s);
    set(c, 4);
    let mut s = render(c);
    assert!(count_colour(&mut s, PAL_ICON_BLUE) > blue + 100);
    assert!(count_colour(&mut s, PAL_ICON_ORANGE) > 100);
    drop(s);
    // A group chosen: its background drawn, out of range ignored
    histogram_select(c, 1);
    let mut s = render(c);
    assert!(count_colour(&mut s, PAL_BG_SELECTED) > 100);
    drop(s);
    histogram_select(&gtk4::Label::new(None).upcast(), 0); // not a chart: ignored
    histogram_select(c, 9);
    let mut s = render(c);
    assert_eq!(count_colour(&mut s, PAL_BG_SELECTED), 0);
    drop(s);
    win.destroy();
}

/// A frame drawn, then the idles run
fn settle(w: &gtk4::Fixed) {
    drop(render(w));
    for _ in 0..10 {
        crate::support::iterate(false);
    }
}

fn pair() {
    if no_display() {
        return;
    }
    let a = &histogram_chart();
    let b = &histogram_chart();
    let pair = &histogram_pair(a, b);
    assert!(pair.has_css_class("histogram-pair"));
    let changes = std::rc::Rc::new(RefCell::new(String::new()));
    let seen = changes.clone();
    histogram_pair_on_changed(pair, move |side| seen.borrow_mut().push_str(&format!("{} ", side as c_int)));
    let fixed = &gtk4::Fixed::new();
    fixed.put(pair, 0.0, 0.0);
    pair.set_size_request(2 * HISTOGRAM_PAIR_MIN_WIDTH + 16, 120);
    let win = window(fixed);
    settle(fixed);
    let r = b.compute_bounds(pair).expect("bounds");
    assert!(r.x() > 0.0);
    assert!(r.y() == 0.0);
    // Narrow and tall: one over the other, told once the layout is over
    pair.set_size_request(300, 300);
    settle(fixed);
    let r = b.compute_bounds(pair).expect("bounds");
    assert!(r.x() == 0.0);
    assert!(r.y() > 0.0);
    assert_eq!(*changes.borrow(), "0 ");
    // Measures: one over the other when narrow, side by side when wide
    pair.set_size_request(-1, -1);
    let (min, nat, ..) = pair.measure(gtk4::Orientation::Vertical, 300);
    assert_eq!(min, 48 + 48 + 16);
    assert_eq!(nat, 120 + 120 + 16);
    let (min, nat, ..) = pair.measure(gtk4::Orientation::Vertical, 2 * HISTOGRAM_PAIR_MIN_WIDTH + 16);
    assert_eq!(min, 48);
    assert_eq!(nat, 120);
    assert_eq!(pair.request_mode(), gtk4::SizeRequestMode::HeightForWidth);
    win.destroy();
}
