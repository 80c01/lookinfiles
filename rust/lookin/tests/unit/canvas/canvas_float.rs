//! canvas_float: the bar hidden until shown, placed above its block at its
//! left, below it when there is no room above, moved right of an obstacle
//! in the way, following the block as it moves, hidden when the block goes;
//! its buttons (class, no focus, translated tooltip, the callback) and
//! separators.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{click, has_class, last, to, tooltip, visible, window};
use crate::support::{setenv, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::{Align, Fixed, Label, Orientation, Overlay, Separator, Window};
use lookin::canvas::canvas_float::*;
use std::cell::Cell;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "canvas_float",
    display: true,
    cases: &[("new", new), ("button", button), ("place", place), ("hide", hide)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CLICKED: Cell<isize> = const { Cell::new(0) };
}

/// The bar at (start, top): waited for up to 3 s (a loaded machine lays
/// the window out late)
#[track_caller]
fn assert_at(b: &gtk4::Box, start: i32, top: i32) {
    wait_for(Duration::from_secs(3), || (b.margin_start(), b.margin_top()) == (start, top));
    assert_eq!((b.margin_start(), b.margin_top()), (start, top));
}

fn on_click(data: isize) {
    CLICKED.set(CLICKED.get() + data);
}

struct Fixture {
    win: Window,
    page: Fixed,
    block: gtk4::Box,
    obstacle: gtk4::Box,
    bar: gtk4::Box,
    f: CanvasFloat,
}

/// A box of a size
fn sized(orientation: Orientation, spacing: i32, w: i32, h: i32) -> gtk4::Box {
    let bx = gtk4::Box::new(orientation, spacing);
    bx.set_size_request(w, h);
    bx
}

impl Fixture {
    fn setup() -> Fixture {
        let overlay = Overlay::new();
        overlay.set_size_request(600, 400);
        let page = Fixed::new();
        overlay.set_child(Some(&page));
        let block = sized(Orientation::Vertical, 0, 120, 60);
        page.put(&block, 100.0, 200.0);
        let obstacle = sized(Orientation::Horizontal, 0, 150, 40);
        obstacle.set_halign(Align::Start);
        obstacle.set_valign(Align::Start);
        obstacle.set_visible(false);
        overlay.add_overlay(&obstacle);
        let bar = sized(Orientation::Horizontal, 1, 100, 30);
        let f = CanvasFloat::new(&bar);
        overlay.add_overlay(&bar);
        let win = window(&overlay);
        spin(100);
        Fixture { win, page, block, obstacle, bar, f }
    }

    fn show(&self) {
        self.f.show_for(Some(self.block.upcast_ref()));
    }

    fn move_block(&self, x: f64, y: f64) {
        self.page.move_(&self.block, x, y);
    }

    fn teardown(self) {
        self.f.show_for(None);
        self.win.destroy();
        spin(30);
    }
}

fn new() {
    if no_display() {
        return;
    }
    let b = gtk4::Box::new(Orientation::Horizontal, 0);
    let _f = CanvasFloat::new(&b);
    assert!(has_class(&b, "canvas-float-bar"));
    assert!(!visible(&b));
    assert_eq!(b.halign(), Align::Start);
    assert_eq!(b.valign(), Align::Start);
}

fn button() {
    if no_display() {
        return;
    }
    setenv("LANGUAGE", "C");
    let bar = gtk4::Box::new(Orientation::Horizontal, 0);
    let child = Label::new(Some("x"));
    let b = canvas_float_button(&child, c"Delete Row", |_| on_click(3));
    bar.append(&b);
    canvas_float_add_separator(&bar);
    assert!(b.child().as_ref() == Some(child.upcast_ref()));
    assert!(has_class(&b, "canvas-fmt"));
    assert!(!b.is_focusable());
    assert!(!b.gets_focus_on_click());
    assert_eq!(tooltip(&b).as_deref(), Some("Delete Row"));
    let sep: Separator = to(last(&bar));
    assert!(has_class(&sep, "canvas-fmt-sep"));
    assert_eq!(sep.orientation(), Orientation::Vertical);
    CLICKED.set(0);
    click(&b);
    assert_eq!(CLICKED.get(), 3);
}

fn place() {
    if no_display() {
        return;
    }
    let x = Fixture::setup();
    x.show();
    spin(100);
    assert!(visible(&x.bar));
    // Above the block (200 - 30 - 6), at its left
    assert_at(&x.bar, 100, 164);
    // It follows the block
    x.move_block(300.0, 250.0);
    spin(150);
    assert_at(&x.bar, 300, 214);
    // No room above: below the block (10 + 60 + 6)
    x.move_block(2.0, 10.0);
    spin(150);
    assert_at(&x.bar, 8, 76);
    // An obstacle too wide to pass on its right there: below it (70 + 40 + 6)
    x.obstacle.set_size_request(560, 40);
    x.obstacle.set_margin_top(70);
    x.obstacle.set_visible(true);
    spin(150);
    assert_at(&x.bar, 8, 116);
    x.obstacle.set_visible(false);
    x.obstacle.set_size_request(150, 40);
    // An obstacle in the way above: moved right of it
    x.move_block(20.0, 100.0);
    x.obstacle.set_margin_top(50);
    x.obstacle.set_visible(true);
    spin(150);
    assert_at(&x.bar, 156, 64);
    // The block goes: the bar hides
    x.page.remove(&x.block);
    spin(150);
    assert!(!visible(&x.bar));
    x.teardown();
}

fn hide() {
    if no_display() {
        return;
    }
    let x = Fixture::setup();
    x.show();
    spin(50);
    x.f.show_for(None);
    assert!(!visible(&x.bar));
    let m = x.bar.margin_top();
    x.move_block(300.0, 300.0);
    spin(100);
    assert_eq!(x.bar.margin_top(), m);
    x.teardown();
}
