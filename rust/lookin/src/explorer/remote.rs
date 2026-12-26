//! The Machines view (explorer/remote.rs): the local machine, the folders
//! and the remote machines (remote_store) as explorer rows, their expansion
//! remembered; the machine and folder dialogs; connecting a machine (its
//! files then browsed in the explorer) and disconnecting it. The keys, the
//! activation and the right-click menu are in remote_menu.rs.
//!
//! Rows are RowObj and the dialogs AppDialog of gtk4-rs. The machines and
//! folders are the shared values of remote_store. The C used the machine or
//! folder it had before a dialog once the dialog was answered (its main loop
//! runs the interface meanwhile): here it is found again by its id, and a
//! copy is used while it runs.

use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Explorer};
use crate::core::view_modes::SidebarView;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::local_machine::{local_machine_any_expanded, local_machine_set_expanded};
use crate::explorer::machine_containers::{
    machine_containers_forget, machine_containers_row_toggled, machine_containers_set_expanded,
};
use crate::explorer::machine_disks::{
    machine_disks_any_expanded, machine_disks_forget, machine_disks_is_expanded, machine_disks_row_toggled,
    machine_disks_set_expanded,
};
use crate::explorer::machine_wsl::{machine_wsl_append, machine_wsl_forget, machine_wsl_set_expanded};
use crate::explorer::remote_mounts::{remote_mounts_dir, remote_mounts_unmount};
use crate::explorer::remote_session::remote_session_connect;
use crate::explorer::remote_store::{set_current_remote, FolderRef, MachineRef, RemoteMachine};
use crate::gettext::{ntr, tr};
use crate::glib::{self as g};
use crate::notes::notebook_icons::NOTEBOOK_ICONS;
use crate::terminal::terminal::terminal_open_remote;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use crate::widgets::dialog::AppDialog;
use crate::widgets::icon_picker;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::rc::Rc;

use crate::explorer::local_machine::LOCAL_MACHINE_ROW;
use crate::notes::notebook_icons::BOOKMARK_FOLDER_ICON_DEFAULT;

const REMOTE: &str = "remote";
const REMOTE_FOLDER: &str = "remote_folder";

// ---- The application, machines and folders -----------

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
}

/// The id of a machine ("" for none)
fn machine_id(rm: &MachineRef) -> Vec<u8> {
    rm.borrow().id_bytes().unwrap_or_default()
}

