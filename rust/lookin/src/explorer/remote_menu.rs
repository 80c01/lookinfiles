//! The Machines view's actions on the selected row, its keys and its
//! right-click menu (explorer/remote.rs); the rows, the dialogs and the
//! connection are in remote.rs.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Explorer};
use crate::core::containers::ContainerAction;
use crate::core::view_modes::SidebarView;
use crate::explorer::local_machine::{
    local_machine_activate_selected, local_machine_terminal_selected, local_machine_toggle_selected,
};
use crate::explorer::machine_containers::{
    machine_containers_action_selected, machine_containers_activate_selected, machine_containers_terminal_selected,
    machine_containers_toggle_selected,
};
use crate::explorer::machine_disks::{machine_disks_activate_selected, machine_disks_terminal_selected};
use crate::explorer::machine_wsl::{
    machine_wsl_activate_selected, machine_wsl_stop_selected, machine_wsl_terminal_selected,
};
use crate::explorer::remote::{
    connect_machine, remote_add_dialog, remote_connect_machine, remote_delete_selected, remote_disconnect_machine,
    remote_edit_dialog, remote_new_folder_dialog, remote_open_terminal, remote_rescan, remote_toggle_collapse_expand,
};
use crate::gettext::tr;
use gtk4::gdk::{Key, ModifierType};
use gtk4::glib;
use gtk4::prelude::*;

use crate::explorer::local_machine::LOCAL_DISKS_ROW;
use crate::explorer::machine_containers::CONTAINERS_ROW;
use crate::explorer::machine_disks::{MACHINE_DISKS_ROW, MACHINE_DISK_ROW};
use crate::explorer::machine_wsl::MACHINE_WSL_ROW;

impl Explorer {
    fn selected_is(&self, type_: &str) -> bool {
        self.selected_row().is_some_and(|r| r.is(type_))
    }
}

pub fn remote_connect_selected(app: App) {
    if let Some(id) = app.explorer.remote_selected_id() {
        remote_connect_machine(app, &id);
    }
}

pub fn remote_disconnect_selected(app: App) {
    if let Some(id) = app.explorer.remote_selected_id() {
        remote_disconnect_machine(app, &id);
    }
}

pub fn remote_toggle_connect_selected(app: App) {
    if app.explorer.machine_containers_owns_selected() {
        machine_containers_toggle_selected(app);
        return;
    }
    if app.explorer.machine_wsl_owns_selected() {
        machine_wsl_activate_selected(app);
        return;
    }
    if app.explorer.local_machine_owns_selected() {
        local_machine_toggle_selected(app);
        return;
    }
    if app.explorer.machine_disks_owns_selected() {
        remote_activate_selected(app);
        return;
    }
    let Some(rm) = app.explorer.remote_get_selected() else { return };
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
    if app.explorer.machine_containers_owns_selected() {
        machine_containers_activate_selected(app);
        return;
    }
    if app.explorer.machine_wsl_owns_selected() {
        machine_wsl_activate_selected(app);
        return;
    }
    if app.explorer.local_machine_owns_selected() {
        local_machine_activate_selected(app);
        return;
    }
    if app.explorer.machine_disks_owns_selected() {
        if !machine_disks_activate_selected(app) {
            // A hint row: connect its machine
            let id = app.explorer.machine_disks_selected_machine().unwrap_or_default();
            remote_connect_machine(app, &id);
        }
        return;
    }
    if app.explorer.remote_get_selected_folder().is_some() {
        if let (Some(tree), Some(row)) = (app.explorer.tree(), app.explorer.selected_row()) {
            tree.toggle_expanded(&row);
        }
        return;
    }
    let Some(id) = app.explorer.remote_selected_id() else {
        remote_add_dialog(app);
        return;
    };
    remote_connect_machine(app, &id);
}

pub fn remote_open_terminal_selected(app: App) {
    if app.explorer.machine_containers_owns_selected() {
        machine_containers_terminal_selected(app);
        return;
    }
    if app.explorer.machine_wsl_owns_selected() {
        machine_wsl_terminal_selected(app);
        return;
    }
    if app.explorer.local_machine_owns_selected() {
        local_machine_terminal_selected(app);
        return;
    }
    if app.explorer.selected_is(MACHINE_DISK_ROW) {
        machine_disks_terminal_selected(app);
        return;
    }
    if let Some(id) = app.explorer.remote_selected_id() {
        remote_open_terminal(app, &id);
    }
}

// ---- Keys and context menu ----------------------------------------------

