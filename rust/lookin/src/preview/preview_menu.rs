//! The right-click menu of the Preview tab title (src/preview/preview_menu.h):
//! Copy Name, Copy Relative Path and Copy Path of the previewed file
//! (path_copy), Copy Value Path (the value path at the cursor, when there is
//! one), Tagbar (only when the preview has headings or symbols) and Minimap
//! toggles, for the current workspace only (not saved: Preferences → Editor
//! sets every workspace).
//!
//! Written on the C API of GTK, as the C was.

use crate::preview::preview_state::preview_state_path;
use crate::core::app_types::AppData;
use crate::core::path_copy::{path_copy, path_copy_has_relative, PATH_COPY_ABSOLUTE};
use crate::gettext::tr_static;
use crate::preview::preview_location::{preview_location_copy, preview_location_current};
use crate::preview::preview_tagbar::{preview_tagbar_available, preview_tagbar_shown, preview_tagbar_toggle};
use crate::theme::icons::icon_image_new;
use crate::widgets::minimap::{minimap_viewer_enabled, minimap_viewer_set_enabled};
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

/// PathCopyKind of path_copy.h
const PATH_COPY_NAME: c_int = 0;
const PATH_COPY_RELATIVE: c_int = 1;

/// PreviewMenuAction
const ACTION_COPY_VALUE_PATH: c_int = 0;
const ACTION_COPY_NAME: c_int = 1;
const ACTION_COPY_RELATIVE: c_int = 2;
const ACTION_COPY_PATH: c_int = 3;
const ACTION_TAGBAR: c_int = 4;
const ACTION_MINIMAP: c_int = 5;

unsafe fn connect(instance: *mut c_void, signal: &std::ffi::CStr, handler: unsafe extern "C" fn(), data: *mut c_void,
                  flags: gobject::GConnectFlags) {
    gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), data, None, flags);
}

unsafe extern "C" fn on_item_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let action = data as isize as c_int;
    let app = gobject::g_object_get_data(button.cast(), c"preview-menu-app".as_ptr()) as *mut AppData;
    let popover = gtk::gtk_widget_get_ancestor(button.cast(), gtk::gtk_popover_get_type());
    if !popover.is_null() {
        gtk::gtk_popover_popdown(popover.cast());
    }
    match action {
        ACTION_COPY_VALUE_PATH => {
            preview_location_copy(app);
        }
        ACTION_COPY_NAME => path_copy(app, preview_state_path(app), PATH_COPY_NAME),
        ACTION_COPY_RELATIVE => path_copy(app, preview_state_path(app), PATH_COPY_RELATIVE),
        ACTION_COPY_PATH => path_copy(app, preview_state_path(app), PATH_COPY_ABSOLUTE),
        ACTION_TAGBAR => preview_tagbar_toggle(app),
        ACTION_MINIMAP => minimap_viewer_set_enabled(app, (minimap_viewer_enabled(app) == 0).into()),
        _ => {}
    }
}

/// A row of the menu, as in the editor tab menu: the label, then the key
unsafe fn menu_item(bx: *mut gtk::GtkWidget, app: *mut AppData, label: *const c_char, shortcut: *const c_char,
                    action: c_int) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_widget_set_name(btn, c"tab-context-btn".as_ptr());
    gtk::gtk_button_set_has_frame(btn.cast(), 0);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_hexpand(row, 1);
    let lbl = gtk::gtk_label_new(label);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(lbl, 1);
    gtk::gtk_box_append(row.cast(), lbl);
    if !shortcut.is_null() {
        let sc = gtk::gtk_label_new(shortcut);
        gtk::gtk_widget_add_css_class(sc, c"shortcut-badge".as_ptr());
        gtk::gtk_box_append(row.cast(), sc);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gobject::g_object_set_data(btn.cast(), c"preview-menu-app".as_ptr(), app.cast());
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void), unsafe extern "C" fn()>(
        on_item_clicked,
    );
    connect(btn.cast(), c"clicked", handler, action as isize as *mut c_void, 0);
    gtk::gtk_box_append(bx.cast(), btn);
}

