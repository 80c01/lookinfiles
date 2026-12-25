//! ipynb_select: the cells selected together over a tab made by hand
//! (support/ipynb_test_tab.rs, the effects of the tab's functions logged):
//! the run from the anchor to the current cell (counts, ranges, an action
//! on another cell dropping it, the cells' class), extending it, Escape;
//! delete and Undo, move, set the type, copy / cut / paste, merge and its
//! Undo; the keys; a click on a head. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{click_of, has_class, press, visible};
use crate::support::ipynb_test_tab::{cell_of, head_of, tab, take_calls};
use crate::support::{setenv, Suite};
use gtk4::gdk::{Key, ModifierType, BUTTON_PRIMARY};
use gtk4::prelude::*;
use gtk4::Window;
use lookin::jupyter::ipynb_select::*;
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "ipynb_select",
    display: true,
    init: Some(init),
    cases: &[
        ("run", run),
        ("extend", extend),
        ("delete_undo", delete_undo),
        ("move_type", move_type),
        ("clipboard", clipboard),
        ("merge", merge),
        ("head", head),
    ],
    ..Suite::BASE
};

// IpynbCellType of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN};

const NONE: ModifierType = ModifierType::empty();
const CTRL_SHIFT: ModifierType = ModifierType::CONTROL_MASK.union(ModifierType::SHIFT_MASK);

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

/// The sources of the cells, joined by |
fn sources(t: &IpynbTab) -> String {
    let doc = t.doc.borrow();
    (0..doc.n_cells() as u32).map(|i| String::from_utf8(doc.source(i).to_vec()).unwrap()).collect::<Vec<_>>().join("|")
}

#[track_caller]
fn assert_sources(t: &IpynbTab, expected: &str) {
    assert_eq!(sources(t), expected);
}

/// Which cells have the class ipynb-selected, as 0 / 1
fn selected(t: &IpynbTab) -> String {
    (0..t.views.len()).map(|i| if has_class(cell_of(t, i), "ipynb-selected") { '1' } else { '0' }).collect()
}

#[track_caller]
fn assert_selected(t: &IpynbTab, expected: &str) {
    assert_eq!(selected(t), expected);
}

const FOUR: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"a\"]},",
    " {\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"b\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"c\"]},",
    " {\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"d\"]}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

fn select_tab() -> (Rc<IpynbTab>, Window) {
    let r = tab(Some(FOUR));
    take_calls();
    r
}

fn done(t: &IpynbTab, win: &Window) {
    t.save_source.remove();
    ipynb_select_drop_deleted(t);
    win.destroy();
}

fn key(t: &IpynbTab, i: u32) -> u32 {
    t.doc.borrow().cell_key(i)
}

fn run() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    assert_eq!(ipynb_select_count(&t), 1);
    assert_eq!(ipynb_select_count_at(&t, 2), 1);
    // From cell 3 (the anchor) up to cell 1 (the current one)
    t.anchor.set(key(&t, 3));
    t.current.set(1);
    assert_eq!(ipynb_select_count(&t), 3);
    assert_eq!(ipynb_select_count_at(&t, 2), 3);
    assert_eq!(ipynb_select_count_at(&t, 0), 1);
    ipynb_select_show(&t);
    assert_calls("info");
    assert_selected(&t, "0111");
    let (first, last) = ipynb_select_range(&t, 3);
    assert_eq!(first, 1);
    assert_eq!(last, 3);
    assert_calls("");
    // An action on another cell: the selection dropped
    let (first, last) = ipynb_select_range(&t, 0);
    assert_eq!(first, 0);
    assert_eq!(last, 0);
    assert_eq!(t.anchor.get(), 0);
    assert_calls("info");
    assert_selected(&t, "0000");
    ipynb_select_clear(&t);
    assert_calls("");
    // The anchor's cell gone: no run
    t.anchor.set(123456);
    assert_eq!(ipynb_select_count(&t), 1);
    assert_eq!(t.anchor.get(), 0);
    // One cell selected: not shown as a run
    t.anchor.set(key(&t, 1));
    ipynb_select_show(&t);
    assert_selected(&t, "0000");
    take_calls();
    done(&t, &win);
}

fn extend() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    t.current.set(1);
    ipynb_select_extend(&t, 1);
    assert_calls("focus(2,1) info");
    assert_eq!(t.extending.get(), 0);
    assert_eq!(t.anchor.get(), key(&t, 1));
    assert_selected(&t, "0110");
    ipynb_select_extend_to(&t, 0);
    assert_calls("focus(0,1) info");
    assert_selected(&t, "1100");
    ipynb_select_extend_to(&t, 4); // past the end
    assert_calls("");
    // Escape drops a run, else is not taken
    assert!(ipynb_select_key(&t, Key::Escape, NONE));
    assert_calls("info");
    assert_selected(&t, "0000");
    assert!(!ipynb_select_key(&t, Key::Escape, NONE));
    // Ctrl+Shift+Up / Down
    t.current.set(2);
    assert!(ipynb_select_key(&t, Key::Up, CTRL_SHIFT));
    assert_calls("focus(1,1) info");
    assert!(ipynb_select_key(&t, Key::Down, CTRL_SHIFT));
    assert_calls("focus(2,1) info");
    assert!(!ipynb_select_key(&t, Key::Down, ModifierType::CONTROL_MASK));
    assert!(!ipynb_select_key(&t, Key::a, CTRL_SHIFT));
    assert_calls("");
    done(&t, &win);
}

