//! The Machines view's actions on the selected row, its keys and its
//! right-click menu (explorer/remote.rs); the rows, the dialogs and the
//! connection are in remote.rs.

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
    connect_machine, remote_add_dialog, remote_connect_machine, remote_delete_selected,
    remote_disconnect_machine, remote_edit_dialog, remote_get_selected, remote_get_selected_folder,
    remote_new_folder_dialog, remote_open_terminal, remote_rescan, remote_toggle_collapse_expand, SIDEBAR_VIEW_REMOTE,
};
use crate::explorer::remote_store::find_machine;
use crate::explorer::tree_nav::{select_row, tree_nav_selected};
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};
use std::ptr::null_mut;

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
    if machine_disks_owns_selected(app) {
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
    if machine_disks_owns_selected(app) {
        if !machine_disks_activate_selected(app) {
            // A hint row: connect its machine
            let id = machine_disks_selected_machine(app).unwrap_or_default();
            remote_connect_machine(app, find_machine(app, &id));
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

fn run_ctx_action(app: *mut AppData, action: c_int) {
    // SAFETY: the application's data (step 6), alive while its window is
    unsafe {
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
}

fn add_menu_item(bx: &gtk4::Box, popover: &gtk4::Popover, app: *mut AppData, label: &str, shortcut: Option<&str>,
                 action: c_int) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    btn.add_css_class("context-menu-item");
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_xalign(0.0);
    lbl.set_hexpand(true);
    row.append(&lbl);
    if let Some(shortcut) = shortcut {
        let sc = gtk4::Label::new(Some(shortcut));
        sc.add_css_class("shortcut");
        row.append(&sc);
    }
    btn.set_child(Some(&row));
    btn.connect_clicked(glib::clone!(
        #[weak]
        popover,
        move |_| {
            popover.popdown();
            if !app.is_null() {
                run_ctx_action(app, action);
            }
        }
    ));
    bx.append(&btn);
}

/// An entry of the menu: an item (label, shortcut, action) or a separator
enum Entry {
    Item(String, Option<&'static str>, c_int),
    Separator,
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The entries of the menu for the row selected
///
/// # Safety
/// `app` is the application.
unsafe fn menu_entries(app: *mut AppData) -> Vec<Entry> {
    let mut out = Vec::new();
    let rm = remote_get_selected(app);
    let folder = remote_get_selected_folder(app);
    let local = local_machine_selected(app) != FALSE;
    let disk: *const DiskVolume = local_machine_selected_disk(app);
    let disks = selected_is(app, LOCAL_DISKS_ROW);
    let (enter, t, c) = (Some("Enter"), Some("t"), Some("c"));
    macro_rules! sep {
        () => {
            out.push(Entry::Separator)
        };
    }
    macro_rules! it {
        ($label:expr, $shortcut:expr, $action:expr) => {
            out.push(Entry::Item($label, $shortcut, $action))
        };
    }
    if !rm.is_null() {
        if (*rm).is_connected == FALSE {
            it!(tr_text("Connect (Browse Files)"), enter, ACT_CONNECT);
            it!(tr_text("Connect"), c, ACT_TOGGLE_CONNECT);
        } else {
            it!(tr_text("Open in Explorer"), enter, ACT_CONNECT);
            it!(tr_text("Disconnect"), c, ACT_DISCONNECT);
        }
        it!(tr_text("Open SSH Terminal"), t, ACT_TERMINAL);
        it!(tr_text("Edit Machine…"), Some("F2"), ACT_EDIT);
        it!(tr_text("Delete Machine"), Some("Delete"), ACT_DELETE);
        sep!();
    }
    if local {
        it!(tr_text("Open in Explorer"), enter, ACT_ACTIVATE);
        it!(tr_text("Open Terminal"), t, ACT_TERMINAL);
        sep!();
    }
    if !disk.is_null() {
        let mounted = (*disk).path.is_some();
        it!(if mounted { tr_text("Open in Explorer") } else { tr_text("Mount and Open") }, enter, ACT_ACTIVATE);
        if mounted && (*disk).can_eject {
            it!(tr_text("Eject"), c, ACT_TOGGLE_CONNECT);
        } else if mounted && (*disk).can_unmount {
            it!(tr_text("Unmount"), c, ACT_TOGGLE_CONNECT);
        } else if !mounted {
            it!(tr_text("Mount"), c, ACT_TOGGLE_CONNECT);
        }
        if mounted {
            it!(tr_text("Open Terminal Here"), t, ACT_TERMINAL);
        }
        sep!();
    }
    if selected_is(app, MACHINE_DISK_ROW) {
        it!(tr_text("Open in Explorer"), enter, ACT_ACTIVATE);
        it!(tr_text("Open SSH Terminal Here"), t, ACT_TERMINAL);
        sep!();
    }
    let ctr: *const Container = machine_containers_selected(app, null_mut(), null_mut());
    if !ctr.is_null() {
        it!(tr_text("Open Terminal"), Some("Enter / t"), ACT_TERMINAL);
        it!(if (*ctr).running { tr_text("Stop") } else { tr_text("Start") }, c, ACT_TOGGLE_CONNECT);
        if (*ctr).running {
            it!(tr_text("Restart"), None, ACT_CONTAINER_RESTART);
        }
        sep!();
    }
    let distro: *const WslDistro = machine_wsl_selected(app);
    if !distro.is_null() {
        it!(tr_text("Open in Explorer"), enter, ACT_ACTIVATE);
        it!(tr_text("Open Terminal"), t, ACT_TERMINAL);
        if (*distro).running != FALSE {
            it!(tr_text("Stop"), None, ACT_WSL_STOP);
        }
        sep!();
    }
    if disks || selected_is(app, MACHINE_DISKS_ROW) || selected_is(app, MACHINE_WSL_ROW) || selected_is(app, CONTAINERS_ROW) {
        it!(tr_text("Expand / Collapse"), enter, ACT_ACTIVATE);
        sep!();
    }
    if !folder.is_null() {
        it!(tr_text("Expand / Collapse"), enter, ACT_ACTIVATE);
        it!(tr_text("Edit Folder…"), Some("F2"), ACT_EDIT);
        it!(tr_text("Delete Folder"), Some("Delete"), ACT_DELETE);
        sep!();
    }
    it!(if folder.is_null() { tr_text("Add Remote Machine…") } else { tr_text("Add Machine Here…") }, Some("a"), ACT_ADD);
    it!(tr_text("New Folder…"), Some("Shift+A"), ACT_NEW_FOLDER);
    it!(tr_text("Re-scan ~/.ssh/config"), Some("F5"), ACT_RESCAN);
    it!(tr_text("Collapse / Expand All"), None, ACT_COLLAPSE);
    out
}

fn on_remote_right_click(app: *mut AppData, x: f64, y: f64) {
    // SAFETY: the application's data (step 6) and its tree, alive while its
    // window is
    let (tree_view, entries) = unsafe {
        if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_REMOTE {
            return;
        }
        let row = explorer_tree_row_at((*app).tree, x, y);
        if !row.is_null() {
            select_row(app, row);
        }
        let tree_view: gtk4::Widget = from_glib_none((*app).tree_view);
        (tree_view, menu_entries(app))
    };
    let popover = gtk4::Popover::new();
    popover.set_parent(&tree_view);
    popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as c_int, y as c_int, 1, 1)));
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    bx.set_margin_top(4);
    bx.set_margin_bottom(4);
    bx.set_margin_start(4);
    bx.set_margin_end(4);
    for e in entries {
        match e {
            Entry::Item(label, shortcut, action) => add_menu_item(&bx, &popover, app, &label, shortcut, action),
            Entry::Separator => bx.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal)),
        }
    }
    popover.set_child(Some(&bx));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_attach_context_menu(app: *mut AppData) {
    if app.is_null() || (*app).tree_view.is_null() {
        return;
    }
    let click = gtk4::GestureClick::new();
    click.set_button(3); // GDK_BUTTON_SECONDARY
    click.connect_pressed(move |_, _n_press, x, y| on_remote_right_click(app, x, y));
    let tree_view: gtk4::Widget = from_glib_none((*app).tree_view);
    tree_view.add_controller(click);
}
