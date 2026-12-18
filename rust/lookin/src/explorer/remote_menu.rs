//! The Machines view's actions on the selected row, its keys and its
//! right-click menu (src/explorer/remote.h); the rows, the dialogs and the
//! connection are in remote.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::AppData;
use crate::core::containers::Container;
use crate::core::disk_volumes::DiskVolume;
use crate::core::wsl_distros::WslDistro;
use crate::explorer::explorer_row::explorer_row_is;
use crate::explorer::explorer_tree::{explorer_tree_row_at, explorer_tree_toggle_expanded};
use crate::explorer::local_machine::{
    local_machine_activate_selected, local_machine_owns_selected, local_machine_selected, local_machine_selected_disk,
    local_machine_terminal_selected, local_machine_toggle_selected,
};
use crate::explorer::machine_containers::{
    machine_containers_action_selected, machine_containers_activate_selected, machine_containers_owns_selected,
    machine_containers_selected, machine_containers_terminal_selected, machine_containers_toggle_selected,
};
use crate::explorer::machine_disks::{
    machine_disks_activate_selected, machine_disks_owns_selected, machine_disks_selected_machine,
    machine_disks_terminal_selected,
};
use crate::explorer::machine_wsl::{
    machine_wsl_activate_selected, machine_wsl_owns_selected, machine_wsl_selected, machine_wsl_stop_selected,
    machine_wsl_terminal_selected,
};
use crate::explorer::remote::{
    connect, connect_machine, remote_add_dialog, remote_connect_machine, remote_delete_selected,
    remote_disconnect_machine, remote_edit_dialog, remote_get_selected, remote_get_selected_folder,
    remote_new_folder_dialog, remote_open_terminal, remote_rescan, remote_toggle_collapse_expand, SIDEBAR_VIEW_REMOTE,
};
use crate::explorer::remote_store::remote_find_by_id;
use crate::explorer::tree_nav::{select_row, tree_nav_selected};
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::explorer::local_machine::LOCAL_DISKS_ROW;
use crate::explorer::machine_disks::{MACHINE_DISKS_ROW, MACHINE_DISK_ROW};
use crate::explorer::machine_wsl::MACHINE_WSL_ROW;
use crate::explorer::machine_containers::CONTAINERS_ROW;
use crate::core::containers::CONTAINER_RESTART;
use gtk4::gdk::ffi::GDK_CONTROL_MASK;
const KEY_RETURN: c_uint = 0xff0d;
const KEY_KP_ENTER: c_uint = 0xff8d;
const KEY_A_UPPER: c_uint = 0x041;
const KEY_A: c_uint = gtk4::gdk::ffi::GDK_KEY_a as c_uint;
const KEY_C: c_uint = gtk4::gdk::ffi::GDK_KEY_c as c_uint;
const KEY_D: c_uint = gtk4::gdk::ffi::GDK_KEY_d as c_uint;
const KEY_R: c_uint = gtk4::gdk::ffi::GDK_KEY_r as c_uint;
const KEY_T: c_uint = gtk4::gdk::ffi::GDK_KEY_t as c_uint;
const KEY_F2: c_uint = gtk4::gdk::ffi::GDK_KEY_F2 as c_uint;
const KEY_F5: c_uint = gtk4::gdk::ffi::GDK_KEY_F5 as c_uint;
const KEY_DELETE: c_uint = 0xffff;
const KEY_KP_DELETE: c_uint = 0xff9f;

