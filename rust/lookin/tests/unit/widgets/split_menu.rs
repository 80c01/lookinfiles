//! split_menu: the bar of a split handle (shown on the pointer, its
//! buttons, tooltips and place), a share chosen, a side collapsed then
//! expanded back to the share it had, the collapsed mark of a handle, the
//! double click's reset (the default width, the fit, a half), the hide
//! timer, and the hooks saying no. The pointer is the handle's motion
//! controller called as GTK would. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gio::ffi as gio;
use lookin::widgets::split_menu::*;
use lookin::widgets::split_ratio::{SHARES_EVEN, SHARES_SIDE, SIDE_END, SIDE_START};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "split_menu",
    display: true,
    cases: &[("bar", bar), ("shares", shares), ("collapse", collapse), ("reset", reset), ("hide_timer", hide_timer)],
    ..Suite::BASE
};

/// What the hooks answer, changed by the cases
struct Hooks {
    sides: Cell<c_int>,
    shares: Cell<c_int>,
    def: Cell<c_int>,
    fit: Cell<c_int>,
    calls: RefCell<String>,
}

struct World {
    h: Rc<Hooks>,
    menu: SplitMenu,
    win: *mut GtkWidget,
    overlay: *mut GtkWidget,
    paned: *mut GtkWidget,
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn world(sides: c_int, def: c_int, fit: c_int) -> Box<World> {
    let h = Rc::new(Hooks {
        sides: Cell::new(sides),
        shares: Cell::new(SHARES_EVEN),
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
        default_pos: Some(Box::new(move |_| h4.def.get())),
        fit: Some(Box::new(move |_| h5.fit.get())),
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
    let overlay_ptr: *mut GtkWidget = overlay.upcast_ref::<gtk4::Widget>().as_ptr();
    // SAFETY: a live widget, put in a new window
    let win = unsafe { display::window(overlay_ptr) };
    paned.set_position(200); // not a half: an expand to it is the share kept
    let w = Box::new(World { h, menu, win, overlay: overlay_ptr, paned: paned.upcast_ref::<gtk4::Widget>().as_ptr() });
    spin(50);
    w
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(20);
    drop(w);
}

fn handle_of(paned: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(paned);
        while !c.is_null() {
            if borrowed(g::gtk_widget_get_css_name(c)) == Some("separator") {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn bar_of(w: &World) -> *mut GtkWidget {
    // SAFETY: the children of the world's overlay
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w.overlay);
        while !c.is_null() {
            if borrowed(g::gtk_widget_get_name(c)) == Some("split-menu") {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// Button k of the bar: 0 collapse start, 1 default, 2 fit, 3-5 shares, 6 collapse end
fn button(w: &World, k: i32) -> *mut GtkWidget {
    // SAFETY: the children of the bar
    unsafe {
        let mut b = g::gtk_widget_get_first_child(bar_of(w));
        let mut i = 0;
        while i < k && !b.is_null() {
            b = g::gtk_widget_get_next_sibling(b);
            i += 1;
        }
        b
    }
}

/// The motion controller of the handle sends signal (enter, leave)
fn pointer(w: &World, signal: &std::ffi::CStr) {
    // SAFETY: the handle's controllers; enter takes (gdouble, gdouble),
    // leave nothing
    unsafe {
        let ctrls = g::gtk_widget_observe_controllers(handle_of(w.paned));
        for i in 0..gio::g_list_model_get_n_items(ctrls) {
            let c = gio::g_list_model_get_item(ctrls, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_motion_get_type()) != 0 {
                if signal == c"leave" {
                    gobject::g_signal_emit_by_name(c.cast(), c"leave".as_ptr());
                } else {
                    gobject::g_signal_emit_by_name(c.cast(), signal.as_ptr(), 1.0f64, 1.0f64);
                }
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctrls.cast());
    }
}

fn position(w: &World) -> c_int {
    // SAFETY: the world's paned
    unsafe { g::gtk_paned_get_position(w.paned.cast()) }
}

fn max_position(w: &World) -> c_int {
    let mut max: c_int = 0;
    // SAFETY: the world's paned, an int property
    unsafe { gobject::g_object_get(w.paned.cast(), c"max-position".as_ptr(), &mut max as *mut c_int, std::ptr::null::<c_char>()) };
    max
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn tooltip(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }
}

fn click(b: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

fn collapsed(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c"collapsed".as_ptr()) != 0 }
}

fn bar() {
    if no_display() {
        return;
    }
    let w = world(SIDE_START | SIDE_END, 120, -1);
    let bar = bar_of(&w);
    assert!(!bar.is_null());
    assert!(!visible(bar));
    pointer(&w, c"enter");
    assert!(visible(bar));
    // SAFETY: the bar
    unsafe {
        // Along a vertical handle: a vertical bar, beside the line
        assert_eq!(g::gtk_orientable_get_orientation(bar.cast()), g::GTK_ORIENTATION_VERTICAL);
        assert!(g::gtk_widget_get_margin_start(bar) >= 200);
        assert!(g::gtk_widget_get_margin_top(bar) > 0);
    }
    assert!(visible(button(&w, 0)));
    assert!(visible(button(&w, 1))); // a default width
    assert!(!visible(button(&w, 2))); // no fit
    assert!(visible(button(&w, 6)));
    assert_eq!(tooltip(button(&w, 0)), Some("Collapse the Left Side"));
    assert_eq!(tooltip(button(&w, 3)), Some("Left Side a Third, Right Side Two Thirds"));
    // The double click gives the default width, not a half
    assert_eq!(tooltip(button(&w, 4)), Some("Split in Half"));
    assert_eq!(tooltip(button(&w, 1)), Some("Default Width (Double-Click the Border)"));
    w.menu.hide();
    assert!(!visible(bar));

    // Side shares: a fifth, then a half
    w.h.shares.set(SHARES_SIDE);
    pointer(&w, c"enter");
    assert_eq!(tooltip(button(&w, 3)), Some("Left Side a Fifth, Right Side Four Fifths"));
    assert_eq!(tooltip(button(&w, 4)), Some("Split in Half"));
    assert!(!visible(button(&w, 5)));
    w.menu.hide();

    // No bar where the hook says so
    w.h.sides.set(-1);
    pointer(&w, c"enter");
    assert!(!visible(bar));
    world_free(w);
}

fn shares() {
    if no_display() {
        return;
    }
    let w = world(SIDE_START | SIDE_END, -1, -1);
    let max = max_position(&w);
    pointer(&w, c"enter");
    click(button(&w, 3));
    assert!(!visible(bar_of(&w))); // hidden after a click
    assert!((position(&w) - max / 3).abs() <= 1);
    pointer(&w, c"enter");
    click(button(&w, 5));
    assert!((position(&w) - max * 2 / 3).abs() <= 1);
    world_free(w);
}

fn collapse() {
    if no_display() {
        return;
    }
    let w = world(SIDE_START | SIDE_END, -1, -1);
    let before = position(&w);
    pointer(&w, c"enter");
    click(button(&w, 0));
    assert_eq!(position(&w), 0);
    spin(20);
    let handle = handle_of(w.paned);
    assert!(collapsed(handle));
    assert_eq!(tooltip(handle), Some("Left Side Collapsed: Click to Expand"));
    // The same button expands back to the share before
    pointer(&w, c"enter");
    assert_eq!(tooltip(button(&w, 0)), Some("Expand the Left Side"));
    click(button(&w, 0));
    assert!((position(&w) - before).abs() <= 1);
    assert!(!collapsed(handle));
    assert!(tooltip(handle).is_none());
    // The end side: collapsed at the far edge
    pointer(&w, c"enter");
    click(button(&w, 6));
    assert_eq!(position(&w), max_position(&w));
    assert_eq!(tooltip(handle), Some("Right Side Collapsed: Click to Expand"));
    // From one collapsed side to the other: the share kept is still the
    // one before the first collapse
    pointer(&w, c"enter");
    click(button(&w, 6)); // expand the end side
    assert!((position(&w) - before).abs() <= 1);
    pointer(&w, c"enter");
    click(button(&w, 0)); // collapse the start
    pointer(&w, c"enter");
    click(button(&w, 6)); // then the end, from there
    assert_eq!(position(&w), max_position(&w));
    pointer(&w, c"enter");
    click(button(&w, 6));
    assert!((position(&w) - before).abs() <= 1);
    // A hidden side: no border, no mark
    // SAFETY: the world's paned
    unsafe { g::gtk_widget_set_visible(g::gtk_paned_get_start_child(w.paned.cast()), 0) };
    assert!(!collapsed(handle));
    world_free(w);
}

fn reset_paned(menu: &SplitMenu, paned: *mut GtkWidget) {
    if paned.is_null() {
        return;
    }
    // SAFETY: a live widget, borrowed for the call
    let paned: glib::translate::Borrowed<gtk4::Widget> = unsafe { glib::translate::from_glib_borrow(paned) };
    menu.reset(&paned);
}

fn reset() {
    if no_display() {
        return;
    }
    let w = world(0, 120, 200);
    reset_paned(&w.menu, w.paned);
    assert_eq!(position(&w), 120); // the default width first
    w.h.def.set(-1);
    reset_paned(&w.menu, w.paned);
    assert_eq!(position(&w), 200); // then the fit
    w.h.fit.set(-1);
    reset_paned(&w.menu, w.paned);
    assert!((position(&w) - max_position(&w) / 2).abs() <= 1); // then a half
    // An end side that may not shrink: a half of the room with it
    // SAFETY: the world's paned
    unsafe {
        let end = g::gtk_paned_get_end_child(w.paned.cast());
        g::gtk_widget_set_size_request(end, 100, -1);
        g::gtk_paned_set_shrink_end_child(w.paned.cast(), 0);
    }
    spin(50);
    reset_paned(&w.menu, w.paned);
    assert!((position(&w) - (max_position(&w) + 100) / 2).abs() <= 1);
    // Not on a paned, nor where the hook says no
    w.h.calls.borrow_mut().clear();
    reset_paned(&w.menu, w.overlay);
    reset_paned(&w.menu, null_mut());
    w.h.sides.set(-1);
    reset_paned(&w.menu, w.paned);
    assert_eq!(*w.h.calls.borrow(), "");
    world_free(w);
}

fn hide_timer() {
    if no_display() {
        return;
    }
    let w = world(SIDE_START, -1, -1);
    pointer(&w, c"enter");
    let bar = bar_of(&w);
    assert!(visible(bar));
    assert!(!visible(button(&w, 6))); // the end side may not collapse
    pointer(&w, c"leave");
    spin(500);
    assert!(visible(bar)); // a second first
    pointer(&w, c"enter"); // back: the timer dropped
    pointer(&w, c"leave");
    spin(700);
    assert!(visible(bar));
    spin(500);
    assert!(!visible(bar));
    world_free(w);
}