impl Explorer {
    /// The folder of a machine, None at the top level (or without a machine)
    fn folder_id_of(&self, rm: Option<&MachineRef>) -> Option<FolderRef> {
        rm.and_then(|m| self.machine_folder(&m.borrow()))
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

impl Explorer {
    /// The selected row when it is of type_
    fn selected_of(&self, type_: &str) -> Option<RowObj> {
        self.selected_row().filter(|r| r.is(type_))
    }

    /// The machine of the selected row, None for another row
    pub fn remote_get_selected(&self) -> Option<MachineRef> {
        self.selected_of(REMOTE).and_then(|r| self.find_machine(&r.path_bytes()))
    }

    /// The id of the machine of the selected row, None for another row
    pub(crate) fn remote_selected_id(&self) -> Option<Vec<u8>> {
        self.remote_get_selected().map(|m| machine_id(&m))
    }

    /// Folder row selected in the remote view, None otherwise
    pub fn remote_get_selected_folder(&self) -> Option<FolderRef> {
        self.selected_of(REMOTE_FOLDER).and_then(|r| self.find_folder(&r.path_bytes()))
    }

    /// Folder where a new machine goes: the selected folder, or the selected machine's
    fn remote_context_folder(&self) -> Option<FolderRef> {
        self.remote_get_selected_folder().or_else(|| self.folder_id_of(self.remote_get_selected().as_ref()))
    }
}

// ---- Rows ---------------------------------------------------------------

impl RowObj {
    fn append_machine(&self, app: App, m: &RemoteMachine) {
        let host = m.host_bytes().unwrap_or_default();
        let user = m.user_bytes().unwrap_or_default();
        let target = if user.is_empty() { text(&host) } else { format!("{}@{}", text(&user), text(&host)) };
        let target = glib::markup_escape_text(&target);
        let port = m.port;
        let connected = m.is_connected;
        let subtle = palette_color(PAL_FG_SUBTLE as i32);
        let status_markup = if connected {
            format!("<span foreground=\"{}\" weight=\"bold\">\u{25cf} {}</span>  <span foreground=\"{}\">({target}:{port})</span>",
                palette_color(PAL_SUCCESS as i32).as_str(), glib::markup_escape_text(&tr("Connected")),
                subtle.as_str())
        } else {
            format!("<span foreground=\"{}\">{target}:{port}</span>", subtle.as_str())
        };
        // The row path holds the machine id (see Explorer::remote_get_selected())
        let name = m.display_name();
        let id = m.id_bytes().unwrap_or_default();
        let Some(row) = self.append_container(REMOTE, &name, &name, &id) else { return };
        row.set_glyph(if connected { &b"remote-connected"[..] } else { b"remote" });
        row.set_badge(status_markup.as_bytes());
        row.append_machine_disks(app, m);
        row.append_containers(app, Some(m), machine_disks_is_expanded(&id));
    }

    /// The local machine, then the folders (their machines inside), then the
    /// remote machines of the top level
    fn append_machines(&self, app: App) {
        let local = self.append_local_machine(app);
        machine_wsl_append(local.as_ref(), app);
        if let Some(local) = &local {
            local.append_containers(app, None, local_machine_any_expanded());
        }
        let (machines, folders) = (app.explorer.remote_machines(), app.explorer.remote_folders());
        if machines.is_empty() && folders.is_empty() {
            self.append("-", b"", tr("No remote machines yet — press a to add one").as_bytes(), b"");
            return;
        }
        // Copies: appending rows emits signals whose handlers may read the store
        let machines: Vec<RemoteMachine> = machines.iter().map(|m| m.borrow().clone()).collect();
        for f in &folders {
            let fo = f.borrow().clone();
            // The row path holds the folder id (see Explorer::remote_get_selected_folder())
            let Some(row) = self.append_container(REMOTE_FOLDER, &fo.name, &fo.name, &fo.id) else {
                continue;
            };
            row.set_glyph(fo.icon.as_bytes());
            let n = app.explorer.folder_count(&fo.id);
            if n > 0 {
                row.set_badge(format!(
                    "<span foreground=\"{}\">{n}</span>",
                    palette_color(PAL_FG_FAINT as i32).as_str()
                ));
            }
            for m in &machines {
                if app.explorer.machine_folder(m).is_some_and(|mf| Rc::ptr_eq(&mf, f)) {
                    row.append_machine(app, m);
                }
            }
            if n == 0 {
                row.append("-", b"", tr("  (empty)").as_bytes(), b"");
            }
        }
        for m in &machines {
            if app.explorer.machine_folder(m).is_none() {
                self.append_machine(app, m);
            }
        }
    }
}

/// F5 / refresh button: re-read ~/.ssh/config, then redraw the list
pub fn remote_rescan(app: App) {
    app.explorer.remote_reload_ssh_config();
    machine_disks_forget(None);
    machine_wsl_forget();
    machine_containers_forget(None);
    refresh(app);
}

/// Rebuild the list, expand the folders left expanded and select the row of
/// the given type ("remote" or "remote_folder") and id, else the first row
pub(crate) fn remote_refresh_select(app: App, select: Option<(&str, &[u8])>) {
    let Some(tree) = app.explorer.tree() else { return };
    if app.explorer.view.get() != SidebarView::Remote {
        return;
    }
    // A pending directory scan would overwrite the remote listing
    app.explorer.cancel_dir_scan();
    app.explorer.scan_pending.set(false);

    app.explorer.set_selection_blocked(true);
    tree.clear();
    let root = tree.root();
    root.append_machines(app);
    for child in root.children() {
        let expanded = child.is(REMOTE_FOLDER)
            && app.explorer.find_folder(&child.path_bytes()).is_some_and(|f| f.borrow().expanded);
        if expanded {
            tree.set_expanded(&child, true);
        }
    }
    app.explorer.local_machine_restore_expanded(&root);
    app.explorer.machine_disks_restore_expanded(&root); // remote machines: apart from the next ones
    app.explorer.machine_wsl_restore_expanded(&root);
    app.explorer.machine_containers_restore_expanded(&root);
    app.explorer.set_selection_blocked(false);

    let row = select.and_then(|(type_, id)| root.find(&mut |r| r.is(type_) && r.path_is(id)));
    if !row.is_some_and(|r| app.explorer.reveal(&r)) {
        app.explorer.select_first();
    }
    emit(app, AppEvent::ChromeChanged);
}

fn refresh(app: App) {
    if app.explorer.tree().is_none() || app.explorer.view.get() != SidebarView::Remote {
        return;
    }
    let sel = app.explorer.selected_row().map(|s| (s.type_name(), s.path_bytes()));
    remote_refresh_select(app, sel.as_ref().map(|(t, p)| (t.as_str(), &p[..])));
}

pub fn remote_refresh(app: App) {
    refresh(app);
}

/// Expand / collapse of a folder row (remembered); false for other rows
pub fn remote_handle_row_toggled(app: App, row: &RowObj, expanded: bool) -> bool {
    if machine_containers_row_toggled(app, row, expanded)
        || row.local_machine_row_toggled(expanded)
        || row.wsl_row_toggled(expanded)
        || machine_disks_row_toggled(app, row, expanded)
    {
        return true;
    }
    if !row.is(REMOTE_FOLDER) {
        return false;
    }
    let changed = app.explorer.find_folder(&row.path_bytes()).is_some_and(|f| {
        let mut f = f.borrow_mut();
        let changed = f.expanded != expanded;
        f.expanded = expanded;
        changed
    });
    if changed {
        app.explorer.remote_save();
    }
    true
}

impl Explorer {
    fn any_machine_expanded(&self) -> bool {
        if local_machine_any_expanded() || machine_disks_any_expanded() {
            return true;
        }
        self.remote_folders().iter().any(|f| f.borrow().expanded)
    }

    /// true when a folder is expanded: the collapse / expand toggle collapses
    pub fn remote_any_expanded(&self) -> bool {
        self.any_machine_expanded()
    }
}

/// Collapse every folder if one is expanded, else expand them all
pub fn remote_toggle_collapse_expand(app: App) {
    let expand = !app.explorer.any_machine_expanded();
    local_machine_set_expanded(expand);
    machine_wsl_set_expanded(expand);
    machine_containers_set_expanded(expand);
    machine_disks_set_expanded(app, expand);
    for f in app.explorer.remote_folders() {
        f.borrow_mut().expanded = expand;
    }
    app.explorer.remote_save();

    // Keep a visible row selected when collapsing
    let parent = app.explorer.folder_id_of(app.explorer.remote_get_selected().as_ref()).map(|f| f.borrow().id.clone());
    let disk_machine = app.explorer.machine_disks_selected_machine();
    let ctr_machine = app.explorer.machine_containers_selected_machine_row();
    if !expand {
        if let Some(r) = ctr_machine {
            remote_refresh_select(app, Some((&r.type_name(), &r.path_bytes())));
            return;
        }
    }
    if !expand && (app.explorer.local_machine_owns_selected() || app.explorer.machine_wsl_owns_selected()) {
        remote_refresh_select(app, Some((LOCAL_MACHINE_ROW, b"")));
    } else if let (false, Some(id)) = (expand, &disk_machine) {
        remote_refresh_select(app, Some((REMOTE, id)));
    } else if let (false, Some(parent)) = (expand, &parent) {
        remote_refresh_select(app, Some((REMOTE_FOLDER, parent)));
    } else {
        refresh(app);
    }
}

// ---- Modal dialogs ------------------------------------------------------

/// The main window of the application
fn app_window(app: App) -> Option<gtk4::Window> {
    app.frame.window.get().and_then(|w| w.downcast().ok())
}

/// A dialog with its title and buttons (label, response)
fn dialog_new(app: App, title: &str, buttons: &[(&str, ResponseType)]) -> AppDialog {
    let dlg = AppDialog::new(Some(title), app_window(app).as_ref());
    for &(label, response) in buttons {
        dlg.add_button(label, response);
    }
    dlg
}

/// Present the dialog and wait for its answer (`initial` when none)
fn remote_run_modal(dlg: &AppDialog, initial: ResponseType, focus: Option<&gtk4::Widget>) -> ResponseType {
    let r = dlg.run(focus);
    if r == ResponseType::None {
        initial
    } else {
        r
    }
}

fn remote_dialog_body(dlg: &AppDialog) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    bx
}

fn field_label(text: &str) -> gtk4::Label {
    let lbl = gtk4::Label::new(Some(text));
    lbl.set_xalign(0.0);
    lbl.add_css_class("field-label");
    lbl
}

fn create_labeled_entry(
    bx: &gtk4::Box,
    label_text: &str,
    initial_value: Option<&str>,
    placeholder: Option<&str>,
) -> gtk4::Entry {
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let entry = gtk4::Entry::new();
    if let Some(v) = initial_value {
        entry.set_text(v);
    }
    if let Some(p) = placeholder {
        entry.set_placeholder_text(Some(p));
    }
    row.append(&field_label(label_text));
    row.append(&entry);
    bx.append(&row);
    entry
}

/// "Folder" drop-down of the machine dialogs: the top level, then every folder
fn create_folder_dropdown(bx: &gtk4::Box, app: App, current: Option<&FolderRef>) -> gtk4::DropDown {
    let mut labels = vec![tr("Remote machines (top level)")];
    let mut selected = 0;
    for f in app.explorer.remote_folders() {
        if current.is_some_and(|c| Rc::ptr_eq(c, &f)) {
            selected = labels.len() as u32;
        }
        labels.push(text(&f.borrow().name));
    }
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let strs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let dd = gtk4::DropDown::from_strings(&strs);
    dd.set_selected(selected);
    row.append(&field_label(&tr("Folder:")));
    row.append(&dd);
    bx.append(&row);
    dd
}

impl Explorer {
    fn folder_from_dropdown(&self, dd: &gtk4::DropDown) -> Option<FolderRef> {
        let idx = dd.selected();
        if idx == 0 || idx == gtk4::INVALID_LIST_POSITION {
            return None;
        }
        self.remote_folders().get(idx as usize - 1).cloned()
    }
}

impl RemoteMachine {
    /// Put the machine in the folder (None: top level), the folder then expanded
    fn place_in_folder(&mut self, f: Option<&FolderRef>) {
        self.set_folder(f.map(|f| f.borrow()).as_deref());
        if let Some(f) = f {
            f.borrow_mut().expanded = true;
        }
    }
}

/// The six entries of the machine dialogs
struct MachineEntries {
    name: gtk4::Entry,
    host: gtk4::Entry,
    user: gtk4::Entry,
    port: gtk4::Entry,
    path: gtk4::Entry,
    key: gtk4::Entry,
}

fn entry_text(e: &gtk4::Entry) -> Vec<u8> {
    e.text().as_bytes().to_vec()
}

impl RemoteMachine {
    /// The fields of rm from the entries (host not empty)
    fn fill(&mut self, e: &MachineEntries) {
        let (host, name, user, port, path, key) = (
            entry_text(&e.host),
            entry_text(&e.name),
            entry_text(&e.user),
            entry_text(&e.port),
            entry_text(&e.path),
            entry_text(&e.key),
        );
        let or = |v: Vec<u8>, d: &[u8]| if v.is_empty() { d.to_vec() } else { v };
        self.set_name(Some(&or(name, &host)));
        self.set_host(Some(&host));
        self.set_user(Some(&user));
        let p = g::atoi(&port);
        self.port = if p > 0 { p } else { 22 };
        self.set_remote_path(Some(&or(path, b"~")));
        self.set_identity_file(Some(&key));
    }
}

/// A new machine id: the time and a random number
fn new_machine_id() -> Vec<u8> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("rem_{}_{}", now as u32, glib::random_int()).into_bytes()
}

