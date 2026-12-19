//! add_button: the drawing of the "+" button (headless: colours of the box,
//! the border, the plus, the rounded corners, hovered or not) and the widget
//! (needs a display, skipped without one).

use crate::support::display::no_display;
use crate::support::Suite;
use gtk4::cairo;
use lookin::theme::palette::*;
use gtk4::prelude::*;
use lookin::widgets::add_button::{self, add_button_draw};

pub const SUITE: Suite = Suite {
    name: "add_button",
    display: true,
    cases: &[("draw", draw), ("draw_small", draw_small), ("widget", widget)],
    ..Suite::BASE
};

// widgets/add_button.rs
const ADD_BUTTON_WIDTH: i32 = 22;
const ADD_BUTTON_HEIGHT: i32 = 20;

/// The pixel at x, y of a drawing of the button filling w x h, as 0xRRGGBB
/// (0x1000000 when transparent)
fn pixel(hover: bool, w: i32, h: i32, x: i32, y: i32) -> u32 {
    let mut s = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
    {
        let cr = cairo::Context::new(&s).unwrap();
        // SAFETY: a live cairo context
        unsafe { add_button_draw(cr.to_raw_none(), 0.5, 0.5, w as f64 - 1.0, h as f64 - 1.0, hover.into()) };
    }
    s.flush();
    let stride = s.stride() as usize;
    let data = s.data().unwrap();
    let o = y as usize * stride + x as usize * 4;
    let v = u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    if v >> 24 == 0 {
        0x1000000
    } else {
        v & 0xffffff
    }
}

fn rgb(r: usize) -> (f64, f64, f64) {
    palette_rgb(r as i32)
}

fn pack(c: (f64, f64, f64)) -> u32 {
    (((c.0 * 255. + 0.5) as u32) << 16) | (((c.1 * 255. + 0.5) as u32) << 8) | ((c.2 * 255. + 0.5) as u32)
}

fn role(r: usize) -> u32 {
    pack(rgb(r))
}

/// bar mixed with 0.4 of selected
fn hover_fill() -> u32 {
    let (a, b) = (rgb(PAL_BG_BAR), rgb(PAL_BG_SELECTED));
    pack((a.0 + (b.0 - a.0) * 0.4, a.1 + (b.1 - a.1) * 0.4, a.2 + (b.2 - a.2) * 0.4))
}

fn assert_near(a: u32, b: u32) {
    for shift in (0..=24).step_by(8) {
        let d = ((a >> shift) & 0xff) as i32 - ((b >> shift) & 0xff) as i32;
        assert!(d.abs() <= 1, "pixel {a:06x}, expected {b:06x}");
    }
}

fn distance(a: u32, b: u32) -> i32 {
    (0..=16).step_by(8).map(|shift| (((a >> shift) & 0xff) as i32 - ((b >> shift) & 0xff) as i32).abs()).sum()
}

/// An antialiased pixel of a line: nearer the line's colour than the fill
fn assert_line(p: u32, line: u32, fill: u32) {
    assert!(p < 0x1000000 && distance(p, line) < distance(p, fill), "pixel {p:06x}, line {line:06x}, fill {fill:06x}");
}

fn set(r: usize, value: &str) {
    palette_set(r as i32, value.as_bytes());
}

fn draw() {
    palette_reset();
    set(PAL_BG_WINDOW, "#102030");
    set(PAL_BG_BAR, "#000000");
    set(PAL_BG_SELECTED, "#ff8000");
    set(PAL_FG_MUTED, "#00ff00");
    set(PAL_FG_BRIGHT, "#ffffff");
    set(PAL_BORDER_STRONG, "#ff0000");
    set(PAL_ACCENT, "#0000ff");
    let (w, h) = (ADD_BUTTON_WIDTH, ADD_BUTTON_HEIGHT);
    // Inside the box, away from the plus
    assert_near(pixel(false, w, h, 4, 4), role(PAL_BG_WINDOW));
    assert_near(pixel(true, w, h, 4, 4), hover_fill());
    // The plus (centre 11, 10; arms of 4 px, 1.6 wide, antialiased)
    let fill = role(PAL_BG_WINDOW);
    assert_line(pixel(false, w, h, 10, 10), role(PAL_FG_MUTED), fill);
    assert_line(pixel(true, w, h, 10, 10), role(PAL_FG_BRIGHT), hover_fill());
    assert_line(pixel(false, w, h, 13, 10), role(PAL_FG_MUTED), fill);
    assert_line(pixel(false, w, h, 10, 7), role(PAL_FG_MUTED), fill);
    assert_near(pixel(false, w, h, 16, 10), fill);
    assert_near(pixel(false, w, h, 10, 15), fill);
    // The border: on the edges, half a pixel in
    assert_near(pixel(false, w, h, w / 2, 0), role(PAL_BORDER_STRONG));
    assert_line(pixel(true, w, h, 0, h / 2), role(PAL_ACCENT), hover_fill());
    // Rounded corners: the very corner is not painted
    assert_eq!(pixel(false, w, h, 0, 0), 0x1000000);
    assert_eq!(pixel(false, w, h, w - 1, h - 1), 0x1000000);
    palette_reset();
}

/// The radius is at most half the smaller side: a tiny box is still drawn
fn draw_small() {
    palette_reset();
    set(PAL_BG_WINDOW, "#102030");
    let s = cairo::ImageSurface::create(cairo::Format::ARgb32, 3, 3).unwrap();
    let cr = cairo::Context::new(&s).unwrap();
    // SAFETY: a live cairo context
    unsafe { add_button_draw(cr.to_raw_none(), 0., 0., 3., 3., 0) };
    assert!(cr.status().is_ok());
    drop(cr);
    palette_reset();
}

fn widget() {
    if no_display() {
        return;
    }
    let b = add_button::new(Some("New Tab"));
    assert!(!b.has_frame());
    assert!(b.has_css_class("tab-add-btn"));
    assert_eq!(b.valign(), gtk4::Align::Center);
    assert_eq!(b.tooltip_text().as_deref(), Some("New Tab"));
    let area = b.child().and_downcast::<gtk4::DrawingArea>().expect("a drawing area");
    assert_eq!(area.content_width(), ADD_BUTTON_WIDTH);
    assert_eq!(area.content_height(), ADD_BUTTON_HEIGHT);
    let b = add_button::new(None);
    assert!(b.tooltip_text().is_none());
}
