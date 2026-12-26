//! workspace_menu: the popover built on the map (items, the Alt+- hint on
//! the current workspace only, Close Workspace insensitive with one
//! workspace), nothing for an index out of range, Save as Bookmark…
//! emitting AppEvent::SaveWorkspaceBookmark with requests.session_save set,
//! Close Workspace calling close after the popover is gone (not when the
//! workspace went meanwhile), the popover unparented once closed. Needs a
//! display: skipped without one.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::gui::{all_of, click, find, first, has_class, is, label_text, last, next, sensitive, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{gdk, Button};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::workspace::workspace_menu::workspace_menu_popup;
use std::cell::Cell;

pub const SUITE: Suite = Suite {
    name: "workspace_menu",
    display: true,
    init: Some(|| setenv("LANGUAGE", "C")),
    cases: &[
        ("built", built),
        ("other_and_single", other_and_single),
        ("out_of_range", out_of_range),
        ("save", save),
        ("close", close),
    ],
    fini: None,
};

thread_local! {
    static SAVES: Cell<i32> = const { Cell::new(0) };
    static CLOSES: Cell<i32> = const { Cell::new(0) };
    static CLOSED_IDX: Cell<i32> = const { Cell::new(0) };
}

fn on_save(_app: App) {
    SAVES.set(SAVES.get() + 1);
}

fn on_close(_app: App, idx: i32) {
    CLOSES.set(CLOSES.get() + 1);
    CLOSED_IDX.set(idx);
}

/// The menu open over the map
fn popover_of(f: &Fixture) -> Option<gtk4::Popover> {
    find(&f.map)
}

/// The item buttons of the popover's box, in order
fn item(f: &Fixture, n: usize) -> Button {
    let menu = popover_of(f).expect("the menu");
    all_of::<Button>(menu.child().unwrap()).swap_remove(n)
}

fn item_text(btn: &Button) -> String {
    label_text(first(btn.child().unwrap()))
}

fn item_hint(btn: &Button) -> Option<String> {
    let row = btn.child().unwrap();
    (last(&row) != first(&row)).then(|| label_text(last(&row)))
}

struct Fixture {
    app: App,
    win: gtk4::Window,
    map: gtk4::DrawingArea,
}

fn setup(workspaces: i32, current: i32) -> Fixture {
    SAVES.set(0);
    CLOSES.set(0);
    CLOSED_IDX.set(-1);
    let app = app_new();
    app.workspaces.count.set(workspaces);
    app.workspaces.current.set(current);
    app.requests.session_save.set(-1);
    app_events_subscribe(app, AppEvent::SaveWorkspaceBookmark, Some(on_save));
    let map = gtk4::DrawingArea::new();
    map.set_size_request(200, 30);
    Fixture { app, win: window(&map), map }
}

fn teardown(f: &Fixture) {
    if let Some(menu) = popover_of(f) {
        menu.popdown();
    }
    spin(50);
    f.win.destroy();
    spin(20);
    app_events_free(f.app);
}

fn popup(f: &Fixture, x: f64, y: f64, idx: i32) {
    workspace_menu_popup(f.app, &f.map, x, y, idx, on_close);
}

fn built() {
    if no_display() {
        return;
    }
    let f = setup(3, 1);
    popup(&f, 40.6, 12.2, 1);
    let pop = popover_of(&f).expect("the menu");
    assert!(pop.get_visible());
    assert!(!pop.has_arrow());
    assert_eq!(pop.position(), gtk4::PositionType::Bottom);
    assert_eq!(pop.halign(), gtk4::Align::Start);
    assert_eq!(pop.pointing_to(), (true, gdk::Rectangle::new(40, 12, 1, 1)));
    let (save, rm) = (item(&f, 0), item(&f, 1));
    assert_eq!(item_text(&save), "Save as Bookmark…");
    assert_eq!(item_hint(&save), None);
    assert!(sensitive(&save));
    assert!(!save.has_frame());
    assert_eq!(item_text(&rm), "Close Workspace");
    assert_eq!(item_hint(&rm).as_deref(), Some("Alt+-"));
    assert!(has_class(last(rm.child().unwrap()), "dim-label"));
    assert!(sensitive(&rm));
    let sep = next(&save);
    assert!(is::<gtk4::Separator>(&sep));
    assert_eq!((sep.margin_top(), sep.margin_bottom()), (3, 3));
    teardown(&f);
}

fn other_and_single() {
    if no_display() {
        return;
    }
    let f = setup(3, 0);
    popup(&f, 5.0, 5.0, 2);
    assert_eq!(item_hint(&item(&f, 1)), None); // not the current workspace: no key
    teardown(&f);
    let f = setup(1, 0);
    popup(&f, 5.0, 5.0, 0);
    assert!(!sensitive(item(&f, 1))); // the last one stays
    assert!(sensitive(item(&f, 0)));
    teardown(&f);
}

fn out_of_range() {
    if no_display() {
        return;
    }
    let f = setup(2, 0);
    popup(&f, 5.0, 5.0, 2);
    popup(&f, 5.0, 5.0, -1);
    assert!(popover_of(&f).is_none());
    teardown(&f);
}

fn save() {
    if no_display() {
        return;
    }
    let f = setup(3, 0);
    popup(&f, 5.0, 5.0, 2);
    let pop = popover_of(&f).unwrap();
    click(item(&f, 0));
    assert!(!pop.get_visible());
    assert_eq!(SAVES.get(), 0); // after the popover is gone
    spin(100);
    assert_eq!(SAVES.get(), 1);
    assert_eq!(f.app.requests.session_save.get(), 2);
    assert_eq!(CLOSES.get(), 0);
    assert!(popover_of(&f).is_none()); // unparented once closed
    teardown(&f);
}

fn close() {
    if no_display() {
        return;
    }
    let f = setup(3, 0);
    popup(&f, 5.0, 5.0, 1);
    click(item(&f, 1));
    assert_eq!(CLOSES.get(), 0);
    spin(100);
    assert_eq!(CLOSES.get(), 1);
    assert_eq!(CLOSED_IDX.get(), 1);
    assert_eq!(SAVES.get(), 0);
    assert_eq!(f.app.requests.session_save.get(), -1);
    // The workspace went before the action ran: nothing
    popup(&f, 5.0, 5.0, 2);
    click(item(&f, 1));
    f.app.workspaces.count.set(2);
    spin(100);
    assert_eq!(CLOSES.get(), 1);
    popup(&f, 5.0, 5.0, 1);
    click(item(&f, 0));
    f.app.workspaces.count.set(1);
    spin(100);
    assert_eq!(SAVES.get(), 0);
    teardown(&f);
}