pub fn remote_add_dialog(app: App) {
    let dlg = dialog_new(
        app,
        &tr("Add Remote Machine (SSH)"),
        &[
            (&tr("_Cancel"), ResponseType::Cancel),
            (&tr("_Save & Connect"), ResponseType::Apply),
            (&tr("_Save"), ResponseType::Ok),
        ],
    );
    dlg.set_default_response(ResponseType::Ok);
    let bx = remote_dialog_body(&dlg);
    let user = glib::user_name();
    let e = MachineEntries {
        name: create_labeled_entry(
            &bx,
            &tr("Friendly Name:"),
            Some(&tr("Dev Server")),
            Some(&tr("e.g. AWS Production")),
        ),
        host: create_labeled_entry(
            &bx,
            &tr("Host / IP Address *:"),
            Some(""),
            Some(&tr("e.g. 192.168.1.100 or dev.example.com")),
        ),
        user: create_labeled_entry(&bx, &tr("User:"), user.to_str(), Some(&tr("e.g. ubuntu, root, dev"))),
        port: create_labeled_entry(&bx, &tr("Port:"), Some("22"), Some(&tr("default: 22"))),
        path: create_labeled_entry(&bx, &tr("Remote Directory:"), Some("~"), Some(&tr("default: ~ or /var/www"))),
        key: create_labeled_entry(
            &bx,
            &tr("Identity Key Path (optional):"),
            Some(""),
            Some(&tr("e.g. ~/.ssh/id_ed25519")),
        ),
    };
    let folder_dd = create_folder_dropdown(&bx, app, app.explorer.remote_context_folder().as_ref());

    let resp = remote_run_modal(&dlg, ResponseType::Cancel, Some(e.host.upcast_ref()));
    if (resp == ResponseType::Ok || resp == ResponseType::Apply) && !e.host.text().is_empty() {
        let mut m = RemoteMachine::new();
        let f = app.explorer.folder_from_dropdown(&folder_dd);
        let id = new_machine_id();
        m.set_id(Some(&id));
        m.fill(&e);
        m.from_ssh_config = false;
        m.is_connected = false;
        m.place_in_folder(f.as_ref());
        app.explorer.add_machine(m);
        app.explorer.remote_save();
        remote_refresh_select(app, Some((REMOTE, &id)));
        if resp == ResponseType::Apply {
            dlg.destroy();
            remote_connect_machine(app, &id);
            return;
        }
    }
    dlg.destroy();
}