unsafe fn selected_is(app: *mut AppData, type_: &CStr) -> bool {
    explorer_row_is(tree_nav_selected(app), type_.as_ptr()) != FALSE
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_connect_selected(app: *mut AppData) {
    let rm = remote_get_selected(app);
    if !rm.is_null() {
        remote_connect_machine(app, rm);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_disconnect_selected(app: *mut AppData) {
    let rm = remote_get_selected(app);
    if !rm.is_null() {
        remote_disconnect_machine(app, rm);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_toggle_connect_selected(app: *mut AppData) {
    if machine_containers_owns_selected(app) != FALSE {
        machine_containers_toggle_selected(app);
        return;
    }
    if machine_wsl_owns_selected(app) != FALSE {
        machine_wsl_activate_selected(app);
        return;
    }
    if local_machine_owns_selected(app) != FALSE {
        local_machine_toggle_selected(app);
        return;
    }
    if machine_disks_owns_selected(app) != FALSE {
        remote_activate_selected(app);
        return;
    }
    let rm = remote_get_selected(app);
    if rm.is_null() {
        return;
    }
    // c: connect (staying here), or disconnect a connected machine; Enter
    // connects and opens it
    if (*rm).is_connected != FALSE {
        remote_disconnect_machine(app, rm);
    } else {
        connect_machine(app, rm, false);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_activate_selected(app: *mut AppData) {
    if machine_containers_owns_selected(app) != FALSE {
        machine_containers_activate_selected(app);
        return;
    }
    if machine_wsl_owns_selected(app) != FALSE {
        machine_wsl_activate_selected(app);
        return;
    }
    if local_machine_owns_selected(app) != FALSE {
        local_machine_activate_selected(app);
        return;
    }
    if machine_disks_owns_selected(app) != FALSE {
        if machine_disks_activate_selected(app) == FALSE {
            // A hint row: connect its machine
            remote_connect_machine(app, remote_find_by_id(app, machine_disks_selected_machine(app)));
        }
        return;
    }
    if !remote_get_selected_folder(app).is_null() {
        explorer_tree_toggle_expanded((*app).tree, tree_nav_selected(app));
        return;
    }
    let rm = remote_get_selected(app);
    if rm.is_null() {
        remote_add_dialog(app);
        return;
    }
    remote_connect_machine(app, rm);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_open_terminal_selected(app: *mut AppData) {
    if machine_containers_owns_selected(app) != FALSE {
        machine_containers_terminal_selected(app);
        return;
    }
    if machine_wsl_owns_selected(app) != FALSE {
        machine_wsl_terminal_selected(app);
        return;
    }
    if local_machine_owns_selected(app) != FALSE {
        local_machine_terminal_selected(app);
        return;
    }
    if !app.is_null() && selected_is(app, MACHINE_DISK_ROW) {
        machine_disks_terminal_selected(app);
        return;
    }
    let rm = remote_get_selected(app);
    if !rm.is_null() {
        remote_open_terminal(app, rm);
    }
}

// ---- Keys and context menu ----------------------------------------------

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_handle_key(app: *mut AppData, keyval: c_uint, state: c_uint) -> Gboolean {
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_REMOTE {
        return FALSE;
    }
    let ctrl = state & GDK_CONTROL_MASK != 0;
    match keyval {
        KEY_RETURN | KEY_KP_ENTER => remote_activate_selected(app),
        KEY_F5 => remote_rescan(app),
        _ if ctrl => return FALSE,
        KEY_A => remote_add_dialog(app),
        KEY_A_UPPER => remote_new_folder_dialog(app),
        KEY_R | KEY_F2 => remote_edit_dialog(app),
        KEY_D | KEY_DELETE | KEY_KP_DELETE => remote_delete_selected(app),
        KEY_C => remote_toggle_connect_selected(app),
        KEY_T => remote_open_terminal_selected(app),
        _ => return FALSE,
    }
    TRUE
}

/// The actions of the menu items
const ACT_CONNECT: c_int = 1;
const ACT_DISCONNECT: c_int = 2;
const ACT_TERMINAL: c_int = 3;
const ACT_EDIT: c_int = 4;
const ACT_DELETE: c_int = 5;
const ACT_ADD: c_int = 6;
const ACT_RESCAN: c_int = 7;
const ACT_NEW_FOLDER: c_int = 8;
const ACT_ACTIVATE: c_int = 9;
const ACT_COLLAPSE: c_int = 10;
const ACT_TOGGLE_CONNECT: c_int = 11;
const ACT_WSL_STOP: c_int = 12;
const ACT_CONTAINER_RESTART: c_int = 13;

unsafe extern "C" fn on_remote_ctx_action(btn: *mut gtk::GtkButton, user_data: *mut c_void) {
    let popover = gobject::g_object_get_data(btn.cast(), c"popover".as_ptr());
    if !popover.is_null() {
        gtk::gtk_popover_popdown(popover.cast());
    }
    let action = user_data as isize as c_int;
    let app = gobject::g_object_get_data(btn.cast(), c"app".as_ptr()).cast::<AppData>();
    if app.is_null() {
        return;
    }
    match action {
        ACT_CONNECT => remote_connect_selected(app),
        ACT_DISCONNECT => remote_disconnect_selected(app),
        ACT_TERMINAL => remote_open_terminal_selected(app),
        ACT_EDIT => remote_edit_dialog(app),
        ACT_DELETE => remote_delete_selected(app),
        ACT_ADD => remote_add_dialog(app),
        ACT_RESCAN => remote_rescan(app),
        ACT_NEW_FOLDER => remote_new_folder_dialog(app),
        ACT_ACTIVATE => remote_activate_selected(app),
        ACT_COLLAPSE => remote_toggle_collapse_expand(app),
        ACT_TOGGLE_CONNECT => remote_toggle_connect_selected(app),
        ACT_WSL_STOP => machine_wsl_stop_selected(app),
        ACT_CONTAINER_RESTART => machine_containers_action_selected(app, CONTAINER_RESTART),
        _ => {}
    }
}

unsafe fn add_menu_item(bx: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData, label: *const c_char,
                        shortcut: *const c_char, action: c_int) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_add_css_class(btn, c"context-menu-item".as_ptr());
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    let lbl = gtk::gtk_label_new(label);
    gtk::gtk_label_set_xalign(lbl.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(lbl, TRUE);
    gtk::gtk_box_append(row.cast(), lbl);
    if !shortcut.is_null() {
        let sc = gtk::gtk_label_new(shortcut);
        gtk::gtk_widget_add_css_class(sc, c"shortcut".as_ptr());
        gtk::gtk_box_append(row.cast(), sc);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gobject::g_object_set_data(btn.cast(), c"popover".as_ptr(), popover.cast());
    gobject::g_object_set_data(btn.cast(), c"app".as_ptr(), app.cast());
    connect(btn.cast(), c"clicked", on_remote_ctx_action as *const (), action as isize as *mut c_void);
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe fn separator(bx: *mut gtk::GtkWidget) {
    gtk::gtk_box_append(bx.cast(), gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
}

unsafe extern "C" fn on_remote_right_click(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                           user_data: *mut c_void) {
    let app = user_data.cast::<AppData>();
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_REMOTE {
        return;
    }
    let row = explorer_tree_row_at((*app).tree, x, y);
    if !row.is_null() {
        select_row(app, row);
    }

    let rm = remote_get_selected(app);
    let folder = remote_get_selected_folder(app);
    let local = local_machine_selected(app) != FALSE;
    let disk: *const DiskVolume = local_machine_selected_disk(app);
    let disks = selected_is(app, LOCAL_DISKS_ROW);

    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, (*app).tree_view.cast());
    let rect = gtk4::gdk::ffi::GdkRectangle { x: x as c_int, y: y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_set_margin_top(bx, 4);
    gtk::gtk_widget_set_margin_bottom(bx, 4);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 4);
    let item = |label: *const c_char, shortcut: *const c_char, action: c_int| add_menu_item(bx, popover, app, label, shortcut, action);
    let enter = c"Enter".as_ptr();
    let t = c"t".as_ptr();
    let c = c"c".as_ptr();

    if !rm.is_null() {
        if (*rm).is_connected == FALSE {
            item(tr_static("Connect (Browse Files)"), enter, ACT_CONNECT);
            item(tr_static("Connect"), c, ACT_TOGGLE_CONNECT);
        } else {
            item(tr_static("Open in Explorer"), enter, ACT_CONNECT);
            item(tr_static("Disconnect"), c, ACT_DISCONNECT);
        }
        item(tr_static("Open SSH Terminal"), t, ACT_TERMINAL);
        item(tr_static("Edit Machine…"), c"F2".as_ptr(), ACT_EDIT);
        item(tr_static("Delete Machine"), c"Delete".as_ptr(), ACT_DELETE);
        separator(bx);
    }
    if local {
        item(tr_static("Open in Explorer"), enter, ACT_ACTIVATE);
        item(tr_static("Open Terminal"), t, ACT_TERMINAL);
        separator(bx);
    }
    if !disk.is_null() {
        let mounted = !(*disk).path.is_null();
        item(if mounted { tr_static("Open in Explorer") } else { tr_static("Mount and Open") }, enter, ACT_ACTIVATE);
        if mounted && (*disk).can_eject != FALSE {
            item(tr_static("Eject"), c, ACT_TOGGLE_CONNECT);
        } else if mounted && (*disk).can_unmount != FALSE {
            item(tr_static("Unmount"), c, ACT_TOGGLE_CONNECT);
        } else if !mounted {
            item(tr_static("Mount"), c, ACT_TOGGLE_CONNECT);
        }
        if mounted {
            item(tr_static("Open Terminal Here"), t, ACT_TERMINAL);
        }
        separator(bx);
    }
    if selected_is(app, MACHINE_DISK_ROW) {
        item(tr_static("Open in Explorer"), enter, ACT_ACTIVATE);
        item(tr_static("Open SSH Terminal Here"), t, ACT_TERMINAL);
        separator(bx);
    }
    let ctr: *const Container = machine_containers_selected(app, null_mut(), null_mut());
    if !ctr.is_null() {
        item(tr_static("Open Terminal"), c"Enter / t".as_ptr(), ACT_TERMINAL);
        item(if (*ctr).running != FALSE { tr_static("Stop") } else { tr_static("Start") }, c, ACT_TOGGLE_CONNECT);
        if (*ctr).running != FALSE {
            item(tr_static("Restart"), null(), ACT_CONTAINER_RESTART);
        }
        separator(bx);
    }
    let distro: *const WslDistro = machine_wsl_selected(app);
    if !distro.is_null() {
        item(tr_static("Open in Explorer"), enter, ACT_ACTIVATE);
        item(tr_static("Open Terminal"), t, ACT_TERMINAL);
        if (*distro).running != FALSE {
            item(tr_static("Stop"), null(), ACT_WSL_STOP);
        }
        separator(bx);
    }
    if disks || selected_is(app, MACHINE_DISKS_ROW) || selected_is(app, MACHINE_WSL_ROW) || selected_is(app, CONTAINERS_ROW) {
        item(tr_static("Expand / Collapse"), enter, ACT_ACTIVATE);
        separator(bx);
    }
    if !folder.is_null() {
        item(tr_static("Expand / Collapse"), enter, ACT_ACTIVATE);
        item(tr_static("Edit Folder…"), c"F2".as_ptr(), ACT_EDIT);
        item(tr_static("Delete Folder"), c"Delete".as_ptr(), ACT_DELETE);
        separator(bx);
    }
    item(if folder.is_null() { tr_static("Add Remote Machine…") } else { tr_static("Add Machine Here…") }, c"a".as_ptr(),
         ACT_ADD);
    item(tr_static("New Folder…"), c"Shift+A".as_ptr(), ACT_NEW_FOLDER);
    item(tr_static("Re-scan ~/.ssh/config"), c"F5".as_ptr(), ACT_RESCAN);
    item(tr_static("Collapse / Expand All"), null(), ACT_COLLAPSE);
    gtk::gtk_popover_set_child(popover.cast(), bx);
    gtk::gtk_popover_popup(popover.cast());
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_attach_context_menu(app: *mut AppData) {
    if app.is_null() || (*app).tree_view.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), 3); // GDK_BUTTON_SECONDARY
    connect(click.cast(), c"pressed", on_remote_right_click as *const (), app.cast());
    gtk::gtk_widget_add_controller((*app).tree_view.cast(), click.cast());
}

