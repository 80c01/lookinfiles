//! editor_swap: the side of the current workspace (none out of range), the
//! paned's children put in that order, a toggle flipping the side, holding
//! the layout and emitting its events, the direction towards the preview.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Orientation, Paned, Widget};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::*;
use lookin::core::app_types::App;
use lookin::editor::editor_defs::EditorMoveDirection;
use lookin::editor::editor_swap::*;
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "editor_swap",
    display: true,
    cases: &[("active", active), ("place", place), ("toggle", toggle)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn events() -> String {
    EVENTS.with_borrow(String::clone)
}

fn events_clear() {
    EVENTS.with_borrow_mut(String::clear);
}

fn on_chrome(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("chrome "));
}

fn on_layout(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("layout "));
}

fn on_rebuilt(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("rebuilt "));
}

struct Fixture {
    app: App,
    paned: Paned,
    viewer: Option<Widget>,
    editor: Option<Widget>,
}

impl Fixture {
    fn new() -> Fixture {
        let app = app_new();
        app.workspaces.count.set(2);
        app.workspaces.current.set(0);
        let paned = Paned::new(Orientation::Horizontal);
        let side = || Some(gtk4::Box::new(Orientation::Vertical, 0).upcast::<Widget>());
        let (viewer, editor) = (side(), side());
        paned.set_start_child(viewer.as_ref());
        paned.set_end_child(editor.as_ref());
        app.editors.paned.set(Some(&paned));
        app.preview.panel.set(viewer.as_ref());
        app.editors.panel.set(editor.as_ref());
        Fixture { app, paned, viewer, editor }
    }

    fn start(&self) -> Option<Widget> {
        self.paned.start_child()
    }

    fn end(&self) -> Option<Widget> {
        self.paned.end_child()
    }
}

fn is_active(app: App) -> bool {
    editor_swap_active(app)
}

fn side(app: App) -> EditorMoveDirection {
    editor_swap_preview_side(app)
}

fn place_(app: App) {
    editor_swap_place(app);
}

fn toggle_(app: App) {
    editor_swap_flip(app);
}

fn held(app: App) -> bool {
    app_layout_held(app)
}

fn active() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    assert!(!is_active(app));
    app.workspaces.layouts[1].editor_first.set(true);
    assert!(!is_active(app));
    app.workspaces.current.set(1);
    assert!(is_active(app));
    assert_eq!(side(app), EditorMoveDirection::Right);
    app.workspaces.layouts[2].editor_first.set(true); // past the last one
    app.workspaces.current.set(2); // out of range
    assert!(!is_active(app));
    assert_eq!(side(app), EditorMoveDirection::Left);
    app.workspaces.current.set(-1);
    assert!(!is_active(app));
}

fn place() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    app.workspaces.layouts[0].editor_first.set(true);
    place_(app);
    assert_eq!(f.start(), f.editor);
    assert_eq!(f.end(), f.viewer);
    // Already in order: kept
    place_(app);
    assert_eq!(f.start(), f.editor);
    app.workspaces.layouts[0].editor_first.set(false);
    place_(app);
    assert_eq!(f.start(), f.viewer);
    assert_eq!(f.end(), f.editor);
    // Without the editor box: nothing moves
    app.workspaces.layouts[0].editor_first.set(true);
    app.editors.panel.clear();
    place_(app);
    assert_eq!(f.start(), f.viewer);
}

fn toggle() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    events_clear();
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    toggle_(app);
    assert!(app.workspaces.layouts[0].editor_first.get());
    assert!(!app.workspaces.layouts[1].editor_first.get());
    assert_eq!(f.start(), f.editor);
    assert_eq!(events(), "layout chrome rebuilt ");
    assert!(held(app));
    app_layout_release(app);
    events_clear();
    toggle_(app);
    assert!(!app.workspaces.layouts[0].editor_first.get());
    assert_eq!(f.start(), f.viewer);
    assert_eq!(events(), "layout chrome rebuilt ");
    // No current workspace: nothing
    events_clear();
    app_layout_release(app);
    app.workspaces.current.set(5);
    toggle_(app);
    assert_eq!(events(), "");
    assert!(!held(app));
}