pub fn remote_edit_dialog(app: App) {
    if app.explorer.remote_get_selected_folder().is_some() {
        remote_edit_folder_dialog(app);
        return;
    }
    let Some(rm) = app.explorer.remote_get_selected() else { return };
    let m = rm.borrow().clone();
    let dlg = dialog_new(
        app,
        &tr("Edit Remote Machine"),
        &[(&tr("_Cancel"), ResponseType::Cancel), (&tr("_Save"), ResponseType::Ok)],
    );
    dlg.set_default_response(ResponseType::Ok);
    let bx = remote_dialog_body(&dlg);
    let value = |v: Option<Vec<u8>>| v.map(|v| text(&v));
    let e = MachineEntries {
        name: create_labeled_entry(&bx, &tr("Friendly Name:"), value(m.name_bytes()).as_deref(), Some("")),
        host: create_labeled_entry(&bx, &tr("Host / IP Address *:"), value(m.host_bytes()).as_deref(), Some("")),
        user: create_labeled_entry(&bx, &tr("User:"), value(m.user_bytes()).as_deref(), Some("")),
        port: create_labeled_entry(&bx, &tr("Port:"), Some(&m.port.to_string()), Some("")),
        path: create_labeled_entry(&bx, &tr("Remote Directory:"), value(m.remote_path_bytes()).as_deref(), Some("")),
        key: create_labeled_entry(
            &bx,
            &tr("Identity Key Path (optional):"),
            value(m.identity_file_bytes()).as_deref(),
            Some(""),
        ),
    };
    let folder_dd = create_folder_dropdown(&bx, app, app.explorer.machine_folder(&m).as_ref());
    let id = m.id_bytes().unwrap_or_default();

    let resp = remote_run_modal(&dlg, ResponseType::Cancel, Some(e.name.upcast_ref()));
    let rm = app.explorer.find_machine(&id); // the interface ran meanwhile: rm may be gone
    if resp == ResponseType::Ok && !e.host.text().is_empty() {
        if let Some(rm) = rm {
            let f = app.explorer.folder_from_dropdown(&folder_dd);
            {
                let mut m = rm.borrow_mut();
                m.fill(&e);
                m.from_ssh_config = false; // the user explicitly saved this machine
                m.place_in_folder(f.as_ref());
            }
            app.explorer.remote_save();
            remote_refresh_select(app, Some((REMOTE, &id)));
        }
    }
    dlg.destroy();
}

