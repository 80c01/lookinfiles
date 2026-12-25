//! The Machines view's actions on the selected row, its keys and its
//! right-click menu (explorer/remote.rs); the rows, the dialogs and the
//! connection are in remote.rs.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::containers::ContainerAction;
use crate::core::view_modes::SidebarView;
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
    connect_machine, remote_add_dialog, remote_connect_machine, remote_delete_selected, remote_disconnect_machine,
    remote_edit_dialog, remote_get_selected, remote_get_selected_folder, remote_new_folder_dialog,
    remote_open_terminal, remote_rescan, remote_selected_id, remote_toggle_collapse_expand,
};
use crate::explorer::tree_nav::{explorer_view, tree_nav_select, tree_nav_selected_row, tree_nav_tree, tree_nav_view};
use crate::gettext::tr;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};

use crate::explorer::local_machine::LOCAL_DISKS_ROW;
use crate::explorer::machine_containers::CONTAINERS_ROW;
use crate::explorer::machine_disks::{MACHINE_DISKS_ROW, MACHINE_DISK_ROW};
use crate::explorer::machine_wsl::MACHINE_WSL_ROW;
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

fn selected_is(app: App, type_: &CStr) -> bool {
    tree_nav_selected_row(app).is_some_and(|r| r.is(type_.to_str().unwrap_or_default()))
}

pub fn remote_connect_selected(app: App) {
    if let Some(id) = remote_selected_id(app) {
        remote_connect_machine(app, &id);
    }
}

pub fn remote_disconnect_selected(app: App) {
    if let Some(id) = remote_selected_id(app) {
        remote_disconnect_machine(app, &id);
    }
}

pub fn remote_toggle_connect_selected(app: App) {
    if machine_containers_owns_selected(app) {
        machine_containers_toggle_selected(app);
        return;
    }
    if machine_wsl_owns_selected(app) {
        machine_wsl_activate_selected(app);
        return;
    }
    if local_machine_owns_selected(app) {
        local_machine_toggle_selected(app);
        return;
    }
    if machine_disks_owns_selected(app) {
        remote_activate_selected(app);
        return;
    }
    let Some(rm) = remote_get_selected(app) else { return };
    let (id, connected) = {
        let m = rm.borrow();
        (m.id_bytes().unwrap_or_default(), m.is_connected)
    };
    // c: connect (staying here), or disconnect a connected machine; Enter
    // connects and opens it
    if connected {
        remote_disconnect_machine(app, &id);
    } else {
        connect_machine(app, &id, false);
    }
}

pub fn remote_activate_selected(app: App) {
    if machine_containers_owns_selected(app) {
        machine_containers_activate_selected(app);
        return;
    }
    if machine_wsl_owns_selected(app) {
        machine_wsl_activate_selected(app);
        return;
    }
    if local_machine_owns_selected(app) {
        local_machine_activate_selected(app);
        return;
    }
    if machine_disks_owns_selected(app) {
        if !machine_disks_activate_selected(app) {
            // A hint row: connect its machine
            let id = machine_disks_selected_machine(app).unwrap_or_default();
            remote_connect_machine(app, &id);
        }
        return;
    }
    if remote_get_selected_folder(app).is_some() {
        if let (Some(tree), Some(row)) = (tree_nav_tree(app), tree_nav_selected_row(app)) {
            tree.toggle_expanded(&row);
        }
        return;
    }
    let Some(id) = remote_selected_id(app) else {
        remote_add_dialog(app);
        return;
    };
    remote_connect_machine(app, &id);
}

pub fn remote_open_terminal_selected(app: App) {
    if machine_containers_owns_selected(app) {
        machine_containers_terminal_selected(app);
        return;
    }
    if machine_wsl_owns_selected(app) {
        machine_wsl_terminal_selected(app);
        return;
    }
    if local_machine_owns_selected(app) {
        local_machine_terminal_selected(app);
        return;
    }
    if selected_is(app, MACHINE_DISK_ROW) {
        machine_disks_terminal_selected(app);
        return;
    }
    if let Some(id) = remote_selected_id(app) {
        remote_open_terminal(app, &id);
    }
}

// ---- Keys and context menu ----------------------------------------------

pub fn remote_handle_key(app: App, keyval: c_uint, state: c_uint) -> bool {
    if explorer_view(app) != SidebarView::Remote {
        return false;
    }
    let ctrl = state & GDK_CONTROL_MASK != 0;
    match keyval {
        KEY_RETURN | KEY_KP_ENTER => remote_activate_selected(app),
        KEY_F5 => remote_rescan(app),
        _ if ctrl => return false,
        KEY_A => remote_add_dialog(app),
        KEY_A_UPPER => remote_new_folder_dialog(app),
        KEY_R | KEY_F2 => remote_edit_dialog(app),
        KEY_D | KEY_DELETE | KEY_KP_DELETE => remote_delete_selected(app),
        KEY_C => remote_toggle_connect_selected(app),
        KEY_T => remote_open_terminal_selected(app),
        _ => return false,
    }
    true
}

/// What a command of the menu of a machine does
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum MachineAction {
    Connect = 1,
    Disconnect,
    Terminal,
    Edit,
    Delete,
    Add,
    Rescan,
    NewFolder,
    Activate,
    Collapse,
    ToggleConnect,
    WslStop,
    ContainerRestart,
}

