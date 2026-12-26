//! ipynb_tagbar: the tagbar of a notebook tab made by hand
//! (support/ipynb_test_tab.rs), its cells beside it (the effects of the
//! tab's functions logged): hidden at first, shown with the headings read at
//! once, toggled (the focus in the list, then back in the current cell),
//! read again after a pause once changed, a row activated focusing its
//! cell, released (then every call does nothing). Needs a display.

use crate::support::display::no_display;
use crate::support::gui::to;
use crate::support::ipynb_test_tab::{build_cells, cell_of, root, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{poll, setenv, Suite};
use gtk4::graphene::Point;
use gtk4::prelude::*;
use gtk4::{ListView, Paned, SingleSelection, Window};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use lookin::jupyter::ipynb_tagbar::ipynb_tagbar_timers;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "ipynb_tagbar",
    display: true,
    init: Some(init),
    cases: &[("shown", shown), ("changed", changed), ("go_to", go_to), ("release", release)],
    ..Suite::BASE
};

// CellKind::Markdown of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::CellKind;

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

/// The tab with its cells beside the tagbar
fn tagbar_tab() -> (Rc<IpynbTab>, Window) {
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    let scroll = t.scroll.w();
    root(&t).remove(&scroll);
    let paned: Paned = to(t.wrap_tagbar(scroll.upcast_ref()));
    paned.set_vexpand(true);
    root(&t).prepend(&paned);
    assert!(t.tagbar.borrow().is_some());
    (t, win)
}

fn list(t: &IpynbTab) -> ListView {
    to(t.tagbar_list().expect("the list"))
}

fn selection(t: &IpynbTab) -> SingleSelection {
    list(t).model().and_downcast().expect("a selection")
}

fn rows(t: &IpynbTab) -> u32 {
    selection(t).n_items()
}

fn shown() {
    if no_display() {
        return;
    }
    let (t, win) = tagbar_tab();
    spin(50);
    assert!(!t.tagbar_shown());
    assert!(t.tagbar_list().is_none());
    assert!(!t.tagbar_has_focus());
    // Changes while hidden: nothing read yet
    t.tagbar_changed();
    t.tagbar_cursor_moved();
    spin(50);
    // Shown: the headings at once (# Title, ## Part under it)
    t.set_tagbar_shown(true);
    assert!(t.tagbar_shown());
    assert_eq!(rows(&t), 2);
    assert!(!t.tagbar_has_focus());
    assert_calls("");
    // Toggled: hidden, the focus back in the current cell; shown, the focus in the list
    t.current.set(3);
    t.toggle_tagbar();
    assert!(!t.tagbar_shown());
    assert_calls("focus(3,0)");
    t.toggle_tagbar();
    spin(50);
    assert!(t.tagbar_shown());
    assert!(t.tagbar_has_focus());
    assert_calls("");
    assert_eq!(rows(&t), 2);
    t.release_tagbar();
    win.destroy();
}

fn changed() {
    if no_display() {
        return;
    }
    let (t, win) = tagbar_tab();
    t.set_tagbar_shown(true);
    assert_eq!(rows(&t), 2);
    // A heading added: read again after a pause, not at once
    t.doc.borrow_mut().insert_cell(4, CellKind::Markdown);
    t.doc.borrow_mut().set_source(4, b"# End");
    build_cells(&t);
    t.tagbar_changed();
    spin(100);
    assert_eq!(rows(&t), 2);
    assert!(poll(|| rows(&t) == 3));
    // Hidden: marked stale, read when shown again
    t.set_tagbar_shown(false);
    t.doc.borrow_mut().remove_cell(4);
    t.doc.borrow_mut().remove_cell(2);
    build_cells(&t);
    t.tagbar_changed();
    t.set_tagbar_shown(true);
    assert_eq!(rows(&t), 1);
    // The cursor followed after a pause: the heading of the current cell selected
    t.current.set(1);
    t.tagbar_cursor_moved();
    let sel = selection(&t);
    sel.set_selected(gtk4::INVALID_LIST_POSITION);
    assert!(poll(|| sel.selected() == 0));
    assert_calls("");
    t.release_tagbar();
    win.destroy();
}

fn go_to() {
    if no_display() {
        return;
    }
    let (t, win) = tagbar_tab();
    win.set_default_size(400, 120);
    t.set_tagbar_shown(true);
    spin(100);
    // ## Part (cell 2): focused, then at the top of the view
    list(&t).emit_by_name::<()>("activate", &[&1u32]);
    assert_calls("focus(2,0)");
    assert_eq!(t.current.get(), 2);
    spin(100);
    let top = cell_of(&t, 2).compute_point(&t.cells_box.w(), &Point::zero()).expect("a place");
    let adj = t.scroll.w().vadjustment();
    let want = (top.y() as f64).min(adj.upper() - adj.page_size());
    assert_eq!(adj.value(), want);
    assert!(want > 0.0);
    t.release_tagbar();
    win.destroy();
}

fn release() {
    if no_display() {
        return;
    }
    let (t, win) = tagbar_tab();
    t.set_tagbar_shown(true);
    t.tagbar_changed();
    t.tagbar_cursor_moved();
    let tagbar = t.tagbar.borrow().as_ref().and_then(std::rc::Weak::upgrade).unwrap();
    assert!(ipynb_tagbar_timers(&*tagbar));
    t.release_tagbar();
    // Its timers removed (the tagbar is freed with the widget)
    assert!(!ipynb_tagbar_timers(&*tagbar));
    drop(tagbar);
    assert!(t.tagbar.borrow().is_none());
    assert!(!t.tagbar_shown());
    assert!(t.tagbar_list().is_none());
    assert!(!t.tagbar_has_focus());
    t.toggle_tagbar();
    t.set_tagbar_shown(false);
    t.tagbar_changed();
    t.tagbar_cursor_moved();
    t.release_tagbar();
    spin(800); // no timer left on the tagbar
    assert_calls("");
    win.destroy();
}
