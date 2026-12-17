//! editor_swap: the side of the current workspace (none out of range), the
//! paned's children put in that order, a toggle flipping the side, holding
//! the layout and emitting its events, the direction towards the preview.

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::widget_tree::{sink, unref};
use crate::support::{setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::*;
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT};
use lookin::editor::editor_swap::*;
use std::cell::RefCell;
use std::ptr::null_mut;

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

unsafe extern "C" fn on_chrome(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push_str("chrome "));
}

unsafe extern "C" fn on_layout(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push_str("layout "));
}

unsafe extern "C" fn on_rebuilt(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push_str("rebuilt "));
}

struct Fixture {
    app: *mut AppData,
    paned: *mut GtkWidget,
    viewer: *mut GtkWidget,
    editor: *mut GtkWidget,
}

impl Fixture {
    fn new() -> Fixture {
        let app = app_new();
        // SAFETY: a zeroed AppData, GTK started
        unsafe {
            (*app).num_workspaces = 2;
            (*app).current_ws = 0;
            let paned = sink(g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL));
            let viewer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            let editor = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_paned_set_start_child(paned.cast(), viewer);
            g::gtk_paned_set_end_child(paned.cast(), editor);
            (*app).editor_paned = paned;
            (*app).viewer_box = viewer;
            (*app).editor_box = editor;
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
        // SAFETY: the fixture's AppData, freed once
        unsafe {
            app_events_free(self.app);
            glib::ffi::g_free(self.app.cast());
        }
    }
}

fn is_active(app: *mut AppData) -> bool {
    // SAFETY: NULL or a live AppData
    unsafe { editor_swap_active(app) != 0 }
}

fn side(app: *mut AppData) -> i32 {
    // SAFETY: NULL or a live AppData
    unsafe { editor_swap_preview_side(app) }
}

fn place_(app: *mut AppData) {
    // SAFETY: NULL or a live AppData
    unsafe { editor_swap_place(app) };
}

fn toggle_(app: *mut AppData) {
    // SAFETY: NULL or a live AppData
    unsafe { editor_swap_toggle(app) };
}

fn held(app: *mut AppData) -> bool {
    // SAFETY: a live AppData
    unsafe { app_layout_held(app) != 0 }
}

fn active() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    assert!(!is_active(null_mut()));
    assert!(!is_active(app));
    // SAFETY: the fixture's AppData
    unsafe {
        (&mut (*app).workspaces)[1].editor_first = 1;
        assert!(!is_active(app));
        (*app).current_ws = 1;
        assert!(is_active(app));
        assert_eq!(side(app), EDITOR_MOVE_RIGHT);
        (&mut (*app).workspaces)[2].editor_first = 1; // past the last one
        (*app).current_ws = 2; // out of range
        assert!(!is_active(app));
        assert_eq!(side(app), EDITOR_MOVE_LEFT);
        (*app).current_ws = -1;
        assert!(!is_active(app));
    }
    assert_eq!(side(null_mut()), EDITOR_MOVE_LEFT);
}

fn place() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    // SAFETY: the fixture's AppData
    unsafe {
        (&mut (*app).workspaces)[0].editor_first = 1;
        place_(app);
        assert_eq!(f.start(), f.editor);
        assert_eq!(f.end(), f.viewer);
        // Already in order: kept
        place_(app);
        assert_eq!(f.start(), f.editor);
        (&mut (*app).workspaces)[0].editor_first = 0;
        place_(app);
        assert_eq!(f.start(), f.viewer);
        assert_eq!(f.end(), f.editor);
        // Without the editor box: nothing moves
        (&mut (*app).workspaces)[0].editor_first = 1;
        (*app).editor_box = null_mut();
        place_(app);
        assert_eq!(f.start(), f.viewer);
    }
    place_(null_mut());
}

fn toggle() {
    if no_display() {
        return;
    }
    let f = Fixture::new();
    let app = f.app;
    events_clear();
    // SAFETY: the fixture's AppData
    unsafe {
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        toggle_(app);
        assert_ne!((&mut (*app).workspaces)[0].editor_first, 0);
        assert_eq!((&mut (*app).workspaces)[1].editor_first, 0);
        assert_eq!(f.start(), f.editor);
        assert_eq!(events(), "layout chrome rebuilt ");
        assert!(held(app));
        app_layout_release(app);
        events_clear();
        toggle_(app);
        assert_eq!((&mut (*app).workspaces)[0].editor_first, 0);
        assert_eq!(f.start(), f.viewer);
        assert_eq!(events(), "layout chrome rebuilt ");
        // No current workspace: nothing
        events_clear();
        app_layout_release(app);
        (*app).current_ws = 5;
        toggle_(app);
        assert_eq!(events(), "");
        assert!(!held(app));
    }
    toggle_(null_mut());
}
