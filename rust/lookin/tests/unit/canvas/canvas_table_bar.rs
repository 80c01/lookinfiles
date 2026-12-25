//! canvas_table_bar: its buttons in order (tooltips, a separator between
//! rows and columns), each calling back with its action, no callback, the
//! delete buttons enabled by the table shown for, the bar shown and hidden.

use crate::support::display::{no_display, window};
use crate::support::widget_tree::{emit, has_class, is_type, nth_child, sink, tooltip, unref};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::CanvasDoc;
use lookin::canvas::canvas_table::canvas_table_widget_new;
use lookin::canvas::canvas_table_bar::*;
use std::cell::RefCell;
use std::ffi::c_int;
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

/// A callback logging its action and tag
fn on_action(tag: isize) -> CanvasTableBarAction {
    Box::new(move |action: c_int| CALLS.with_borrow_mut(|c| c.push_str(&format!("{action} {tag};"))))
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

fn bar_widget(bar: &CanvasTableBar) -> *mut GtkWidget {
    glib::translate::ToGlibPtr::to_glib_none(bar.widget()).0
}

fn show_for(bar: &CanvasTableBar, target: *mut GtkWidget, table: *mut GtkWidget) {
    // SAFETY: NULL or live widgets
    let (target, table) = unsafe {
        ((!target.is_null()).then(|| crate::support::raw_slots::borrow_c(target)),
         (!table.is_null()).then(|| crate::support::raw_slots::borrow_c(table)))
    };
    bar.show_for(target.as_deref(), table.as_deref());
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
    let bar = CanvasTableBar::new(on_action(9));
    let w = sink(bar_widget(&bar));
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
    drop(bar);
    unref(w);
    // A callback doing nothing
    CALLS.with_borrow_mut(String::clear);
    let bar = CanvasTableBar::new(Box::new(|_| {}));
    let w = sink(bar_widget(&bar));
    emit(nth_child(w, 0), "clicked");
    assert_eq!(calls(), "");
    drop(bar);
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
        let (one, wide, big) = (&doc.blocks[0], &doc.blocks[1], &doc.blocks[2]);
        let overlay = g::gtk_overlay_new();
        g::gtk_widget_set_size_request(overlay, 700, 500);
        let page = g::gtk_fixed_new();
        g::gtk_overlay_set_child(overlay.cast(), page);
        let block = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(block, 200, 100);
        g::gtk_fixed_put(page.cast(), block, 100.0, 200.0);
        let t1: *mut GtkWidget = sink(crate::support::raw_slots::to_c(canvas_table_widget_new(one, None)));
        let t2: *mut GtkWidget = sink(crate::support::raw_slots::to_c(canvas_table_widget_new(wide, None)));
        let t3: *mut GtkWidget = sink(crate::support::raw_slots::to_c(canvas_table_widget_new(big, None)));
        let bar = CanvasTableBar::new(Box::new(|_| {}));
        let w = bar_widget(&bar);
        g::gtk_overlay_add_overlay(overlay.cast(), w);
        let win = window(overlay);
        let del_row = nth_child(w, 2);
        let del_col = nth_child(w, 6);
        assert!(!visible(w));
        // One row: no Delete Row
        show_for(&bar, block, t1);
        assert!(visible(w));
        assert!(!sensitive(del_row));
        assert!(sensitive(del_col));
        // One column: no Delete Column
        show_for(&bar, block, t2);
        assert!(sensitive(del_row));
        assert!(!sensitive(del_col));
        // No table: hidden, the buttons left as they were
        show_for(&bar, block, null_mut());
        assert!(!visible(w));
        assert!(!sensitive(del_col));
        show_for(&bar, block, t3);
        assert!(visible(w));
        assert!(sensitive(del_row));
        assert!(sensitive(del_col));
        // No target: hidden, the buttons left as they were
        show_for(&bar, block, t1);
        show_for(&bar, null_mut(), t3);
        assert!(!visible(w));
        assert!(!sensitive(del_row));
        g::gtk_window_destroy(win.cast());
        drop(bar);
        unref(t1);
        unref(t2);
        unref(t3);
    }
}
