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
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "split_menu",
    display: true,
    cases: &[("bar", bar), ("shares", shares), ("collapse", collapse), ("reset", reset), ("hide_timer", hide_timer)],
    ..Suite::BASE
};

struct Hooks {
    sides: c_int,
    shares: c_int,
    def: c_int,
    fit: c_int,
    calls: String,
}

unsafe extern "C" fn hook_sides(_paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    // SAFETY: the Hooks given with them
    unsafe { (*(data as *const Hooks)).sides }
}

unsafe extern "C" fn hook_apply(paned: *mut GtkWidget, pos: c_int, data: *mut c_void) {
    // SAFETY: the Hooks given with them, a paned
    unsafe {
        (*(data as *mut Hooks)).calls.push_str(&format!("apply {pos};"));
        g::gtk_paned_set_position(paned.cast(), pos);
    }
}

unsafe extern "C" fn hook_shares(_paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    // SAFETY: the Hooks given with them
    unsafe { (*(data as *const Hooks)).shares }
}

unsafe extern "C" fn hook_default(_paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    // SAFETY: the Hooks given with them
    unsafe { (*(data as *const Hooks)).def }
}

unsafe extern "C" fn hook_fit(_paned: *mut GtkWidget, data: *mut c_void) -> c_int {
    // SAFETY: the Hooks given with them
    unsafe { (*(data as *const Hooks)).fit }
}

struct World {
    h: Hooks,
    menu: *mut SplitMenu,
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
    let mut w = Box::new(World {
        h: Hooks { sides, shares: SHARES_EVEN, def, fit, calls: String::new() },
        menu: null_mut(),
        win: null_mut(),
        overlay: null_mut(),
        paned: null_mut(),
    });
    let data: *mut Hooks = &mut w.h;
    let hooks = SplitMenuHooks {
        sides: Some(hook_sides),
        apply: Some(hook_apply),
        shares: Some(hook_shares),
        default_pos: Some(hook_default),
        fit: Some(hook_fit),
        data: data.cast(),
    };
    // SAFETY: the hooks copied by split_menu_new(); their data boxed, living
    // until world_free()
    unsafe {
        w.menu = split_menu_new(&hooks);
        w.overlay = g::gtk_overlay_new();
        w.paned = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        g::gtk_paned_set_start_child(w.paned.cast(), g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_paned_set_end_child(w.paned.cast(), g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_size_request(w.paned, 600, 300);
        g::gtk_overlay_set_child(w.overlay.cast(), w.paned);
        split_menu_set_overlay(w.menu, w.overlay.cast());
        split_menu_attach(w.menu, w.paned);
        w.win = display::window(w.overlay);
        g::gtk_paned_set_position(w.paned.cast(), 200); // not a half: an expand to it is the share kept
    }
    spin(50);
    w
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's window and menu
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(20);
    // SAFETY: the world's menu, not used after
    unsafe { split_menu_free(w.menu) };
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
    let mut w = world(SIDE_START | SIDE_END, 120, -1);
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
    // SAFETY: the world's menu
    unsafe { split_menu_hide(w.menu) };
    assert!(!visible(bar));

    // Side shares: a fifth, then a half
    w.h.shares = SHARES_SIDE;
    pointer(&w, c"enter");
    assert_eq!(tooltip(button(&w, 3)), Some("Left Side a Fifth, Right Side Four Fifths"));
    assert_eq!(tooltip(button(&w, 4)), Some("Split in Half"));
    assert!(!visible(button(&w, 5)));
    // SAFETY: the world's menu
    unsafe { split_menu_hide(w.menu) };

    // No bar where the hook says so
    w.h.sides = -1;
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

fn reset_paned(menu: *mut SplitMenu, paned: *mut GtkWidget) {
    // SAFETY: NULL or the world's menu, NULL or a live widget
    unsafe { split_menu_reset(menu, paned) };
}

fn reset() {
    if no_display() {
        return;
    }
    let mut w = world(0, 120, 200);
    reset_paned(w.menu, w.paned);
    assert_eq!(position(&w), 120); // the default width first
    w.h.def = -1;
    reset_paned(w.menu, w.paned);
    assert_eq!(position(&w), 200); // then the fit
    w.h.fit = -1;
    reset_paned(w.menu, w.paned);
    assert!((position(&w) - max_position(&w) / 2).abs() <= 1); // then a half
    // An end side that may not shrink: a half of the room with it
    // SAFETY: the world's paned
    unsafe {
        let end = g::gtk_paned_get_end_child(w.paned.cast());
        g::gtk_widget_set_size_request(end, 100, -1);
        g::gtk_paned_set_shrink_end_child(w.paned.cast(), 0);
    }
    spin(50);
    reset_paned(w.menu, w.paned);
    assert!((position(&w) - (max_position(&w) + 100) / 2).abs() <= 1);
    // Not on a paned, nor where the hook says no
    w.h.calls.clear();
    reset_paned(w.menu, w.overlay);
    reset_paned(w.menu, null_mut());
    reset_paned(null_mut(), w.paned);
    w.h.sides = -1;
    reset_paned(w.menu, w.paned);
    assert_eq!(w.h.calls, "");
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
