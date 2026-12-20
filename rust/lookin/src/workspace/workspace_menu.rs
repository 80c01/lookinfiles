//! The menu of the workspace map (see workspace/workspace_menu.rs): a
//! right click on a box of the top-bar workspace map offers Save as
//! Bookmark… (session_bookmark.rs) and Close Workspace.

use crate::core::app_events::{app_emit, APP_EVENT_SAVE_WORKSPACE_BOOKMARK};
use crate::core::app_types::AppData;
use crate::gettext::tr;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::c_int;
use std::rc::Rc;

/// The text of a translated message
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The number of workspaces (`app` the application)
fn num_workspaces(app: *mut AppData) -> c_int {
    // SAFETY: the application (step 6)
    unsafe { (*app).num_workspaces.get() }
}

/// Run an item's action: Save as Bookmark (save) or Close Workspace
fn run_action(app: *mut AppData, idx: c_int, save: bool, close: &dyn Fn(*mut AppData, c_int)) {
    if idx >= num_workspaces(app) {
        return;
    }
    if save {
        // SAFETY: the application (step 6)
        unsafe {
            (*app).session_save_ws.set(idx);
            app_emit(app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK);
        }
    } else {
        close(app, idx);
    }
}

fn add_item(bx: &gtk4::Box, popover: &gtk4::Popover, text: &str, hint: Option<&str>, sensitive: bool,
            action: impl Fn() + 'static) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);
    if let Some(hint) = hint {
        let key = gtk4::Label::new(Some(hint));
        key.add_css_class("dim-label");
        row.append(&key);
    }
    btn.set_child(Some(&row));
    btn.set_sensitive(sensitive);
    let action = Rc::new(action);
    btn.connect_clicked(glib::clone!(#[weak] popover, move |_| {
        popover.popdown();
        // Run after the popover is gone: both open dialogs or rebuild the map
        let action = action.clone();
        glib::idle_add_local_once(move || action());
    }));
    bx.append(&btn);
}

/// Pop the menu of workspace idx up at (x, y) of map; close is called for
/// Close Workspace (workspace_remove()); `app` NULL or the application's
/// data
pub fn workspace_menu_popup(app: *mut AppData, map: &impl IsA<gtk4::Widget>, x: f64, y: f64, idx: c_int,
                            close: impl Fn(*mut AppData, c_int) + 'static) {
    if app.is_null() || idx < 0 || idx >= num_workspaces(app) {
        return;
    }
    // SAFETY: the application (step 6)
    let current = unsafe { (*app).current_ws.get() };
    let popover = gtk4::Popover::new();
    popover.set_parent(map);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as c_int, y as c_int, 1, 1)));
    popover.set_halign(gtk4::Align::Start);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let close: Rc<dyn Fn(*mut AppData, c_int)> = Rc::new(close);
    let c = close.clone();
    add_item(&bx, &popover, &tr_text("Save as Bookmark…"), None, true, move || run_action(app, idx, true, &*c));
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(3);
    sep.set_margin_bottom(3);
    bx.append(&sep);
    add_item(&bx, &popover, &tr_text("Close Workspace"), (idx == current).then_some("Alt+-"), num_workspaces(app) > 1,
             move || run_action(app, idx, false, &*close));

    popover.set_child(Some(&bx));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}
