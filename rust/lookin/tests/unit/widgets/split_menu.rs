//! split_menu: the bar of a split handle (shown on the pointer, its
//! buttons, tooltips and place), a share chosen, a side collapsed then
//! expanded back to the share it had, the collapsed mark of a handle, the
//! double click's reset (the default width, the fit, a half), the hide
//! timer, and the hooks saying no. The pointer is the handle's motion
//! controller called as GTK would. Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{child, children, click, controllers, emit, tooltip, visible, window};
use crate::support::Suite;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::widgets::split_menu::*;
use lookin::widgets::split_ratio::Shares;
use lookin::widgets::split_ratio::Sides;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "split_menu",
    display: true,
    cases: &[("bar", bar), ("shares", shares), ("collapse", collapse), ("reset", reset), ("hide_timer", hide_timer)],
    ..Suite::BASE
};

/// What the hooks answer, changed by the cases
struct Hooks {
    sides: Cell<Option<Sides>>,
    shares: Cell<Shares>,
    def: Cell<i32>,
    fit: Cell<i32>,
    calls: RefCell<String>,
}

struct World {
    h: Rc<Hooks>,
    menu: SplitMenu,
    win: gtk4::Window,
    overlay: gtk4::Overlay,
    paned: gtk4::Paned,
}

fn world(sides: Sides, def: i32, fit: i32) -> World {
    let h = Rc::new(Hooks {
        sides: Cell::new(Some(sides)),
        shares: Cell::new(Shares::Even),
        def: Cell::new(def),
        fit: Cell::new(fit),
        calls: RefCell::new(String::new()),
    });
    let (h1, h2, h3, h4, h5) = (h.clone(), h.clone(), h.clone(), h.clone(), h.clone());
    let hooks = SplitMenuHooks {
        sides: Some(Box::new(move |_| h1.sides.get())),
        apply: Some(Box::new(move |paned, pos| {
            h2.calls.borrow_mut().push_str(&format!("apply {pos};"));
            paned.set_position(pos);
        })),
        shares: Some(Box::new(move |_| h3.shares.get())),
        default_pos: Some(Box::new(move |_| Some(h4.def.get()).filter(|&p| p >= 0))),
        fit: Some(Box::new(move |_| Some(h5.fit.get()).filter(|&p| p >= 0))),
    };
    let menu = SplitMenu::new(hooks);
    let overlay = gtk4::Overlay::new();
    let paned = gtk4::Paned::new(gtk4::Orientation::Horizontal);
    paned.set_start_child(Some(&gtk4::Box::new(gtk4::Orientation::Vertical, 0)));
    paned.set_end_child(Some(&gtk4::Box::new(gtk4::Orientation::Vertical, 0)));
    paned.set_size_request(600, 300);
    overlay.set_child(Some(&paned));
    menu.set_overlay(&overlay);
    menu.attach(paned.upcast_ref());
    let win = window(&overlay);
    paned.set_position(200); // not a half: an expand to it is the share kept
    spin(50);
    World { h, menu, win, overlay, paned }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(20);
    drop(w);
}

fn handle_of(paned: &gtk4::Paned) -> Widget {
    children(paned).into_iter().find(|c| c.css_name() == "separator").expect("the handle")
}

fn bar_of(w: &World) -> Widget {
    children(&w.overlay).into_iter().find(|c| c.widget_name() == "split-menu").expect("the bar")
}

/// Button k of the bar: 0 collapse start, 1 default, 2 fit, 3-5 shares, 6 collapse end
fn button(w: &World, k: usize) -> Widget {
    child(bar_of(w), k)
}

/// The motion controller of the handle sends signal (enter, leave)
fn pointer(w: &World, signal: &str) {
    for c in controllers::<gtk4::EventControllerMotion>(handle_of(&w.paned)) {
        if signal == "leave" {
            emit(&c, "leave");
        } else {
            c.emit_by_name::<()>(signal, &[&1.0f64, &1.0f64]);
        }
    }
}

fn position(w: &World) -> i32 {
    w.paned.position()
}

fn max_position(w: &World) -> i32 {
    w.paned.max_position()
}

fn collapsed(w: &Widget) -> bool {
    w.has_css_class("collapsed")
}

