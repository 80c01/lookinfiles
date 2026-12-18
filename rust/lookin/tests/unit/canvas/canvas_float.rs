//! canvas_float: the bar hidden until shown, placed above its block at its
//! left, below it when there is no room above, moved right of an obstacle
//! in the way, following the block as it moves, hidden when the block goes;
//! its buttons (class, no focus, translated tooltip, the callback) and
//! separators.

use crate::support::app::spin;
use crate::support::display::{no_display, window};
use crate::support::widget_tree::{emit, has_class, is_type, sink, tooltip, unref};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_float::*;
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::null_mut;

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
fn assert_at(b: *mut GtkWidget, start: i32, top: i32) {
    // SAFETY: a live widget
    unsafe {
        for _ in 0..150 {
            if g::gtk_widget_get_margin_start(b) == start && g::gtk_widget_get_margin_top(b) == top {
                break;
            }
            spin(20);
        }
        assert_eq!(g::gtk_widget_get_margin_start(b), start);
        assert_eq!(g::gtk_widget_get_margin_top(b), top);
    }
}

unsafe extern "C" fn on_click(_b: *mut g::GtkButton, data: *mut c_void) {
    CLICKED.set(CLICKED.get() + data as isize);
}

struct Fixture {
    win: *mut GtkWidget,
    page: *mut GtkWidget,
    block: *mut GtkWidget,
    obstacle: *mut GtkWidget,
    bar: *mut GtkWidget,
    f: *mut CanvasFloat,
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn show_for(f: *mut CanvasFloat, target: *mut GtkWidget) {
    // SAFETY: NULL or live objects
    unsafe { canvas_float_show_for(f, target.cast()) };
}

impl Fixture {
    fn setup() -> Fixture {
        // SAFETY: GTK started; the widgets live in the window
        unsafe {
            let overlay = g::gtk_overlay_new();
            g::gtk_widget_set_size_request(overlay, 600, 400);
            let page = g::gtk_fixed_new();
            g::gtk_overlay_set_child(overlay.cast(), page);
            let block = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_widget_set_size_request(block, 120, 60);
            g::gtk_fixed_put(page.cast(), block, 100.0, 200.0);
            let obstacle = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            g::gtk_widget_set_size_request(obstacle, 150, 40);
            g::gtk_widget_set_halign(obstacle, g::GTK_ALIGN_START);
            g::gtk_widget_set_valign(obstacle, g::GTK_ALIGN_START);
            g::gtk_widget_set_visible(obstacle, 0);
            g::gtk_overlay_add_overlay(overlay.cast(), obstacle);
            let bar = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 1);
            g::gtk_widget_set_size_request(bar, 100, 30);
            let f = canvas_float_new(bar.cast());
            g::gtk_overlay_add_overlay(overlay.cast(), bar);
            let win = window(overlay);
            spin(100);
            Fixture { win, page, block, obstacle, bar, f }
        }
    }

    fn move_block(&self, x: f64, y: f64) {
        // SAFETY: the block is a child of the page
        unsafe { g::gtk_fixed_move(self.page.cast(), self.block, x, y) };
    }

    fn teardown(self) {
        show_for(self.f, null_mut());
        // SAFETY: the fixture's window and bar, freed once
        unsafe {
            g::gtk_window_destroy(self.win.cast());
            spin(30);
            canvas_float_free(self.f);
        }
    }
}

fn new() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started
    unsafe {
        let b = sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        let f = canvas_float_new(b.cast());
        assert!(has_class(b, "canvas-float-bar"));
        assert!(!visible(b));
        assert_eq!(g::gtk_widget_get_halign(b), g::GTK_ALIGN_START);
        assert_eq!(g::gtk_widget_get_valign(b), g::GTK_ALIGN_START);
        show_for(null_mut(), b);
        canvas_float_free(f);
        canvas_float_free(null_mut());
        unref(b);
    }
}

fn button() {
    if no_display() {
        return;
    }
    setenv("LANGUAGE", "C");
    // SAFETY: GTK started; a "clicked" handler with its data
    unsafe {
        let bar = sink(g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0));
        let child = g::gtk_label_new(c"x".as_ptr());
        type Clicked = unsafe extern "C" fn(*mut g::GtkButton, *mut c_void);
        let cb = std::mem::transmute::<Clicked, unsafe extern "C" fn()>(on_click);
        let b: *mut GtkWidget = canvas_float_button(child.cast(), c"Delete Row".as_ptr(), Some(cb), 3 as *mut c_void).cast();
        g::gtk_box_append(bar.cast(), b);
        canvas_float_add_separator(bar.cast());
        assert!(is_type(b, g::gtk_button_get_type()));
        assert_eq!(g::gtk_button_get_child(b.cast()), child);
        assert!(has_class(b, "canvas-fmt"));
        assert_eq!(g::gtk_widget_get_focusable(b), 0);
        assert_eq!(g::gtk_widget_get_focus_on_click(b), 0);
        assert_eq!(tooltip(b).as_deref(), Some("Delete Row"));
        let sep = g::gtk_widget_get_last_child(bar);
        assert!(is_type(sep, g::gtk_separator_get_type()));
        assert!(has_class(sep, "canvas-fmt-sep"));
        assert_eq!(g::gtk_orientable_get_orientation(sep.cast()), g::GTK_ORIENTATION_VERTICAL);
        CLICKED.set(0);
        emit(b, "clicked");
        assert_eq!(CLICKED.get(), 3);
        unref(bar);
    }
}

fn place() {
    if no_display() {
        return;
    }
    let x = Fixture::setup();
    show_for(x.f, x.block);
    spin(100);
    assert!(visible(x.bar));
    // Above the block (200 - 30 - 6), at its left
    assert_at(x.bar, 100, 164);
    // It follows the block
    x.move_block(300.0, 250.0);
    spin(150);
    assert_at(x.bar, 300, 214);
    // No room above: below the block (10 + 60 + 6)
    x.move_block(2.0, 10.0);
    spin(150);
    assert_at(x.bar, 8, 76);
    // SAFETY: the fixture's widgets
    unsafe {
        // An obstacle too wide to pass on its right there: below it (70 + 40 + 6)
        g::gtk_widget_set_size_request(x.obstacle, 560, 40);
        g::gtk_widget_set_margin_top(x.obstacle, 70);
        g::gtk_widget_set_visible(x.obstacle, 1);
        spin(150);
        assert_at(x.bar, 8, 116);
        g::gtk_widget_set_visible(x.obstacle, 0);
        g::gtk_widget_set_size_request(x.obstacle, 150, 40);
        // An obstacle in the way above: moved right of it
        x.move_block(20.0, 100.0);
        g::gtk_widget_set_margin_top(x.obstacle, 50);
        g::gtk_widget_set_visible(x.obstacle, 1);
        spin(150);
        assert_at(x.bar, 156, 64);
        // The block goes: the bar hides
        g::gtk_fixed_remove(x.page.cast(), x.block);
    }
    spin(150);
    assert!(!visible(x.bar));
    x.teardown();
}

fn hide() {
    if no_display() {
        return;
    }
    let x = Fixture::setup();
    show_for(x.f, x.block);
    spin(50);
    show_for(x.f, null_mut());
    assert!(!visible(x.bar));
    // SAFETY: the fixture's bar
    let m = unsafe { g::gtk_widget_get_margin_top(x.bar) };
    x.move_block(300.0, 300.0);
    spin(100);
    // SAFETY: the fixture's bar
    assert_eq!(unsafe { g::gtk_widget_get_margin_top(x.bar) }, m);
    x.teardown();
}
