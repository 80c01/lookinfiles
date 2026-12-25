//! editor_swap: the side of the current workspace (none out of range), the
//! paned's children put in that order, a toggle flipping the side, holding
//! the layout and emitting its events, the direction towards the preview.

use crate::support::raw_slots::SetPtr;
use lookin::core::app_types::App;
use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::widget_tree::{sink, unref};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::*;
use lookin::editor::editor_defs::{EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT};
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
    paned: *mut GtkWidget,
    viewer: *mut GtkWidget,
    editor: *mut GtkWidget,
}

impl Fixture {
    fn new() -> Fixture {
        let app = app_new();
        // SAFETY: a zeroed AppData, GTK started
        unsafe {
            (*app).num_workspaces.set(2);
            (*app).current_ws.set(0);
            let paned = sink(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
            let viewer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            let editor = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_paned_set_start_child(paned.cast(), viewer);
            g::gtk_paned_set_end_child(paned.cast(), editor);
            (*app).editor_paned.set_ptr(paned);
            (*app).viewer_box.set_ptr(viewer);
            (*app).editor_box.set_ptr(editor);
            Fixture { app, paned, viewer, editor }
        }
    }

    fn start(&self) -> *mut GtkWidget {
        // SAFETY: the fixture's paned
        unsafe { g::gtk_paned_get_start_child(self.paned.cast()) }
    }

    fn end(&self) -> *mut GtkWidget {
        // SAFETY: the fixture's paned
        unsafe { g::gtk_paned_get_end_child(self.paned.cast()) }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unref(self.paned);
        app_events_free(self.app);
    }
}

fn is_active(app: App) -> bool {
    editor_swap_active(app) != 0
}

fn side(app: App) -> i32 {
    editor_swap_preview_side(app)
}

fn place_(app: App) {
    editor_swap_place(app);
}

fn toggle_(app: App) {
    editor_swap_flip(app);
}

fn held(app: App) -> bool {
    app_layout_held(app) != 0
}

fn active() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    assert!(!is_active(app));
    app.workspaces[1].editor_first.set(true);
    assert!(!is_active(app));
    (*app).current_ws.set(1);
    assert!(is_active(app));
    assert_eq!(side(app), EDITOR_MOVE_RIGHT);
    app.workspaces[2].editor_first.set(true); // past the last one
    (*app).current_ws.set(2); // out of range
    assert!(!is_active(app));
    assert_eq!(side(app), EDITOR_MOVE_LEFT);
    (*app).current_ws.set(-1);
    assert!(!is_active(app));
}

fn place() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    app.workspaces[0].editor_first.set(true);
    place_(app);
    assert_eq!(f.start(), f.editor);
    assert_eq!(f.end(), f.viewer);
    // Already in order: kept
    place_(app);
    assert_eq!(f.start(), f.editor);
    app.workspaces[0].editor_first.set(false);
    place_(app);
    assert_eq!(f.start(), f.viewer);
    assert_eq!(f.end(), f.editor);
    // Without the editor box: nothing moves
    app.workspaces[0].editor_first.set(true);
    (*app).editor_box.clear();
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
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
    toggle_(app);
    assert!(app.workspaces[0].editor_first.get());
    assert!(!app.workspaces[1].editor_first.get());
    assert_eq!(f.start(), f.editor);
    assert_eq!(events(), "layout chrome rebuilt ");
    assert!(held(app));
    app_layout_release(app);
    events_clear();
    toggle_(app);
    assert!(!app.workspaces[0].editor_first.get());
    assert_eq!(f.start(), f.viewer);
    assert_eq!(events(), "layout chrome rebuilt ");
    // No current workspace: nothing
    events_clear();
    app_layout_release(app);
    (*app).current_ws.set(5);
    toggle_(app);
    assert_eq!(events(), "");
    assert!(!held(app));
}