fn delete_undo() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    ipynb_select_undo_delete(&t); // nothing deleted
    assert_calls("");
    ipynb_select_delete(&t, 1);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(&t, "a|c|d");
    assert!(t.dirty.get() != 0);
    assert!(visible(t.undo_button.w()));
    assert_eq!(t.deleted.borrow().len(), 1);
    ipynb_select_undo_delete(&t);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(&t, "a|b|c|d");
    assert!(!visible(t.undo_button.w()));
    assert_eq!(t.deleted.borrow().len(), 0);
    // A run deleted: the last cells, the focus on the cell before
    t.anchor.set(key(&t, 2));
    t.current.set(3);
    ipynb_select_delete(&t, 3);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(&t, "a|b");
    assert_eq!(t.anchor.get(), 0);
    // Every cell deleted: one empty cell left
    t.anchor.set(key(&t, 0));
    t.current.set(1);
    ipynb_select_delete(&t, 0);
    assert_calls("status(Modified,0) rebuild(0)");
    assert_sources(&t, "");
    assert_eq!(t.deleted.borrow().len(), 2);
    ipynb_select_delete(&t, 5); // no such cell
    assert_calls("");
    ipynb_select_undo_delete(&t);
    take_calls();
    assert_sources(&t, "a|b|");
    done(&t, &win);
}

fn move_type() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    ipynb_select_move(&t, 0, -1);
    ipynb_select_move(&t, 3, 1);
    assert_calls("");
    ipynb_select_move(&t, 0, 1);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(&t, "b|a|c|d");
    // A run moved up: kept as it is
    t.anchor.set(key(&t, 2));
    t.current.set(3);
    ipynb_select_move(&t, 2, -1);
    assert_calls("status(Modified,0) rebuild(2)");
    assert_sources(&t, "b|c|d|a");
    // The type: only the cells of another type, made Markdown still edited
    t.anchor.set(0);
    ipynb_select_set_type(&t, 0, IPYNB_CELL_CODE as i32);
    assert_calls("");
    ipynb_select_set_type(&t, 0, IPYNB_CELL_MARKDOWN as i32);
    assert_calls("status(Modified,0) rebuild(0)");
    assert_eq!(t.doc.borrow().cell_type(0), IPYNB_CELL_MARKDOWN as i32);
    assert!(t.editing.contains(key(&t, 0)));
    done(&t, &win);
}

fn clipboard() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    ipynb_select_paste(&t, 0);
    assert_calls("status(No cells to paste: copy some first,0)");
    ipynb_select_copy(&t, 1);
    assert_calls("status(1 cell copied,0)");
    ipynb_select_paste(&t, 3);
    assert_calls("status(Modified,0) rebuild(4)");
    assert_sources(&t, "a|b|c|d|b");
    // The pasted cells selected
    assert_eq!(t.anchor.get(), key(&t, 4));
    // Ctrl+Shift+C on a run of two, Ctrl+Shift+V
    t.anchor.set(key(&t, 0));
    t.current.set(1);
    assert!(ipynb_select_key(&t, Key::C, CTRL_SHIFT));
    assert_calls("status(2 cells copied,0)");
    assert!(ipynb_select_key(&t, Key::v, CTRL_SHIFT));
    assert_calls("status(Modified,0) rebuild(3)");
    assert_sources(&t, "a|b|a|b|c|d|b");
    // Cut: copied, then deleted
    t.anchor.set(0);
    assert!(ipynb_select_key(&t, Key::x, CTRL_SHIFT));
    assert_calls("status(1 cell copied,0) status(Modified,0) rebuild(3)");
    assert_sources(&t, "a|b|a|c|d|b");
    done(&t, &win);
}

fn merge() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    ipynb_select_merge(&t, 3);
    assert_calls("status(No cell below to merge with,0)");
    assert!(ipynb_select_key(&t, Key::m, CTRL_SHIFT)); // cell 0 with cell 1
    assert_calls("status(2 cells merged,0) status(Modified,0) rebuild(0)");
    assert_eq!(t.doc.borrow().n_cells(), 3);
    assert!(visible(t.undo_button.w()));
    // A run of three
    t.anchor.set(key(&t, 0));
    t.current.set(2);
    ipynb_select_merge(&t, 1);
    assert_calls("status(3 cells merged,0) status(Modified,0) rebuild(0)");
    assert_eq!(t.doc.borrow().n_cells(), 1);
    assert_eq!(t.anchor.get(), 0);
    // Undo: the merged cell gives way to the cells it was made of
    ipynb_select_undo_delete(&t);
    assert_calls("status(Modified,0) rebuild(0)");
    assert_eq!(t.doc.borrow().n_cells(), 3);
    assert_eq!(t.doc.borrow().source(2)[..], b"d"[..]);
    done(&t, &win);
}

fn head() {
    if no_display() {
        return;
    }
    let (t, win) = select_tab();
    let head = head_of(&t, 2);
    ipynb_select_add_head(&t, 2, head.upcast_ref());
    press(&click_of(&head, BUTTON_PRIMARY as i32), 1, 2.0, 2.0);
    assert_calls("focus(2,0)");
    done(&t, &win);
}