/// A confirmation with Cancel (the default) and Delete; true on Delete
fn remote_confirm_delete(app: App, title: &str, msg: &str) -> bool {
    let dlg = dialog_new(app, title, &[(&tr("_Cancel"), ResponseType::Cancel), (&tr("_Delete"), ResponseType::Ok)]);
    dlg.set_default_response(ResponseType::Cancel);
    let bx = remote_dialog_body(&dlg);
    let lbl = gtk4::Label::new(Some(msg));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);
    bx.append(&lbl);
    let resp = remote_run_modal(&dlg, ResponseType::Cancel, None);
    dlg.destroy();
    resp == ResponseType::Ok
}

pub fn remote_delete_selected(app: App) {
    if app.explorer.remote_get_selected_folder().is_some() {
        remote_delete_folder_selected(app);
        return;
    }
    let Some(m) = app.explorer.remote_get_selected().map(|rm| rm.borrow().clone()) else { return };
    let msg = g::printf_strs(
        tr("Are you sure you want to remove remote machine '%s' (%s)?").as_str(),
        &[&m.display_name(), &m.host_bytes().unwrap_or_default()],
    );
    let id = m.id_bytes().unwrap_or_default();
    let ok = remote_confirm_delete(app, &tr("Remove Remote Machine"), &text(&msg));
    let rm = app.explorer.find_machine(&id); // the interface ran meanwhile: rm may be gone
    if ok {
        if let Some(rm) = rm {
            let connected = rm.borrow().is_connected;
            if connected {
                remote_disconnect_machine(app, &id);
            }
            app.explorer.delete_machine(&rm);
            app.explorer.remote_save();
            refresh(app);
        }
    }
}

