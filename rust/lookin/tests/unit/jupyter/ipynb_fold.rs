//! ipynb_fold: folding over a tab made by hand (support/ipynb_test_tab.rs,
//! the effects of the tab's functions logged): sections under headings
//! (folded and unfolded by the arrow, the note, cycle_all, reveal; the
//! current cell moved to the heading; step over hidden cells), the code of
//! a cell folded to its first line (the focus going to the note and back),
//! the outputs folded under their head; the flags kept in the notebook,
//! which is marked changed. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{
    all_of, child, click, controllers, emit, has_class, label_text, parent, same, tooltip, visible,
};
use crate::support::ipynb_test_tab::{cell_of, head_of, spin, tab, take_calls, view_of};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Button, EventControllerFocus, Image, Label, Orientation, Widget, Window};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "ipynb_fold",
    display: true,
    init: Some(init),
    cases: &[("sections", sections), ("source", source), ("outputs", outputs)],
    ..Suite::BASE
};

// Of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{CellFlag, CellKind};

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

const DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# A\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [], \"source\": [\"\\n\", \"  \\n\", \"first\\n\", \"second\\n\", \"third\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## B\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"one\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# C\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": []}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

/// The outputs of the code cell at index i
fn outputs_of(t: &IpynbTab, i: u32) -> Widget {
    let area = cell_of(t, i).last_child().expect("an area");
    area.last_child().expect("the outputs")
}

/// The tab's cells built as the tab does: headings, code (2 outputs each)
fn fold_tab() -> (Rc<IpynbTab>, Window) {
    let (t, win) = tab(Some(DOC));
    for i in 0..t.views.len() {
        let (cell, head) = (cell_of(&t, i), head_of(&t, i));
        let markdown = t.doc.borrow().cell_type(i) == CellKind::Markdown;
        if markdown {
            t.add_heading_fold(i, &head, &cell);
        } else {
            t.add_source_fold(i, view_of(&t, i).upcast_ref(), &head, &cell);
            let out = gtk4::Box::new(Orientation::Vertical, 0);
            out.append(&Label::new(Some("out 1")));
            out.append(&Label::new(Some("out 2")));
            cell.append(&t.wrap_outputs(i, out.upcast_ref()));
            t.refresh_outputs_fold(i, 2);
        }
    }
    t.apply_fold();
    (t, win)
}

fn done(t: &IpynbTab, win: &Window) {
    t.save_source.remove();
    win.destroy();
}

/// The first button of w (or w) with class
#[track_caller]
fn find_class(w: impl AsRef<Widget>, class: &str) -> Button {
    all_of::<Button>(w).into_iter().find(|b| has_class(b, class)).expect("a button")
}

/// The icon of a button holding an image, or of an image
fn arrow_icon(arrow: impl AsRef<Widget>) -> String {
    all_of::<Image>(arrow)[0].icon_name().expect("an icon").into()
}

/// Which cells show, as 0 / 1
fn shown(t: &IpynbTab) -> String {
    (0..t.views.len()).map(|i| if visible(cell_of(t, i)) { '1' } else { '0' }).collect()
}

#[track_caller]
fn assert_shown(t: &IpynbTab, expected: &str) {
    assert_eq!(shown(t), expected);
}

fn flag(t: &IpynbTab, i: u32, f: CellFlag) -> bool {
    t.doc.borrow().cell_flag(i, f)
}

fn sections() {
    if no_display() {
        return;
    }
    let (t, win) = fold_tab();
    take_calls();
    assert_shown(&t, "111111");
    let arrow = find_class(head_of(&t, 0), "ipynb-fold");
    let note = find_class(cell_of(&t, 0), "ipynb-fold-note");
    assert!(visible(&arrow));
    assert_eq!(arrow_icon(&arrow), "pan-down-symbolic");
    assert_eq!(tooltip(&arrow).as_deref(), Some("Fold Section (Tab)"));
    assert!(!visible(&note));
    // Folded by its arrow: the section up to the next heading of its level,
    // the current cell in it moved to the heading
    RootExt::set_focus(&win, None::<&Widget>);
    t.current.set(2);
    click(&arrow);
    assert_calls("status(Modified,0) focus(0,0)");
    assert_shown(&t, "100011");
    assert!(flag(&t, 0, CellFlag::HeadingCollapsed));
    assert!(t.dirty.get());
    assert_eq!(arrow_icon(&arrow), "pan-end-symbolic");
    assert_eq!(tooltip(&arrow).as_deref(), Some("Unfold Section (Tab)"));
    assert!(visible(&note));
    assert_eq!(note.label().as_deref(), Some("3 cells hidden"));
    // Steps go over the hidden cells
    assert_eq!(t.step_section(0, 1), 4);
    assert_eq!(t.step_section(4, -1), 0);
    assert_eq!(t.step_section(5, 1), 5);
    // Unfolded by its note; a code cell has no section
    click(&note);
    assert_calls("status(Modified,0)");
    assert_shown(&t, "111111");
    t.toggle_section(1);
    assert_calls("");
    // A sub-section folded, then revealed by a cell in it
    t.toggle_section(2);
    assert_shown(&t, "111011");
    assert_eq!(find_class(cell_of(&t, 2), "ipynb-fold-note").label().as_deref(), Some("1 cell hidden"));
    take_calls();
    assert!(t.reveal_cell(3));
    assert_shown(&t, "111111");
    assert!(!t.reveal_cell(3));
    assert!(!t.reveal_cell(9));
    // Only the sections holding the cell unfolded
    t.toggle_section(2);
    t.toggle_section(4);
    assert_shown(&t, "111010");
    assert!(t.reveal_cell(5));
    assert_shown(&t, "111011");
    t.toggle_section(2);
    assert_shown(&t, "111111");
    // Every heading folded, then every one unfolded
    RootExt::set_focus(&win, None::<&Widget>);
    t.current.set(3);
    take_calls();
    t.cycle_folds();
    assert_shown(&t, "100010");
    assert_calls("status(Modified,0) focus(0,0)");
    t.cycle_folds();
    assert_shown(&t, "111111");
    assert!(!flag(&t, 4, CellFlag::HeadingCollapsed));
    take_calls();
    done(&t, &win);
}