fn bar() {
    if no_display() {
        return;
    }
    let w = world(Sides::START | Sides::END, 120, -1);
    let bar = &bar_of(&w);
    assert!(!visible(bar));
    pointer(&w, "enter");
    assert!(visible(bar));
    // Along a vertical handle: a vertical bar, beside the line
    assert_eq!(bar.downcast_ref::<gtk4::Box>().unwrap().orientation(), gtk4::Orientation::Vertical);
    assert!(bar.margin_start() >= 200);
    assert!(bar.margin_top() > 0);
    assert!(visible(button(&w, 0)));
    assert!(visible(button(&w, 1))); // a default width
    assert!(!visible(button(&w, 2))); // no fit
    assert!(visible(button(&w, 6)));
    assert_eq!(tooltip(button(&w, 0)).as_deref(), Some("Collapse the Left Side"));
    assert_eq!(tooltip(button(&w, 3)).as_deref(), Some("Left Side a Third, Right Side Two Thirds"));
    // The double click gives the default width, not a half
    assert_eq!(tooltip(button(&w, 4)).as_deref(), Some("Split in Half"));
    assert_eq!(tooltip(button(&w, 1)).as_deref(), Some("Default Width (Double-Click the Border)"));
    w.menu.hide();
    assert!(!visible(bar));

    // Side shares: a fifth, then a half
    w.h.shares.set(Shares::Side);
    pointer(&w, "enter");
    assert_eq!(tooltip(button(&w, 3)).as_deref(), Some("Left Side a Fifth, Right Side Four Fifths"));
    assert_eq!(tooltip(button(&w, 4)).as_deref(), Some("Split in Half"));
    assert!(!visible(button(&w, 5)));
    w.menu.hide();

    // No bar where the hook says so
    w.h.sides.set(None);
    pointer(&w, "enter");
    assert!(!visible(bar));
    world_free(w);
}

fn shares() {
    if no_display() {
        return;
    }
    let w = world(Sides::START | Sides::END, -1, -1);
    let max = max_position(&w);
    pointer(&w, "enter");
    click(button(&w, 3));
    assert!(!visible(bar_of(&w))); // hidden after a click
    assert!((position(&w) - max / 3).abs() <= 1);
    pointer(&w, "enter");
    click(button(&w, 5));
    assert!((position(&w) - max * 2 / 3).abs() <= 1);
    world_free(w);
}

fn collapse() {
    if no_display() {
        return;
    }
    let w = world(Sides::START | Sides::END, -1, -1);
    let before = position(&w);
    pointer(&w, "enter");
    click(button(&w, 0));
    assert_eq!(position(&w), 0);
    spin(20);
    let handle = &handle_of(&w.paned);
    assert!(collapsed(handle));
    assert_eq!(tooltip(handle).as_deref(), Some("Left Side Collapsed: Click to Expand"));
    // The same button expands back to the share before
    pointer(&w, "enter");
    assert_eq!(tooltip(button(&w, 0)).as_deref(), Some("Expand the Left Side"));
    click(button(&w, 0));
    assert!((position(&w) - before).abs() <= 1);
    assert!(!collapsed(handle));
    assert!(tooltip(handle).is_none());
    // The end side: collapsed at the far edge
    pointer(&w, "enter");
    click(button(&w, 6));
    assert_eq!(position(&w), max_position(&w));
    assert_eq!(tooltip(handle).as_deref(), Some("Right Side Collapsed: Click to Expand"));
    // From one collapsed side to the other: the share kept is still the
    // one before the first collapse
    pointer(&w, "enter");
    click(button(&w, 6)); // expand the end side
    assert!((position(&w) - before).abs() <= 1);
    pointer(&w, "enter");
    click(button(&w, 0)); // collapse the start
    pointer(&w, "enter");
    click(button(&w, 6)); // then the end, from there
    assert_eq!(position(&w), max_position(&w));
    pointer(&w, "enter");
    click(button(&w, 6));
    assert!((position(&w) - before).abs() <= 1);
    // A hidden side: no border, no mark
    w.paned.start_child().unwrap().set_visible(false);
    assert!(!collapsed(handle));
    world_free(w);
}

fn reset() {
    if no_display() {
        return;
    }
    let w = world(Sides::empty(), 120, 200);
    w.menu.reset(w.paned.upcast_ref());
    assert_eq!(position(&w), 120); // the default width first
    w.h.def.set(-1);
    w.menu.reset(w.paned.upcast_ref());
    assert_eq!(position(&w), 200); // then the fit
    w.h.fit.set(-1);
    w.menu.reset(w.paned.upcast_ref());
    assert!((position(&w) - max_position(&w) / 2).abs() <= 1); // then a half
                                                               // An end side that may not shrink: a half of the room with it
    let end = w.paned.end_child().unwrap();
    end.set_size_request(100, -1);
    w.paned.set_shrink_end_child(false);
    spin(50);
    w.menu.reset(w.paned.upcast_ref());
    assert!((position(&w) - (max_position(&w) + 100) / 2).abs() <= 1);
    // Not on a paned, nor where the hook says no
    w.h.calls.borrow_mut().clear();
    w.menu.reset(w.overlay.upcast_ref());
    w.h.sides.set(None);
    w.menu.reset(w.paned.upcast_ref());
    assert_eq!(*w.h.calls.borrow(), "");
    world_free(w);
}

fn hide_timer() {
    if no_display() {
        return;
    }
    let w = world(Sides::START, -1, -1);
    pointer(&w, "enter");
    let bar = &bar_of(&w);
    assert!(visible(bar));
    assert!(!visible(button(&w, 6))); // the end side may not collapse
    pointer(&w, "leave");
    spin(500);
    assert!(visible(bar)); // a second first
    pointer(&w, "enter"); // back: the timer dropped
    pointer(&w, "leave");
    spin(700);
    assert!(visible(bar));
    spin(500);
    assert!(!visible(bar));
    world_free(w);
}