/// A toggle row of the menu: a leading checkmark marks an enabled option
/// (transparent when off so the labels stay aligned)
unsafe fn menu_toggle_item(bx: *mut gtk::GtkWidget, app: *mut AppData, label: *const c_char,
                           shortcut: *const c_char, active: bool, action: c_int) {
    menu_item(bx, app, label, shortcut, action);
    let btn = gtk::gtk_widget_get_last_child(bx);
    let row = gtk::gtk_button_get_child(btn.cast());
    let check = icon_image_new(c"object-select".as_ptr());
    gtk::gtk_widget_set_opacity(check, if active { 1.0 } else { 0.0 });
    gtk::gtk_box_prepend(row.cast(), check);
    gtk::gtk_box_set_spacing(row.cast(), 6);
    if !shortcut.is_null() {
        gtk::gtk_widget_set_margin_start(gtk::gtk_widget_get_last_child(row), 6);
    }
}

/// A line between two groups of items, when the box already has some
unsafe fn menu_separator(bx: *mut gtk::GtkWidget) {
    if gtk::gtk_widget_get_first_child(bx).is_null() {
        return;
    }
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 4);
    gtk::gtk_widget_set_margin_bottom(sep, 4);
    gtk::gtk_box_append(bx.cast(), sep);
}

/// Right click on the tab title: only the items that apply, toggles marked
/// when enabled
unsafe extern "C" fn on_tab_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                        data: *mut c_void) {
    let app = data as *mut AppData;
    let label = gtk::gtk_event_controller_get_widget(gesture.cast());

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 4);
    gtk::gtk_widget_set_margin_top(bx, 4);
    gtk::gtk_widget_set_margin_bottom(bx, 4);
    let file = preview_state_path(app);
    if !file.is_null() {
        menu_item(bx, app, tr_static("Copy Name"), null_mut(), ACTION_COPY_NAME);
        if path_copy_has_relative(file) != 0 {
            menu_item(bx, app, tr_static("Copy Git Relative Path"), null_mut(), ACTION_COPY_RELATIVE);
        }
        menu_item(bx, app, tr_static("Copy Path"), null_mut(), ACTION_COPY_PATH);
    }
    if !preview_location_current(app).is_null() {
        menu_item(bx, app, tr_static("Copy Value Path"), c"y".as_ptr(), ACTION_COPY_VALUE_PATH);
    }
    let tagbar = preview_tagbar_available(app) != 0;
    if tagbar || !(*app).viewer_minimap.is_null() {
        menu_separator(bx);
    }
    if tagbar {
        menu_toggle_item(bx, app, tr_static("Tagbar"), c"o".as_ptr(), preview_tagbar_shown(app) != 0, ACTION_TAGBAR);
    }
    if !(*app).viewer_minimap.is_null() {
        menu_toggle_item(bx, app, tr_static("Minimap"), null_mut(), minimap_viewer_enabled(app) != 0, ACTION_MINIMAP);
    }
    if gtk::gtk_widget_get_first_child(bx).is_null() {
        gobject::g_object_ref_sink(bx.cast());
        gobject::g_object_unref(bx.cast());
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);

    let popover = gtk::gtk_popover_new();
    // The expanding menu rows must not make the tab expand to the strip width
    gtk::gtk_widget_set_hexpand(popover, 0);
    gtk::gtk_widget_set_vexpand(popover, 0);
    gtk::gtk_widget_set_parent(popover, label);
    gtk::gtk_popover_set_has_arrow(popover.cast(), 1);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    gtk::gtk_popover_set_child(popover.cast(), bx);
    let unparent =
        std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkWidget), unsafe extern "C" fn()>(gtk::gtk_widget_unparent);
    connect(popover.cast(), c"closed", unparent, popover.cast(), gobject::G_CONNECT_SWAPPED);
    gtk::gtk_popover_popup(popover.cast());
}

/// Connect the menu to the title of the Preview tab (page 0 of app->notebook)
///
/// # Safety
/// `app` the application's data, its notebook a GtkNotebook.
#[no_mangle]
pub unsafe extern "C" fn preview_menu_attach(app: *mut AppData) {
    let nb = (*app).notebook as *mut gtk::GtkNotebook;
    let label = gtk::gtk_notebook_get_tab_label(nb, gtk::gtk_notebook_get_nth_page(nb, 0));
    if label.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32);
    let handler = std::mem::transmute::<
        unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void),
        unsafe extern "C" fn(),
    >(on_tab_right_click);
    connect(click.cast(), c"pressed", handler, app.cast(), 0);
    gtk::gtk_widget_add_controller(label, click.cast());
}