fn source() {
    if no_display() {
        return;
    }
    let (t, win) = fold_tab();
    // Each code note tracked for the focus (IpynbTab::track_focus(): its
    // focus makes its cell the current one)
    assert_calls("");
    let current = t.current.get();
    for i in (1..6).step_by(2) {
        let n = find_class(cell_of(&t, i), "ipynb-src-note");
        for focus in controllers::<EventControllerFocus>(&n) {
            emit(&focus, "enter");
        }
        assert_eq!(t.current.get(), i);
    }
    t.current.set(current);
    take_calls();
    let view = view_of(&t, 1);
    let arrow = find_class(head_of(&t, 1), "ipynb-fold");
    let note = find_class(cell_of(&t, 1), "ipynb-src-note");
    assert_eq!(arrow_icon(&arrow), "pan-down-symbolic");
    assert_eq!(tooltip(&arrow).as_deref(), Some("Hide Code"));
    assert!(!visible(&note));
    assert!(t.source_fold_note(1).is_none());
    // Folded with the focus in the code: the focus goes to the note
    spin(50);
    view.grab_focus();
    assert!(view.has_focus());
    click(&arrow);
    assert_calls("focus(1,0) status(Modified,0) info"); // the note focused: the cell count shown again
    assert!(flag(&t, 1, CellFlag::SourceHidden));
    assert!(!visible(&view));
    assert!(t.source_fold_note(1).is_some_and(|n| same(&n, &note)));
    assert!(note.has_focus());
    assert_eq!(t.current.get(), 1); // the note tracked
    assert_eq!(arrow_icon(&arrow), "pan-end-symbolic");
    assert_eq!(tooltip(&arrow).as_deref(), Some("Show Code"));
    let row = note.child().unwrap();
    let (first, more) = (child(&row, 0), child(&row, 1));
    assert_eq!(label_text(&first), "first");
    assert_eq!(label_text(&more), "… 2 more lines");
    // One line, none
    t.doc.borrow_mut().set_source(1, b"\n  only\n\n");
    t.refresh_source_fold(1);
    assert_eq!(label_text(&first), "  only");
    assert_eq!(label_text(&more), "…");
    t.doc.borrow_mut().set_source(1, b" \n");
    t.refresh_source_fold(1);
    assert_eq!(label_text(&first), "");
    assert_eq!(label_text(&more), "(empty)");
    // Unfolded from the note: typing goes on in the code
    click(&note);
    assert_calls("status(Modified,0) focus(1,0)");
    assert!(visible(&view));
    assert!(!visible(&note));
    assert!(view.has_focus());
    // Folded by the notebook (as read): shown folded once refreshed
    t.doc.borrow_mut().set_cell_flag(3, CellFlag::SourceHidden, true);
    t.refresh_source_fold(3);
    assert!(t.source_fold_note(3).is_some());
    assert!(t.source_fold_note(0).is_none()); // a heading
    assert!(t.source_fold_note(9).is_none());
    done(&t, &win);
}

fn outputs() {
    if no_display() {
        return;
    }
    let (t, win) = fold_tab();
    take_calls();
    let area = &parent(outputs_of(&t, 1));
    let head = find_class(area, "ipynb-out-head");
    assert!(has_class(area, "ipynb-outputs"));
    assert!(has_class(outputs_of(&t, 1), "ipynb-out-box"));
    assert!(visible(area));
    let row = head.child().unwrap();
    let (arrow, prompt, note) = (child(&row, 0), child(&row, 1), child(&row, 2));
    assert_eq!(label_text(&prompt), "Out [3]:");
    assert_eq!(tooltip(&head).as_deref(), Some("Hide Outputs"));
    assert_eq!(arrow_icon(&arrow), "pan-down-symbolic");
    assert!(!visible(&note));
    // Folded by its head
    click(&head);
    assert_calls("status(Modified,0)");
    assert!(flag(&t, 1, CellFlag::OutputsHidden));
    assert!(!visible(outputs_of(&t, 1)));
    assert!(visible(&note));
    assert_eq!(label_text(&note), "2 outputs hidden");
    assert!(has_class(&head, "ipynb-folded"));
    assert_eq!(tooltip(&head).as_deref(), Some("Show Outputs"));
    assert_eq!(arrow_icon(&arrow), "pan-end-symbolic");
    t.refresh_outputs_fold(1, 1);
    assert_eq!(label_text(&note), "1 output hidden");
    // Unfolded: the count kept by the last refresh
    click(&head);
    assert!(visible(outputs_of(&t, 1)));
    assert!(!has_class(&head, "ipynb-folded"));
    // No outputs: no area; no execution count: Out:
    t.refresh_outputs_fold(1, 0);
    assert!(!visible(area));
    let head3 = find_class(parent(outputs_of(&t, 3)), "ipynb-out-head");
    let prompt3 = child(head3.child().unwrap(), 1);
    assert_eq!(label_text(&prompt3), "Out:");
    t.doc.borrow_mut().set_execution_count(3, Some(0));
    t.refresh_outputs_fold(3, 2);
    assert_eq!(label_text(&prompt3), "Out [0]:");
    take_calls();
    done(&t, &win);
}
