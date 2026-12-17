//! The menu of the workspace map (see src/workspace/workspace_menu.h): a
//! right click on a box of the top-bar workspace map offers Save as
//! Bookmark… (session_bookmark.h) and Close Workspace.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::gettext::tr_static;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr};

type Widget = gtk::GtkWidget;
const FALSE: gl::gboolean = 0;

/// APP_EVENT_SAVE_WORKSPACE_BOOKMARK
const APP_EVENT_SAVE_WORKSPACE_BOOKMARK: c_int = 11;
const ACTION_KEY: &CStr = c"action";

/// WorkspaceCloseFn
pub type WorkspaceCloseFn = Option<unsafe extern "C" fn(app: *mut AppData, idx: c_int)>;

#[derive(Clone, Copy)]
struct MenuAction {
    app: *mut AppData,
    idx: c_int,
    save: bool, // Save as Bookmark, else Close Workspace
    close: WorkspaceCloseFn,
}

unsafe extern "C" fn run_action(data: *mut c_void) -> gl::gboolean {
    let a = Box::from_raw(data as *mut MenuAction);
    if a.idx < (*a.app).num_workspaces {
        if a.save {
            (*a.app).session_save_ws = a.idx;
            app_emit(a.app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK);
        } else if let Some(close) = a.close {
            close(a.app, a.idx);
        }
    }
    gl::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_item_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    gtk::gtk_popover_popdown(data.cast());
    // Run after the popover is gone: both open dialogs or rebuild the map
    let action = *(gobject::g_object_get_data(btn.cast(), ACTION_KEY.as_ptr()) as *const MenuAction);
    gl::g_idle_add(Some(run_action), Box::into_raw(Box::new(action)).cast());
}

unsafe extern "C" fn action_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut MenuAction));
}

unsafe fn add_item(bx: *mut Widget, popover: *mut Widget, text: *const c_char, hint: *const c_char,
                   action: MenuAction, sensitive: bool) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, 1);
    gtk::gtk_box_append(row.cast(), label);
    if !hint.is_null() {
        let key = gtk::gtk_label_new(hint);
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gtk::gtk_widget_set_sensitive(btn, sensitive as gl::gboolean);
    gobject::g_object_set_data_full(btn.cast(), ACTION_KEY.as_ptr(), Box::into_raw(Box::new(action)).cast(),
                                    Some(action_free));
    type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    gobject::g_signal_connect_data(btn.cast(), c"clicked".as_ptr(),
                                   Some(std::mem::transmute::<Clicked, unsafe extern "C" fn()>(on_item_clicked)),
                                   popover.cast(), None, 0);
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> gl::gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gl::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gl::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

/// Pop the menu of workspace idx up at (x, y) of map; close is called for
/// Close Workspace (workspace_remove())
///
/// # Safety
/// `app` NULL or the application's data, `map` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn workspace_menu_popup(app: *mut AppData, map: *mut Widget, x: f64, y: f64, idx: c_int,
                                              close: WorkspaceCloseFn) {
    if app.is_null() || map.is_null() || idx < 0 || idx >= (*app).num_workspaces {
        return;
    }
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, map);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gtk4::gdk::ffi::GdkRectangle { x: x as c_int, y: y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let save = MenuAction { app, idx, save: true, close };
    let rm = MenuAction { app, idx, save: false, close };
    add_item(bx, popover, tr_static("Save as Bookmark…"), std::ptr::null(), save, true);
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 3);
    gtk::gtk_widget_set_margin_bottom(sep, 3);
    gtk::gtk_box_append(bx.cast(), sep);
    add_item(bx, popover, tr_static("Close Workspace"),
             if idx == (*app).current_ws { c"Alt+-".as_ptr() } else { std::ptr::null() }, rm,
             (*app).num_workspaces > 1);

    gtk::gtk_popover_set_child(popover.cast(), bx);
    type Closed = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);
    gobject::g_signal_connect_data(popover.cast(), c"closed".as_ptr(),
                                   Some(std::mem::transmute::<Closed, unsafe extern "C" fn()>(on_popover_closed)),
                                   std::ptr::null_mut(), None, 0);
    gtk::gtk_popover_popup(popover.cast());
}