/// Name and icon of a folder; Some((name, icon)) on OK with a name
fn remote_folder_dialog(
    app: App,
    title: &str,
    ok_label: &str,
    init_name: Option<&str>,
    init_icon: &'static str,
) -> Option<(String, &'static str)> {
    let dlg = dialog_new(app, title, &[(&tr("_Cancel"), ResponseType::Cancel), (ok_label, ResponseType::Ok)]);
    dlg.set_default_response(ResponseType::Ok);
    let bx = remote_dialog_body(&dlg);
    let name_ent = create_labeled_entry(&bx, &tr("Name:"), init_name, Some(&tr("e.g. Production")));
    name_ent.set_activates_default(true);
    bx.append(&field_label(&tr("Icon:")));
    let picker = icon_picker::new(&NOTEBOOK_ICONS, Some(init_icon), None);
    bx.append(&picker);

    let resp = remote_run_modal(&dlg, ResponseType::Cancel, Some(name_ent.upcast_ref()));
    let mut out = None;
    if resp == ResponseType::Ok {
        let name = name_ent.text().trim_matches(|c: char| c.is_ascii_whitespace()).to_string(); // g_strstrip()
        if !name.is_empty() {
            out = Some((name, icon_picker::icon(&picker).unwrap_or(init_icon)));
        }
    }
    dlg.destroy();
    out
}

