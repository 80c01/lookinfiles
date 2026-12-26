//! canvas_table_bar: its buttons in order (tooltips, a separator between
//! rows and columns), each calling back with its action, no callback, the
//! delete buttons enabled by the table shown for, the bar shown and hidden.

use crate::support::display::no_display;
use crate::support::gui::{child, children, click, has_class, is, sensitive, to, tooltip, visible, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Fixed, Orientation, Overlay, Separator};
use lookin::canvas::canvas_doc::CanvasDoc;
use lookin::canvas::canvas_table::canvas_table_widget_new;
use lookin::canvas::canvas_table_bar::*;
use std::cell::RefCell;
use std::ffi::c_int;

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

fn buttons() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let bar = CanvasTableBar::new(on_action(9));
    let w = bar.widget();
    let bx: gtk4::Box = to(w);
    assert_eq!(bx.spacing(), 1);
    assert_eq!(bx.orientation(), Orientation::Horizontal);
    assert!(has_class(w, "canvas-float-bar"));
    assert_eq!(children(w).len(), TIPS.len());
    for (c, tip) in children(w).iter().zip(TIPS) {
        if tip.is_none() {
            assert!(is::<Separator>(c));
            continue;
        }
        assert_eq!(tooltip(c).as_deref(), tip);
        click(c);
    }
    assert_eq!(calls(), "0 9;1 9;2 9;3 9;4 9;5 9;");
    drop(bar);
    // A callback doing nothing
    CALLS.with_borrow_mut(String::clear);
    let bar = CanvasTableBar::new(Box::new(|_| {}));
    let w = bar.widget();
    click(child(w, 0));
    assert_eq!(calls(), "");
    drop(bar);
}

fn show() {
    if no_display() {
        return;
    }
    let mut doc = CanvasDoc::new();
    doc.add_table(0, 0, 1, 3);
    doc.add_table(0, 0, 3, 1);
    doc.add_table(0, 0, 2, 2);
    let (one, wide, big) = (&doc.blocks[0], &doc.blocks[1], &doc.blocks[2]);
    let overlay = Overlay::new();
    overlay.set_size_request(700, 500);
    let page = Fixed::new();
    overlay.set_child(Some(&page));
    let block = gtk4::Box::new(Orientation::Vertical, 0);
    block.set_size_request(200, 100);
    page.put(&block, 100.0, 200.0);
    let block = Some(block.upcast_ref());
    let t1 = &canvas_table_widget_new(one, None);
    let t2 = &canvas_table_widget_new(wide, None);
    let t3 = &canvas_table_widget_new(big, None);
    let bar = CanvasTableBar::new(Box::new(|_| {}));
    let w = bar.widget();
    overlay.add_overlay(w);
    let win = window(&overlay);
    let del_row = &child(w, 2);
    let del_col = &child(w, 6);
    assert!(!visible(w));
    // One row: no Delete Row
    bar.show_for(block, Some(t1));
    assert!(visible(w));
    assert!(!sensitive(del_row));
    assert!(sensitive(del_col));
    // One column: no Delete Column
    bar.show_for(block, Some(t2));
    assert!(sensitive(del_row));
    assert!(!sensitive(del_col));
    // No table: hidden, the buttons left as they were
    bar.show_for(block, None);
    assert!(!visible(w));
    assert!(!sensitive(del_col));
    bar.show_for(block, Some(t3));
    assert!(visible(w));
    assert!(sensitive(del_row));
    assert!(sensitive(del_col));
    // No target: hidden, the buttons left as they were
    bar.show_for(block, Some(t1));
    bar.show_for(None, Some(t3));
    assert!(!visible(w));
    assert!(!sensitive(del_row));
    win.destroy();
    drop(bar);
}
