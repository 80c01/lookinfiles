//! canvas_menu: the right click on the page (claimed) opens a menu on the
//! page root at that place with Paste (sensitive when there is something to
//! paste); Paste pastes there (zoomed too); the menu goes once closed;
//! nothing pasted on a page closed at the click; no menu on a closed page
//! or one with no note.

use crate::support::canvas_page_test::{
    page_test_close, page_test_doc, page_test_has_monitor, page_test_open, page_test_run, PageTest,
};
use crate::support::display::no_display;
use crate::support::gui::{self, children, click, controllers, find, focus, has_class, label_text, next, parent, to};
use crate::support::{setenv, skip, Suite};
use gtk4::gdk::prelude::*;
use gtk4::gdk::{ContentProvider, Rectangle, BUTTON_SECONDARY};
use gtk4::graphene::Point;
use gtk4::prelude::*;
use gtk4::{
    Align, Button, EventSequenceState, Fixed, Gesture, GestureClick, Label, Orientation, Popover, PositionType, Widget,
};
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_doc::*;
use lookin::test_hooks;
use std::cell::RefCell;

pub const SUITE: Suite =
    Suite { name: "canvas_menu", display: true, cases: &[("menu", menu)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
    test_hooks::GESTURE_SET_STATE.set(Some(wrap_gesture_set_state));
}

// The states set on gestures (the hook of gtk_gesture_set_state()): a
// press made by hand has no sequence to set
thread_local! {
    static STATE_SET: RefCell<Option<(Gesture, EventSequenceState)>> = const { RefCell::new(None) };
}

fn wrap_gesture_set_state(gesture: &Gesture, state: EventSequenceState) -> bool {
    STATE_SET.set(Some((gesture.clone(), state)));
    gesture.set_state(state)
}

fn surface(t: &PageTest) -> &Fixed {
    t.page.surface()
}

fn root(t: &PageTest) -> Widget {
    t.page.root().expect("a page root")
}

/// The right click gesture of the surface
fn right_click(t: &PageTest) -> GestureClick {
    let mut clicks = controllers::<GestureClick>(surface(t));
    clicks.retain(|c| c.button() == BUTTON_SECONDARY);
    assert_eq!(clicks.len(), 1);
    clicks.remove(0)
}

fn popovers(t: &PageTest) -> Vec<Popover> {
    children(root(t)).into_iter().filter_map(|w| w.downcast().ok()).collect()
}

fn n_popovers(t: &PageTest) -> usize {
    popovers(t).len()
}

#[track_caller]
fn popover(t: &PageTest) -> Popover {
    popovers(t).into_iter().next().expect("a menu")
}

fn press(t: &PageTest, x: f64, y: f64) {
    // A window with no focus at all makes GTK's popover warn when shown
    if focus(&t.win).is_none() {
        surface(t).grab_focus();
    }
    assert!(focus(&t.win).is_some());
    STATE_SET.set(None);
    gui::press(&right_click(t), 1, x, y);
    page_test_run(50);
}

fn close_menu(t: &PageTest) {
    popover(t).popdown();
    page_test_run(100);
    assert_eq!(n_popovers(t), 0);
}

#[track_caller]
fn button_of(pop: &Popover) -> Button {
    find(pop).expect("a button")
}

/// The place (x, y) of the surface on the page root, and where pop points
fn pointing(t: &PageTest, pop: &Popover, x: f32, y: f32) -> (Point, Rectangle) {
    let on_root = surface(t).compute_point(&root(t), &Point::new(x, y)).expect("a place");
    let (set, r) = pop.pointing_to();
    assert!(set);
    (on_root, r)
}

fn doc_blocks(t: &PageTest) -> (usize, Vec<(BlockKind, i32, i32, Option<String>)>) {
    let doc = page_test_doc(t);
    // (a shape without a label has no text)
    let b: Vec<_> = doc
        .blocks
        .iter()
        .map(|b| (b.kind, b.x, b.y, (b.kind == BlockKind::Text || !b.text.is_empty()).then(|| b.text.clone())))
        .collect();
    (b.len(), b)
}

fn menu() {
    if no_display() {
        return;
    }
    let mut doc = CanvasDoc::new();
    doc.add_shape(100, 100, 50, 50, ShapeKind::Rect);
    let t = page_test_open(doc);
    // GTK 4.14 under Xvfb (GitHub CI) lays this popover out on no monitor
    // and fails a GDK assertion; 4.18 does not
    if !page_test_has_monitor(&t) || gtk4::minor_version() < 18 {
        skip("GTK older than 4.18, or the window is on no monitor");
        page_test_close(t);
        return;
    }
    let p = &*t.page;
    let clip = root(&t).clipboard();
    clip.set_content(None::<&ContentProvider>).unwrap();
    assert_eq!(n_popovers(&t), 0);
    // Nothing to paste: Paste greyed
    press(&t, 200.6, 150.4);
    assert_eq!(n_popovers(&t), 1);
    let pop = &popover(&t);
    assert!(pop.get_visible());
    assert!(!pop.has_arrow());
    assert_eq!(pop.position(), PositionType::Bottom);
    assert_eq!(pop.halign(), Align::Start);
    // The press claimed
    assert!(STATE_SET.take() == Some((right_click(&t).upcast(), EventSequenceState::Claimed)));
    // A column of items
    let column: gtk4::Box = to(pop.child().unwrap());
    assert_eq!(column.orientation(), Orientation::Vertical);
    assert_eq!(column.spacing(), 0);
    // Pointing at the place, on the page root
    let (on_root, r) = pointing(&t, pop, 200.6, 150.4);
    assert_eq!(r.x(), on_root.x() as i32);
    assert_eq!(r.y(), on_root.y() as i32);
    assert_eq!(r.width(), 1);
    assert_eq!(r.height(), 1);
    let btn = button_of(pop);
    assert!(!btn.get_sensitive());
    assert!(!btn.has_frame());
    let label: Label = find(&btn).unwrap();
    assert_eq!(label.text(), "Paste");
    assert!(label.hexpands());
    assert_eq!(label.xalign(), 0.0);
    assert_eq!(to::<gtk4::Box>(parent(&label)).spacing(), 24);
    let key = next(&label);
    assert_eq!(label_text(&key), "Ctrl+V");
    assert!(has_class(&key, "dim-label"));
    // Closed: taken off the page
    close_menu(&t);
    // Text to paste: Paste makes a text box at the place
    clip.set_text("from the menu");
    press(&t, 300.9, 220.2);
    let btn = button_of(&popover(&t));
    assert!(btn.get_sensitive());
    click(&btn);
    page_test_run(300);
    assert_eq!(n_popovers(&t), 0);
    let (n, b) = doc_blocks(&t);
    assert_eq!(n, 2);
    assert_eq!(b[1], (BlockKind::Text, 300, 220, Some("from the menu".to_string())));
    // Zoomed: the place on the root follows the scale
    p.ui().viewport.zoom_step(2);
    page_test_run(100);
    press(&t, 100.0, 80.0);
    let pop = &popover(&t);
    let (on_root, r) = pointing(&t, pop, 100.0, 80.0);
    assert_eq!(r.x(), on_root.x() as i32);
    assert_eq!(r.y(), on_root.y() as i32);
    // Paste there: at the place on the page, not on the root
    click(button_of(pop));
    page_test_run(300);
    let (n, b) = doc_blocks(&t);
    assert_eq!(n, 3);
    assert_eq!(b[2].1, 100);
    assert_eq!(b[2].2, 80);
    press(&t, 100.0, 80.0);
    let pop = &popover(&t);
    // Paste on a page closed at the click (open again before the read):
    // nothing
    let btn = button_of(pop);
    p.closed.set(true);
    click(&btn);
    p.closed.set(false);
    page_test_run(300);
    assert_eq!(n_popovers(&t), 0);
    assert_eq!(doc_blocks(&t).0, 3);
    // A closed page, or one with no note: no menu
    p.closed.set(true);
    press(&t, 100.0, 100.0);
    p.closed.set(false);
    assert_eq!(n_popovers(&t), 0);
    assert!(STATE_SET.take().is_none());
    let dir = p.dir.borrow_mut().take();
    press(&t, 100.0, 100.0);
    *p.dir.borrow_mut() = dir;
    assert_eq!(n_popovers(&t), 0);
    page_test_close(t);
}