pub fn remote_new_folder_dialog(app: App) {
    if let Some((name, icon)) =
        remote_folder_dialog(app, &tr("New Remote Folder"), &tr("_Create"), None, BOOKMARK_FOLDER_ICON_DEFAULT)
    {
        let f = app.explorer.add_folder(Some(name.as_bytes()), Some(icon.as_bytes()));
        app.explorer.remote_save();
        let id = f.map(|f| f.borrow().id.clone()).unwrap_or_default();
        remote_refresh_select(app, Some((REMOTE_FOLDER, &id)));
    }
}

pub fn remote_edit_folder_dialog(app: App) {
    let Some(fo) = app.explorer.remote_get_selected_folder().map(|f| f.borrow().clone()) else { return };
    let id = fo.id.clone();
    let name = text(&fo.name);
    let answer = remote_folder_dialog(app, &tr("Edit Remote Folder"), &tr("_Save"), Some(&name), fo.icon);
    let f = app.explorer.find_folder(&id); // the interface ran meanwhile: it may be gone
    if let (Some((name, icon)), Some(f)) = (answer, f) {
        {
            let mut fo = f.borrow_mut();
            fo.name = g::until_nul(name.as_bytes()).to_vec();
            fo.icon = icon;
        }
        app.explorer.remote_save();
        remote_refresh_select(app, Some((REMOTE_FOLDER, &id)));
    }
}

pub fn remote_delete_folder_selected(app: App) {
    let Some(fo) = app.explorer.remote_get_selected_folder().map(|f| f.borrow().clone()) else { return };
    let n = app.explorer.folder_count(&fo.id);
    let name = fo.name.clone();
    let msg = if n > 0 {
        let fmt = ntr(
            "Delete the folder “%s”? Its %u machine moves to the top level.",
            "Delete the folder “%s”? Its %u machines move to the top level.",
            n as u64,
        );
        g::printf_su(&fmt, &name, &[n])
    } else {
        g::printf_s(tr("Delete the empty folder “%s”?").as_str(), &name)
    };
    let id = fo.id;
    let ok = remote_confirm_delete(app, &tr("Delete Remote Folder"), &text(&msg));
    let f = app.explorer.find_folder(&id); // the interface ran meanwhile: it may be gone
    if let (true, Some(f)) = (ok, f) {
        app.explorer.remove_folder(&f);
        app.explorer.remote_save();
        remote_refresh_select(app, None);
    }
}

// ---- Connecting and disconnecting ---------------------------------------

/// Message dialog with a Close button
fn remote_show_message(app: App, title: &str, message: &str) {
    let dlg = dialog_new(app, title, &[(&tr("_Close"), ResponseType::Ok)]);
    let bx = remote_dialog_body(&dlg);
    let lbl = gtk4::Label::new(Some(message));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);
    bx.append(&lbl);
    remote_run_modal(&dlg, ResponseType::Ok, None);
    dlg.destroy();
}

/// Switch to the files view, into the machine's folder
fn open_files(app: App, mount_point: &[u8]) {
    app.explorer.set_view(SidebarView::Files);
    reload_directory(app, mount_point);
    emit(app, AppEvent::ChromeChanged);
}

