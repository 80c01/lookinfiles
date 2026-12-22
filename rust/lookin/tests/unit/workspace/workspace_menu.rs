//! workspace_menu: the popover built on the map (items, the Alt+- hint on
//! the current workspace only, Close Workspace insensitive with one
//! workspace), nothing for an index out of range, Save as Bookmark…
//! emitting APP_EVENT_SAVE_WORKSPACE_BOOKMARK with session_save_ws set,
//! Close Workspace calling close after the popover is gone (not when the
//! workspace went meanwhile), the popover unparented once closed. Needs a
//! display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::app::app_new;
use crate::support::display::{no_display, window};
use crate::support::widget_tree::is_type;
use crate::support::{borrowed, iterate, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::AppData;
use lookin::workspace::workspace_menu::workspace_menu_popup;
use std::cell::Cell;
use std::ffi::c_int;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use lookin::core::app_events::APP_EVENT_SAVE_WORKSPACE_BOOKMARK;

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
    static CLOSED_IDX: Cell<c_int> = const { Cell::new(0) };
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn on_save(_app: App) {
    SAVES.set(SAVES.get() + 1);
}

fn on_close(_app: *mut AppData, idx: c_int) {
    CLOSES.set(CLOSES.get() + 1);
    CLOSED_IDX.set(idx);
}

fn popover_of(map: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the live map and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(map);
        while !c.is_null() {
            if is_type(c, g::gtk_popover_get_type()) {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The item buttons of the popover's box, in order
fn item(popover: *mut GtkWidget, n: i32) -> *mut GtkWidget {
    let mut n = n;
    // SAFETY: the live popover and its widgets
    unsafe {
        let bx = g::gtk_popover_get_child(popover.cast());
        let mut c = g::gtk_widget_get_first_child(bx);
        while !c.is_null() {
            if is_type(c, g::gtk_button_get_type()) {
                if n == 0 {
                    return c;
                }
                n -= 1;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn label(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())).map(str::to_string) }
}

fn item_text(btn: *mut GtkWidget) -> Option<String> {
    // SAFETY: an item button and its row
    unsafe { label(g::gtk_widget_get_first_child(g::gtk_button_get_child(btn.cast()))) }
}

fn item_hint(btn: *mut GtkWidget) -> Option<String> {
    // SAFETY: an item button and its row
    unsafe {
        let row = g::gtk_button_get_child(btn.cast());
        let last = g::gtk_widget_get_last_child(row);
        if last == g::gtk_widget_get_first_child(row) {
            None
        } else {
            label(last)
        }
    }
}

struct Fixture {
    app: *mut AppData,
    win: *mut GtkWidget,
    map: *mut GtkWidget,
}

fn setup(workspaces: c_int, current: c_int) -> Fixture {
    SAVES.set(0);
    CLOSES.set(0);
    CLOSED_IDX.set(-1);
    let app = app_new();
    // SAFETY: GTK initialized; a zeroed AppData given its workspaces
    unsafe {
        (*app).num_workspaces.set(workspaces);
        (*app).current_ws.set(current);
        (*app).session_save_ws.set(-1);
        app_events_subscribe(app_static(app), APP_EVENT_SAVE_WORKSPACE_BOOKMARK, Some(on_save));
        let map = g::gtk_drawing_area_new();
        g::gtk_widget_set_size_request(map, 200, 30);
        let win = window(map);
        Fixture { app, win, map }
    }
}

fn teardown(f: &Fixture) {
    let pop = popover_of(f.map);
    if !pop.is_null() {
        // SAFETY: the live popover
        unsafe { g::gtk_popover_popdown(pop.cast()) };
    }
    spin(50);
    // SAFETY: the fixture's window and AppData
    unsafe {
        g::gtk_window_destroy(f.win.cast());
        spin(20);
        app_events_free(app_static(f.app));
    }
}

fn popup(f: &Fixture, x: f64, y: f64, idx: c_int) {
    workspace_menu_popup(f.app, &map_of(f), x, y, idx, on_close);
}

/// The fixture's map, as a widget
fn map_of(f: &Fixture) -> gtk4::Widget {
    // SAFETY: the fixture's live map
    unsafe { gtk4::glib::translate::from_glib_none(f.map) }
}

fn click(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { glib::gobject_ffi::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn built() {
    if no_display() {
        return;
    }
    let f = setup(3, 1);
    popup(&f, 40.6, 12.2, 1);
    let pop = popover_of(f.map);
    assert!(!pop.is_null());
    // SAFETY: the live popover and its widgets
    unsafe {
        assert!(g::gtk_widget_get_visible(pop) != 0);
        assert!(g::gtk_popover_get_has_arrow(pop.cast()) == 0);
        assert_eq!(g::gtk_popover_get_position(pop.cast()), g::GTK_POS_BOTTOM);
        assert_eq!(g::gtk_widget_get_halign(pop), g::GTK_ALIGN_START);
        let mut r: gtk4::gdk::ffi::GdkRectangle = std::mem::zeroed();
        assert!(g::gtk_popover_get_pointing_to(pop.cast(), &mut r) != 0);
        assert_eq!(r.x, 40);
        assert_eq!(r.y, 12);
        assert_eq!(r.width, 1);
        assert_eq!(r.height, 1);
        let save = item(pop, 0);
        let rm = item(pop, 1);
        assert_eq!(item_text(save).as_deref(), Some("Save as Bookmark…"));
        assert_eq!(item_hint(save), None);
        assert!(sensitive(save));
        assert!(g::gtk_button_get_has_frame(save.cast()) == 0);
        assert_eq!(item_text(rm).as_deref(), Some("Close Workspace"));
        assert_eq!(item_hint(rm).as_deref(), Some("Alt+-"));
        let hint = g::gtk_widget_get_last_child(g::gtk_button_get_child(rm.cast()));
        assert!(g::gtk_widget_has_css_class(hint, c"dim-label".as_ptr()) != 0);
        assert!(sensitive(rm));
        let sep = g::gtk_widget_get_next_sibling(save);
        assert!(is_type(sep, g::gtk_separator_get_type()));
        assert_eq!(g::gtk_widget_get_margin_top(sep), 3);
        assert_eq!(g::gtk_widget_get_margin_bottom(sep), 3);
    }
    teardown(&f);
}

fn other_and_single() {
    if no_display() {
        return;
    }
    let f = setup(3, 0);
    popup(&f, 5.0, 5.0, 2);
    let pop = popover_of(f.map);
    assert_eq!(item_hint(item(pop, 1)), None); // not the current workspace: no key
    teardown(&f);
    let f = setup(1, 0);
    popup(&f, 5.0, 5.0, 0);
    let pop = popover_of(f.map);
    assert!(!sensitive(item(pop, 1))); // the last one stays
    assert!(sensitive(item(pop, 0)));
    teardown(&f);
}

fn out_of_range() {
    if no_display() {
        return;
    }
    let f = setup(2, 0);
    popup(&f, 5.0, 5.0, 2);
    popup(&f, 5.0, 5.0, -1);
    // NULL is allowed for the app (the map is a widget)
    workspace_menu_popup(null_mut(), &map_of(&f), 5.0, 5.0, 0, on_close);
    assert!(popover_of(f.map).is_null());
    teardown(&f);
}

fn save() {
    if no_display() {
        return;
    }
    let f = setup(3, 0);
    popup(&f, 5.0, 5.0, 2);
    let pop = popover_of(f.map);
    click(item(pop, 0));
    // SAFETY: the popover is still referenced by its map
    assert!(unsafe { g::gtk_widget_get_visible(pop) } == 0);
    assert_eq!(SAVES.get(), 0); // after the popover is gone
    spin(100);
    assert_eq!(SAVES.get(), 1);
    // SAFETY: the fixture's AppData
    assert_eq!(unsafe { (*f.app).session_save_ws.get() }, 2);
    assert_eq!(CLOSES.get(), 0);
    assert!(popover_of(f.map).is_null()); // unparented once closed
    teardown(&f);
}

fn close() {
    if no_display() {
        return;
    }
    let f = setup(3, 0);
    popup(&f, 5.0, 5.0, 1);
    click(item(popover_of(f.map), 1));
    assert_eq!(CLOSES.get(), 0);
    spin(100);
    assert_eq!(CLOSES.get(), 1);
    assert_eq!(CLOSED_IDX.get(), 1);
    assert_eq!(SAVES.get(), 0);
    // SAFETY: the fixture's AppData
    assert_eq!(unsafe { (*f.app).session_save_ws.get() }, -1);
    // The workspace went before the action ran: nothing
    popup(&f, 5.0, 5.0, 2);
    click(item(popover_of(f.map), 1));
    // SAFETY: the fixture's AppData
    unsafe { (*f.app).num_workspaces.set(2) };
    spin(100);
    assert_eq!(CLOSES.get(), 1);
    popup(&f, 5.0, 5.0, 1);
    click(item(popover_of(f.map), 0));
    // SAFETY: the fixture's AppData
    unsafe { (*f.app).num_workspaces.set(1) };
    spin(100);
    assert_eq!(SAVES.get(), 0);
    teardown(&f);
}
