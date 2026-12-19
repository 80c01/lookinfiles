//! canvas_table_bar: its buttons in order (tooltips, a separator between
//! rows and columns), each calling back with its action, no callback, the
//! delete buttons enabled by the table shown for, the bar shown and hidden.

use crate::support::display::{no_display, window};
use crate::support::widget_tree::{emit, has_class, is_type, nth_child, sink, tooltip, unref};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::{CanvasBlock, CanvasDoc};
use lookin::canvas::canvas_table::canvas_table_widget_new;
use lookin::canvas::canvas_table_bar::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "canvas_table_bar",
    display: true,
    cases: &[("buttons", buttons), ("show", show)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

unsafe extern "C" fn on_action(action: c_int, data: *mut c_void) {
    CALLS.with_borrow_mut(|c| c.push_str(&format!("{} {};", action, data as isize)));
}

const TIPS: [Option<&str>; 7] = [
    Some("Insert Row Above"),
    Some("Insert Row Below"),
    Some("Delete Row"),
    None,
    Some("Insert Column Left"),
    Some("Insert Column Right"),
    Some("Delete Column"),
];

fn bar_widget(bar: *mut CanvasTableBar) -> *mut GtkWidget {
    // SAFETY: NULL or a live bar
    unsafe { canvas_table_bar_get_widget(bar).cast() }
}

fn free(bar: *mut CanvasTableBar) {
    // SAFETY: NULL or a bar freed once
    unsafe { canvas_table_bar_free(bar) };
}

fn show_for(bar: *mut CanvasTableBar, target: *mut GtkWidget, table: *mut GtkWidget) {
    // SAFETY: NULL or live objects
    unsafe { canvas_table_bar_show_for(bar, target.cast(), table.cast()) };
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn buttons() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    // SAFETY: a callback taking any data
    let bar = unsafe { canvas_table_bar_new(Some(on_action), 9 as *mut c_void) };
    let w = sink(bar_widget(bar));
    // SAFETY: w is a live widget
    unsafe {
        assert!(is_type(w, g::gtk_box_get_type()));
        assert_eq!(g::gtk_box_get_spacing(w.cast()), 1);
        assert_eq!(g::gtk_orientable_get_orientation(w.cast()), g::GTK_ORIENTATION_HORIZONTAL);
    }
    assert!(has_class(w, "canvas-float-bar"));
    for (i, tip) in TIPS.iter().enumerate() {
        let c = nth_child(w, i);
        assert!(!c.is_null());
        let Some(tip) = tip else {
            // SAFETY: a GType
            assert!(is_type(c, unsafe { g::gtk_separator_get_type() }));
            continue;
        };
        assert_eq!(tooltip(c).as_deref(), Some(*tip));
        emit(c, "clicked");
    }
    assert!(nth_child(w, TIPS.len()).is_null());
    assert_eq!(calls(), "0 9;1 9;2 9;3 9;4 9;5 9;");
    free(bar);
    unref(w);
    // No callback
    CALLS.with_borrow_mut(String::clear);
    // SAFETY: no callback
    let bar = unsafe { canvas_table_bar_new(None, null_mut()) };
    let w = sink(bar_widget(bar));
    emit(nth_child(w, 0), "clicked");
    assert_eq!(calls(), "");
    free(bar);
    free(null_mut());
    assert!(bar_widget(null_mut()).is_null());
    show_for(null_mut(), w, w);
    unref(w);
}

fn show() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the objects of the case live until its end
    unsafe {
        let mut doc = CanvasDoc::new();
        doc.add_table(0, 0, 1, 3);
        doc.add_table(0, 0, 3, 1);
        doc.add_table(0, 0, 2, 2);
        let blocks: Vec<*mut CanvasBlock> = doc.blocks.iter_mut().map(|b| b as *mut CanvasBlock).collect();
        let (one, wide, big) = (blocks[0], blocks[1], blocks[2]);
        let overlay = g::gtk_overlay_new();
        g::gtk_widget_set_size_request(overlay, 700, 500);
        let page = g::gtk_fixed_new();
        g::gtk_overlay_set_child(overlay.cast(), page);
        let block = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(block, 200, 100);
        g::gtk_fixed_put(page.cast(), block, 100.0, 200.0);
        let t1: *mut GtkWidget = sink(canvas_table_widget_new(one, None, null_mut()).cast());
        let t2: *mut GtkWidget = sink(canvas_table_widget_new(wide, None, null_mut()).cast());
        let t3: *mut GtkWidget = sink(canvas_table_widget_new(big, None, null_mut()).cast());
        let bar = canvas_table_bar_new(None, null_mut());
        let w = bar_widget(bar);
        g::gtk_overlay_add_overlay(overlay.cast(), w);
        let win = window(overlay);
        let del_row = nth_child(w, 2);
        let del_col = nth_child(w, 6);
        assert!(!visible(w));
        // One row: no Delete Row
        show_for(bar, block, t1);
        assert!(visible(w));
        assert!(!sensitive(del_row));
        assert!(sensitive(del_col));
        // One column: no Delete Column
        show_for(bar, block, t2);
        assert!(sensitive(del_row));
        assert!(!sensitive(del_col));
        // No table: hidden, the buttons left as they were
        show_for(bar, block, null_mut());
        assert!(!visible(w));
        assert!(!sensitive(del_col));
        show_for(bar, block, t3);
        assert!(visible(w));
        assert!(sensitive(del_row));
        assert!(sensitive(del_col));
        // No target: hidden, the buttons left as they were
        show_for(bar, block, t1);
        show_for(bar, null_mut(), t3);
        assert!(!visible(w));
        assert!(!sensitive(del_row));
        g::gtk_window_destroy(win.cast());
        free(bar);
        unref(t1);
        unref(t2);
        unref(t3);
    }
}