/// Connect the machine id; with open, also browse its files in the explorer
pub(crate) fn connect_machine(app: App, id: &[u8], open: bool) -> bool {
    // A copy: connecting runs the main loop (password dialog)
    let Some(m) = app.explorer.machine_copy(id) else { return false };
    let id = m.id_bytes().unwrap_or_default();
    let Some(mount_dir) = remote_mounts_dir(&id) else {
        remote_show_message(app, &tr("Connection Failed"),
                            &tr("Could not create a private folder for the machine. Check that $XDG_RUNTIME_DIR (or the temporary folder) is yours and closed to other users."));
        return false;
    };

    // Already connected: simply switch to the files view
    if let Some(mount_point) = m.mount_point_bytes().filter(|_| m.is_connected) {
        m.open_files();
        m.open_session(); // unless it is open: it may have dropped
        set_current_remote(app, Some(&id));
        open_files(app, &mount_point);
        return true;
    }

    // The master SSH connection (password asked if needed): its files are
    // then read over SFTP through it (vfs.rs), seen at mount_dir
    let result = remote_session_connect(app, &m, &mount_dir);
    let connected = result.is_ok();
    let error_text = result.err().flatten();
    let rm = app.explorer.find_machine(&id); // the interface ran meanwhile: rm may be gone
    let Some(rm) = rm.filter(|_| connected) else {
        if let (false, Some(err), Some(m)) = (connected, error_text, app.explorer.machine_copy(&id)) {
            let msg = g::printf_strs(
                tr("Could not connect to '%s' (%s):\n\n%s").as_str(),
                &[&m.display_name(), &m.host_bytes().unwrap_or_default(), &err],
            );
            remote_show_message(app, &tr("Connection Failed"), &text(&msg));
        }
        return false;
    };

    rm.borrow_mut().is_connected = true;
    machine_disks_forget(Some(&id));
    machine_containers_forget(Some(&id));
    rm.borrow_mut().set_mount_point(Some(&mount_dir));
    let m = rm.borrow().clone();
    m.open_files();

    if !open {
        // Stay in the Machines view, the machine now shown connected
        refresh(app);
        emit(app, AppEvent::ChromeChanged);
        return true;
    }
    set_current_remote(app, Some(&id));
    open_files(app, &mount_dir);
    true
}

/// Connect the machine id and browse its files; false when it did not
/// connect (or is gone)
pub fn remote_connect_machine(app: App, id: &[u8]) -> bool {
    connect_machine(app, id, true)
}

/// Disconnect the machine id; false when there is no such machine
pub fn remote_disconnect_machine(app: App, id: &[u8]) -> bool {
    let Some(rm) = app.explorer.find_machine(id) else { return false };
    let m = rm.borrow().clone();
    if let Some(mp) = m.mount_point_bytes() {
        remote_mounts_unmount(&mp);
    }
    m.close_session();
    rm.borrow_mut().clear_disk_mounts();
    let id = m.id_bytes();
    machine_disks_forget(id.as_deref());
    machine_containers_forget(id.as_deref());
    rm.borrow_mut().is_connected = false;

    let current = app.explorer.remote_id.get();
    if current == id {
        set_current_remote(app, None);
        // Fall back to home directory
        let home = glib::home_dir();
        if !home.as_os_str().is_empty() {
            reload_directory(app, &g::path_bytes(&home));
        }
    }
    refresh(app);
    emit(app, AppEvent::ChromeChanged);
    true
}

/// A shell on the machine id in a new terminal tab, connected or not: the
/// workspace stays on its own machine, so its other terminals stay where
/// they were
pub fn remote_open_terminal(app: App, id: &[u8]) {
    if let Some(id) = app.explorer.find_machine(id).and_then(|m| m.borrow().id_bytes()) {
        terminal_open_remote(app, Some(&id));
    }
}