pub fn remote_handle_key(app: App, keyval: Key, state: ModifierType) -> bool {
    if app.explorer.view() != SidebarView::Remote {
        return false;
    }
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    match keyval {
        Key::Return | Key::KP_Enter => remote_activate_selected(app),
        Key::F5 => remote_rescan(app),
        _ if ctrl => return false,
        Key::a => remote_add_dialog(app),
        Key::A => remote_new_folder_dialog(app),
        Key::r | Key::F2 => remote_edit_dialog(app),
        Key::d | Key::Delete | Key::KP_Delete => remote_delete_selected(app),
        Key::c => remote_toggle_connect_selected(app),
        Key::t => remote_open_terminal_selected(app),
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

impl Explorer {
    /// The entries of the menu for the row selected
    fn remote_menu_entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        let rm = self.remote_get_selected().map(|m| m.borrow().is_connected);
        let folder = self.remote_get_selected_folder();
        let local = self.local_machine_selected();
        let disk = self.local_machine_selected_disk();
        let disks = self.selected_is(LOCAL_DISKS_ROW);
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
                it!(tr("Connect (Browse Files)"), enter, MachineAction::Connect);
                it!(tr("Connect"), c, MachineAction::ToggleConnect);
            } else {
                it!(tr("Open in Explorer"), enter, MachineAction::Connect);
                it!(tr("Disconnect"), c, MachineAction::Disconnect);
            }
            it!(tr("Open SSH Terminal"), t, MachineAction::Terminal);
            it!(tr("Edit Machine…"), Some("F2"), MachineAction::Edit);
            it!(tr("Delete Machine"), Some("Delete"), MachineAction::Delete);
            sep!();
        }
        if local {
            it!(tr("Open in Explorer"), enter, MachineAction::Activate);
            it!(tr("Open Terminal"), t, MachineAction::Terminal);
            sep!();
        }
        if let Some(disk) = &disk {
            let mounted = disk.path.is_some();
            it!(if mounted { tr("Open in Explorer") } else { tr("Mount and Open") }, enter, MachineAction::Activate);
            if mounted && disk.can_eject {
                it!(tr("Eject"), c, MachineAction::ToggleConnect);
            } else if mounted && disk.can_unmount {
                it!(tr("Unmount"), c, MachineAction::ToggleConnect);
            } else if !mounted {
                it!(tr("Mount"), c, MachineAction::ToggleConnect);
            }
            if mounted {
                it!(tr("Open Terminal Here"), t, MachineAction::Terminal);
            }
            sep!();
        }
        if self.selected_is(MACHINE_DISK_ROW) {
            it!(tr("Open in Explorer"), enter, MachineAction::Activate);
            it!(tr("Open SSH Terminal Here"), t, MachineAction::Terminal);
            sep!();
        }
        if let Some((ctr, _, _)) = self.machine_containers_selected() {
            it!(tr("Open Terminal"), Some("Enter / t"), MachineAction::Terminal);
            it!(if ctr.running { tr("Stop") } else { tr("Start") }, c, MachineAction::ToggleConnect);
            if ctr.running {
                it!(tr("Restart"), None, MachineAction::ContainerRestart);
            }
            sep!();
        }
        if let Some(distro) = self.machine_wsl_selected() {
            it!(tr("Open in Explorer"), enter, MachineAction::Activate);
            it!(tr("Open Terminal"), t, MachineAction::Terminal);
            if distro.running {
                it!(tr("Stop"), None, MachineAction::WslStop);
            }
            sep!();
        }
        if disks
            || self.selected_is(MACHINE_DISKS_ROW)
            || self.selected_is(MACHINE_WSL_ROW)
            || self.selected_is(CONTAINERS_ROW)
        {
            it!(tr("Expand / Collapse"), enter, MachineAction::Activate);
            sep!();
        }
        if folder.is_some() {
            it!(tr("Expand / Collapse"), enter, MachineAction::Activate);
            it!(tr("Edit Folder…"), Some("F2"), MachineAction::Edit);
            it!(tr("Delete Folder"), Some("Delete"), MachineAction::Delete);
            sep!();
        }
        it!(
            if folder.is_none() { tr("Add Remote Machine…") } else { tr("Add Machine Here…") },
            Some("a"),
            MachineAction::Add
        );
        it!(tr("New Folder…"), Some("Shift+A"), MachineAction::NewFolder);
        it!(tr("Re-scan ~/.ssh/config"), Some("F5"), MachineAction::Rescan);
        it!(tr("Collapse / Expand All"), None, MachineAction::Collapse);
        out
    }
}

fn on_remote_right_click(app: App, x: f64, y: f64) {
    if app.explorer.view() != SidebarView::Remote {
        return;
    }
    if let Some(row) = app.explorer.tree().and_then(|t| t.row_at(x, y)) {
        app.explorer.select(&row);
    }
    let Some(tree_view) = app.explorer.list_view() else { return };
    let entries = app.explorer.remote_menu_entries();
    let popover = gtk4::Popover::new();
    popover.set_parent(&tree_view);
    popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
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
    let Some(tree_view) = app.explorer.list_view() else { return };
    let click = gtk4::GestureClick::new();
    click.set_button(3); // GDK_BUTTON_SECONDARY
    click.connect_pressed(move |_, _n_press, x, y| on_remote_right_click(app, x, y));
    tree_view.add_controller(click);
}