fn run_ctx_action(app: App, action: MachineAction) {
    match action {
        MachineAction::Connect => remote_connect_selected(app),
        MachineAction::Disconnect => remote_disconnect_selected(app),
        MachineAction::Terminal => remote_open_terminal_selected(app),
        MachineAction::Edit => remote_edit_dialog(app),
        MachineAction::Delete => remote_delete_selected(app),
        MachineAction::Add => remote_add_dialog(app),
        MachineAction::Rescan => remote_rescan(app),
        MachineAction::NewFolder => remote_new_folder_dialog(app),
        MachineAction::Activate => remote_activate_selected(app),
        MachineAction::Collapse => remote_toggle_collapse_expand(app),
        MachineAction::ToggleConnect => remote_toggle_connect_selected(app),
        MachineAction::WslStop => machine_wsl_stop_selected(app),
        MachineAction::ContainerRestart => machine_containers_action_selected(app, ContainerAction::Restart),
    }
}

fn add_menu_item(
    bx: &gtk4::Box,
    popover: &gtk4::Popover,
    app: App,
    label: &str,
    shortcut: Option<&str>,
    action: MachineAction,
) {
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
            run_ctx_action(app, action);
        }
    ));
    bx.append(&btn);
}

/// An entry of the menu: an item (label, shortcut, action) or a separator
enum Entry {
    Item(String, Option<&'static str>, MachineAction),
    Separator,
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The entries of the menu for the row selected
fn menu_entries(app: App) -> Vec<Entry> {
    let mut out = Vec::new();
    let rm = remote_get_selected(app).map(|m| m.borrow().is_connected);
    let folder = remote_get_selected_folder(app);
    let local = local_machine_selected(app);
    let disk = local_machine_selected_disk(app);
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
    if let Some(connected) = rm {
        if !connected {
            it!(tr_text("Connect (Browse Files)"), enter, MachineAction::Connect);
            it!(tr_text("Connect"), c, MachineAction::ToggleConnect);
        } else {
            it!(tr_text("Open in Explorer"), enter, MachineAction::Connect);
            it!(tr_text("Disconnect"), c, MachineAction::Disconnect);
        }
        it!(tr_text("Open SSH Terminal"), t, MachineAction::Terminal);
        it!(tr_text("Edit Machine…"), Some("F2"), MachineAction::Edit);
        it!(tr_text("Delete Machine"), Some("Delete"), MachineAction::Delete);
        sep!();
    }
    if local {
        it!(tr_text("Open in Explorer"), enter, MachineAction::Activate);
        it!(tr_text("Open Terminal"), t, MachineAction::Terminal);
        sep!();
    }
    if let Some(disk) = &disk {
        let mounted = disk.path.is_some();
        it!(
            if mounted { tr_text("Open in Explorer") } else { tr_text("Mount and Open") },
            enter,
            MachineAction::Activate
        );
        if mounted && disk.can_eject {
            it!(tr_text("Eject"), c, MachineAction::ToggleConnect);
        } else if mounted && disk.can_unmount {
            it!(tr_text("Unmount"), c, MachineAction::ToggleConnect);
        } else if !mounted {
            it!(tr_text("Mount"), c, MachineAction::ToggleConnect);
        }
        if mounted {
            it!(tr_text("Open Terminal Here"), t, MachineAction::Terminal);
        }
        sep!();
    }
    if selected_is(app, MACHINE_DISK_ROW) {
        it!(tr_text("Open in Explorer"), enter, MachineAction::Activate);
        it!(tr_text("Open SSH Terminal Here"), t, MachineAction::Terminal);
        sep!();
    }
    if let Some((ctr, _, _)) = machine_containers_selected(app) {
        it!(tr_text("Open Terminal"), Some("Enter / t"), MachineAction::Terminal);
        it!(if ctr.running { tr_text("Stop") } else { tr_text("Start") }, c, MachineAction::ToggleConnect);
        if ctr.running {
            it!(tr_text("Restart"), None, MachineAction::ContainerRestart);
        }
        sep!();
    }
    if let Some(distro) = machine_wsl_selected(app) {
        it!(tr_text("Open in Explorer"), enter, MachineAction::Activate);
        it!(tr_text("Open Terminal"), t, MachineAction::Terminal);
        if distro.running {
            it!(tr_text("Stop"), None, MachineAction::WslStop);
        }
        sep!();
    }
    if disks
        || selected_is(app, MACHINE_DISKS_ROW)
        || selected_is(app, MACHINE_WSL_ROW)
        || selected_is(app, CONTAINERS_ROW)
    {
        it!(tr_text("Expand / Collapse"), enter, MachineAction::Activate);
        sep!();
    }
    if folder.is_some() {
        it!(tr_text("Expand / Collapse"), enter, MachineAction::Activate);
        it!(tr_text("Edit Folder…"), Some("F2"), MachineAction::Edit);
        it!(tr_text("Delete Folder"), Some("Delete"), MachineAction::Delete);
        sep!();
    }
    it!(
        if folder.is_none() { tr_text("Add Remote Machine…") } else { tr_text("Add Machine Here…") },
        Some("a"),
        MachineAction::Add
    );
    it!(tr_text("New Folder…"), Some("Shift+A"), MachineAction::NewFolder);
    it!(tr_text("Re-scan ~/.ssh/config"), Some("F5"), MachineAction::Rescan);
    it!(tr_text("Collapse / Expand All"), None, MachineAction::Collapse);
    out
}

fn on_remote_right_click(app: App, x: f64, y: f64) {
    if explorer_view(app) != SidebarView::Remote {
        return;
    }
    if let Some(row) = tree_nav_tree(app).and_then(|t| t.row_at(x, y)) {
        tree_nav_select(app, &row);
    }
    let Some(tree_view) = tree_nav_view(app) else { return };
    let entries = menu_entries(app);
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

pub fn remote_attach_context_menu(app: App) {
    let Some(tree_view) = tree_nav_view(app) else { return };
    let click = gtk4::GestureClick::new();
    click.set_button(3); // GDK_BUTTON_SECONDARY
    click.connect_pressed(move |_, _n_press, x, y| on_remote_right_click(app, x, y));
    tree_view.add_controller(click);
}
