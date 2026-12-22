//! The Machines view (explorer/remote.rs): the local machine, the folders
//! and the remote machines (remote_store) as explorer rows, their expansion
//! remembered; the machine and folder dialogs; connecting a machine (its
//! files then browsed in the explorer) and disconnecting it. The keys, the
//! activation and the right-click menu are in remote_menu.rs.
//!
//! Rows are RowObj and the dialogs AppDialog of gtk4-rs. The machines and
//! folders are the shared values of remote_store, and AppData a raw pointer
//! (step 6). The C used the machine or folder it had before a dialog once
//! the dialog was answered (its main loop runs the interface meanwhile):
//! here it is found again by its id, and a copy is used while it runs.

use crate::core::app_events::{APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::{AppData, app_static, App};
use crate::explorer::explorer_row::{ExplorerRow, RowObj};
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::local_machine::{
    local_machine_any_expanded, local_machine_append_row, local_machine_owns_selected, local_machine_restore_expanded,
    local_machine_row_toggled, local_machine_set_expanded,
};
use crate::explorer::machine_containers::{
    machine_containers_append, machine_containers_forget, machine_containers_restore_expanded,
    machine_containers_row_toggled, machine_containers_selected_machine_row, machine_containers_set_expanded,
};
use crate::explorer::machine_disks::{
    machine_disks_any_expanded, machine_disks_append, machine_disks_forget, machine_disks_is_expanded,
    machine_disks_restore_expanded, machine_disks_row_toggled, machine_disks_selected_machine, machine_disks_set_expanded,
};
use crate::explorer::machine_wsl::{
    machine_wsl_append, machine_wsl_forget, machine_wsl_owns_selected, machine_wsl_restore_expanded,
    machine_wsl_row_toggled, machine_wsl_set_expanded,
};
use crate::explorer::remote_mounts::{remote_mounts_dir, remote_mounts_unmount};
use crate::explorer::remote_session::{
    remote_session_close, remote_session_connect, remote_session_files_open, remote_session_open_master,
};
use crate::explorer::remote_store::{
    add_folder, add_machine, delete_machine, find_folder, find_machine, folder_count, machine_copy, machine_folder,
    remote_folders, remote_machines, remote_reload_ssh_config, remote_save, remove_folder, set_current_remote,
    FolderRef, MachineRef, RemoteMachine,
};
use crate::explorer::tree_nav::{block_selection_handler, cancel_dir_scan, tree_nav_reveal, tree_nav_select_first, tree_nav_selected_row,
                                tree_nav_set_view, tree_nav_tree};
use crate::gettext::{ntr, tr};
use crate::glib::{self as g, Gboolean, FALSE, TRUE};
use std::rc::Rc;
use crate::notes::notebook_icons::NOTEBOOK_ICONS;
use crate::terminal::terminal::terminal_open_remote;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use crate::widgets::dialog::AppDialog;
use crate::widgets::icon_picker;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};

type Row = *mut ExplorerRow;

use crate::core::app_types::SIDEBAR_VIEW_FILES;
pub(crate) use crate::core::app_types::SIDEBAR_VIEW_REMOTE;
use crate::explorer::local_machine::LOCAL_MACHINE_ROW;
use crate::notes::notebook_icons::BOOKMARK_FOLDER_ICON_DEFAULT;
use crate::widgets::dialog::{APP_RESPONSE_APPLY, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

const REMOTE: &str = "remote";
const REMOTE_FOLDER: &str = "remote_folder";

// ---- The application, machines and folders (raw until step 6) -----------

fn emit(app: App, event: c_int) {
    crate::core::app_events::emit(app.as_raw(), event);
}

fn view(app: App) -> c_int {
    app.sidebar_view.get()
}

fn save(app: App) {
    remote_save(app.as_raw());
}

/// The id of a machine ("" for none)
fn machine_id(rm: &MachineRef) -> Vec<u8> {
    rm.borrow().id_bytes().unwrap_or_default()
}

/// The folder of a machine, None at the top level (or without a machine)
fn folder_id_of(app: App, rm: Option<&MachineRef>) -> Option<FolderRef> {
    rm.and_then(|m| machine_folder(app.as_raw(), &m.borrow()))
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The selected row when it is of type_
fn selected_of(app: App, type_: &str) -> Option<RowObj> {
    tree_nav_selected_row(app.as_raw()).filter(|r| r.is(type_))
}

/// The machine of the selected row, None for another row
pub fn remote_get_selected(app: *mut AppData) -> Option<MachineRef> {
    let app = app_static(app);
    selected_of(app, REMOTE).and_then(|r| find_machine(app.as_raw(), &r.path_bytes()))
}

/// The id of the machine of the selected row, None for another row
pub(crate) fn remote_selected_id(app: *mut AppData) -> Option<Vec<u8>> {
    remote_get_selected(app).map(|m| machine_id(&m))
}

/// Folder row selected in the remote view, None otherwise
pub fn remote_get_selected_folder(app: *mut AppData) -> Option<FolderRef> {
    let app = app_static(app);
    selected_of(app, REMOTE_FOLDER).and_then(|r| find_folder(app.as_raw(), &r.path_bytes()))
}

/// Folder where a new machine goes: the selected folder, or the selected machine's
fn remote_context_folder(app: App) -> Option<FolderRef> {
    remote_get_selected_folder(app.as_raw()).or_else(|| folder_id_of(app, remote_get_selected(app.as_raw()).as_ref()))
}

// ---- Rows ---------------------------------------------------------------

fn remote_append_machine_row(parent: &RowObj, app: App, m: &RemoteMachine) {
    let host = m.host_bytes().unwrap_or_default();
    let user = m.user_bytes().unwrap_or_default();
    let target = if user.is_empty() { text(&host) } else { format!("{}@{}", text(&user), text(&host)) };
    let target = glib::markup_escape_text(&target);
    let port = m.port;
    let connected = m.is_connected;
    let subtle = palette_color(PAL_FG_SUBTLE as c_int);
    let status_markup = if connected {
        format!("<span foreground=\"{}\" weight=\"bold\">\u{25cf} {}</span>  <span foreground=\"{}\">({target}:{port})</span>",
                palette_color(PAL_SUCCESS as c_int).as_str(), glib::markup_escape_text(&tr_text("Connected")),
                subtle.as_str())
    } else {
        format!("<span foreground=\"{}\">{target}:{port}</span>", subtle.as_str())
    };
    // The row path holds the machine id (see remote_get_selected())
    let name = m.display_name();
    let id = m.id_bytes().unwrap_or_default();
    let Some(row) = parent.append_container(REMOTE, &name, &name, &id) else { return };
    row.set_glyph(if connected { &b"remote-connected"[..] } else { b"remote" });
    row.set_badge(status_markup.as_bytes());
    machine_disks_append(&row, app.as_raw(), m);
    machine_containers_append(&row, app.as_raw(), Some(m), machine_disks_is_expanded(&id));
}

/// The local machine, then the folders (their machines inside), then the
/// remote machines of the top level
fn append_rows(root: &RowObj, app: App) {
    let local = local_machine_append_row(root, app.as_raw());
    machine_wsl_append(local.as_ref(), app.as_raw());
    if let Some(local) = &local {
        machine_containers_append(local, app.as_raw(), None, local_machine_any_expanded());
    }
    let (machines, folders) = (remote_machines(app.as_raw()), remote_folders(app.as_raw()));
    if machines.is_empty() && folders.is_empty() {
        root.append("-", b"", tr("No remote machines yet — press a to add one").to_bytes(), b"");
        return;
    }
    // Copies: appending rows emits signals whose handlers may read the store
    let machines: Vec<RemoteMachine> = machines.iter().map(|m| m.borrow().clone()).collect();
    for f in &folders {
        let fo = f.borrow().clone();
        // The row path holds the folder id (see remote_get_selected_folder())
        let Some(row) = root.append_container(REMOTE_FOLDER, &fo.name, &fo.name, &fo.id) else {
            continue;
        };
        row.set_glyph(fo.icon.to_bytes());
        let n = folder_count(app.as_raw(), &fo.id);
        if n > 0 {
            row.set_badge(format!("<span foreground=\"{}\">{n}</span>", palette_color(PAL_FG_FAINT as c_int).as_str()));
        }
        for m in &machines {
            if machine_folder(app.as_raw(), m).is_some_and(|mf| Rc::ptr_eq(&mf, f)) {
                remote_append_machine_row(&row, app, m);
            }
        }
        if n == 0 {
            row.append("-", b"", tr("  (empty)").to_bytes(), b"");
        }
    }
    for m in &machines {
        if machine_folder(app.as_raw(), m).is_none() {
            remote_append_machine_row(root, app, m);
        }
    }
}

/// The local machine, then the folders (their machines inside), then the
/// remote machines of the top level
///
/// # Safety
/// `root` NULL or a row, `app` NULL or the application.
pub unsafe extern "C" fn remote_append_rows(root: Row, app: *mut AppData) {
    if let (Some(root), false) = (RowObj::from_raw(root), app.is_null()) {
        append_rows(&root, app_static(app));
    }
}

/// F5 / refresh button: re-read ~/.ssh/config, then redraw the list
///
/// (`app` NULL or the application)
pub fn remote_rescan(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    remote_reload_ssh_config(app.as_raw());
    machine_disks_forget(None);
    machine_wsl_forget();
    machine_containers_forget(None);
    refresh(app);
}

/// Rebuild the list, expand the folders left expanded and select the row of
/// the given type ("remote" or "remote_folder") and id, else the first row
pub(crate) fn remote_refresh_select(app: *mut AppData, select: Option<(&str, &[u8])>) {
    let app = app_static(app);
    let Some(tree) = tree_nav_tree(app.as_raw()) else { return };
    if view(app) != SIDEBAR_VIEW_REMOTE {
        return;
    }
    // A pending directory scan would overwrite the remote listing
    cancel_dir_scan(app.as_raw());
    app.dir_scan_pending.set(false);

    block_selection_handler(app.as_raw(), true);
    tree.clear();
    let root = tree.root();
    append_rows(&root, app);
    for child in root.children() {
        let expanded = child.is(REMOTE_FOLDER) && find_folder(app.as_raw(), &child.path_bytes()).is_some_and(|f| f.borrow().expanded);
        if expanded {
            tree.set_expanded(&child, true);
        }
    }
    local_machine_restore_expanded(app.as_raw(), &root);
    machine_disks_restore_expanded(app.as_raw(), &root); // remote machines: apart from the next ones
    machine_wsl_restore_expanded(app.as_raw(), &root);
    machine_containers_restore_expanded(app.as_raw(), &root);
    block_selection_handler(app.as_raw(), false);

    let row = select.and_then(|(type_, id)| root.find(&mut |r| r.is(type_) && r.path_is(id)));
    if !row.is_some_and(|r| tree_nav_reveal(app.as_raw(), &r)) {
        tree_nav_select_first(app.as_raw());
    }
    emit(app, APP_EVENT_CHROME_CHANGED);
}

fn refresh(app: App) {
    if tree_nav_tree(app.as_raw()).is_none() || view(app) != SIDEBAR_VIEW_REMOTE {
        return;
    }
    let sel = tree_nav_selected_row(app.as_raw()).map(|s| (s.type_name(), s.path_bytes()));
    remote_refresh_select(app.as_raw(), sel.as_ref().map(|(t, p)| (t.as_str(), &p[..])));
}

/// (`app` NULL or the application)
pub fn remote_refresh(app: *mut AppData) {
    let app = app_static(app);
    refresh(app);
}

/// Expand / collapse of a folder row (remembered); FALSE for other rows
///
/// # Safety
/// `app` NULL or the application, `row` NULL or a row.
pub unsafe extern "C" fn remote_handle_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let app = app_static(app);
    let obj = RowObj::from_raw(row);
    if obj.as_ref().is_some_and(|r| machine_containers_row_toggled(app.as_raw(), r, expanded != FALSE))
        || obj.as_ref().is_some_and(|r| local_machine_row_toggled(r, expanded != FALSE))
        || obj.as_ref().is_some_and(|r| machine_wsl_row_toggled(r, expanded != FALSE))
        || obj.as_ref().is_some_and(|r| machine_disks_row_toggled(app.as_raw(), r, expanded != FALSE))
    {
        return TRUE;
    }
    let Some(row) = RowObj::from_raw(row).filter(|r| r.is(REMOTE_FOLDER)) else { return FALSE };
    let expanded = expanded != FALSE;
    let changed = find_folder(app.as_raw(), &row.path_bytes()).is_some_and(|f| {
        let mut f = f.borrow_mut();
        let changed = f.expanded != expanded;
        f.expanded = expanded;
        changed
    });
    if changed {
        save(app);
    }
    TRUE
}

fn any_expanded(app: App) -> bool {
    if local_machine_any_expanded() || machine_disks_any_expanded() {
        return true;
    }
    remote_folders(app.as_raw()).iter().any(|f| f.borrow().expanded)
}

/// TRUE when a folder is expanded: the collapse / expand toggle collapses
///
/// (`app` NULL or the application)
pub fn remote_any_expanded(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    let app = app_static(app);
    any_expanded(app)
}

/// Collapse every folder if one is expanded, else expand them all
///
/// (`app` NULL or the application)
pub fn remote_toggle_collapse_expand(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let expand = !any_expanded(app);
    local_machine_set_expanded(expand);
    machine_wsl_set_expanded(expand);
    machine_containers_set_expanded(expand);
    machine_disks_set_expanded(app.as_raw(), expand);
    for f in remote_folders(app.as_raw()) {
        f.borrow_mut().expanded = expand;
    }
    save(app);

    // Keep a visible row selected when collapsing
    let parent = folder_id_of(app, remote_get_selected(app.as_raw()).as_ref()).map(|f| f.borrow().id.clone());
    let disk_machine = machine_disks_selected_machine(app.as_raw());
    let ctr_machine = machine_containers_selected_machine_row(app.as_raw());
    if !expand {
        if let Some(r) = ctr_machine {
            remote_refresh_select(app.as_raw(), Some((&r.type_name(), &r.path_bytes())));
            return;
        }
    }
    if !expand && (local_machine_owns_selected(app.as_raw()) || machine_wsl_owns_selected(app.as_raw())) {
        remote_refresh_select(app.as_raw(), Some((LOCAL_MACHINE_ROW.to_str().unwrap_or_default(), b"")));
    } else if let (false, Some(id)) = (expand, &disk_machine) {
        remote_refresh_select(app.as_raw(), Some((REMOTE, id)));
    } else if let (false, Some(parent)) = (expand, &parent) {
        remote_refresh_select(app.as_raw(), Some((REMOTE_FOLDER, parent)));
    } else {
        refresh(app);
    }
}

// ---- Modal dialogs ------------------------------------------------------

/// The main window of the application
fn app_window(app: App) -> Option<gtk4::Window> {
    // SAFETY: the application (step 6); NULL or its window
    let w: Option<gtk4::Widget> = unsafe { from_glib_none(app.window.ptr().cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

/// A dialog with its title and buttons (label, response)
fn dialog_new(app: App, title: &str, buttons: &[(&str, c_int)]) -> AppDialog {
    let dlg = AppDialog::new(Some(title), app_window(app).as_ref());
    for &(label, response) in buttons {
        dlg.add_button(label, response);
    }
    dlg
}

/// Present the dialog and wait for its answer (`initial` when none)
fn remote_run_modal(dlg: &AppDialog, initial: c_int, focus: Option<&gtk4::Widget>) -> c_int {
    let r = dlg.run(focus);
    if r == gtk4::ffi::GTK_RESPONSE_NONE {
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

fn create_labeled_entry(bx: &gtk4::Box, label_text: &str, initial_value: Option<&str>, placeholder: Option<&str>)
                        -> gtk4::Entry {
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
    let mut labels = vec![tr_text("Remote machines (top level)")];
    let mut selected = 0;
    for f in remote_folders(app.as_raw()) {
        if current.is_some_and(|c| Rc::ptr_eq(c, &f)) {
            selected = labels.len() as c_uint;
        }
        labels.push(text(&f.borrow().name));
    }
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let strs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let dd = gtk4::DropDown::from_strings(&strs);
    dd.set_selected(selected);
    row.append(&field_label(&tr_text("Folder:")));
    row.append(&dd);
    bx.append(&row);
    dd
}

fn folder_from_dropdown(app: App, dd: &gtk4::DropDown) -> Option<FolderRef> {
    let idx = dd.selected();
    if idx == 0 || idx == gtk4::INVALID_LIST_POSITION {
        return None;
    }
    remote_folders(app.as_raw()).get(idx as usize - 1).cloned()
}

/// Put the machine in the folder (None: top level), the folder then expanded
fn place_in_folder(m: &mut RemoteMachine, f: Option<&FolderRef>) {
    m.set_folder(f.map(|f| f.borrow()).as_deref());
    if let Some(f) = f {
        f.borrow_mut().expanded = true;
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

/// The fields of rm from the entries (host not empty)
fn fill_machine(m: &mut RemoteMachine, e: &MachineEntries) {
    let (host, name, user, port, path, key) =
        (entry_text(&e.host), entry_text(&e.name), entry_text(&e.user), entry_text(&e.port), entry_text(&e.path),
         entry_text(&e.key));
    let or = |v: Vec<u8>, d: &[u8]| if v.is_empty() { d.to_vec() } else { v };
    m.set_name(Some(&or(name, &host)));
    m.set_host(Some(&host));
    m.set_user(Some(&user));
    let p = g::atoi(&port);
    m.port = if p > 0 { p } else { 22 };
    m.set_remote_path(Some(&or(path, b"~")));
    m.set_identity_file(Some(&key));
}

/// A new machine id: the time and a random number
fn new_machine_id() -> Vec<u8> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("rem_{}_{}", now as c_uint, glib::random_int()).into_bytes()
}

/// (`app` NULL or the application)
pub fn remote_add_dialog(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let dlg = dialog_new(app, &tr_text("Add Remote Machine (SSH)"), &[
        (&tr_text("_Cancel"), APP_RESPONSE_CANCEL),
        (&tr_text("_Save & Connect"), APP_RESPONSE_APPLY),
        (&tr_text("_Save"), APP_RESPONSE_OK),
    ]);
    dlg.set_default_response(APP_RESPONSE_OK);
    let bx = remote_dialog_body(&dlg);
    let user = glib::user_name();
    let e = MachineEntries {
        name: create_labeled_entry(&bx, &tr_text("Friendly Name:"), Some(&tr_text("Dev Server")),
                                   Some(&tr_text("e.g. AWS Production"))),
        host: create_labeled_entry(&bx, &tr_text("Host / IP Address *:"), Some(""),
                                   Some(&tr_text("e.g. 192.168.1.100 or dev.example.com"))),
        user: create_labeled_entry(&bx, &tr_text("User:"), user.to_str(), Some(&tr_text("e.g. ubuntu, root, dev"))),
        port: create_labeled_entry(&bx, &tr_text("Port:"), Some("22"), Some(&tr_text("default: 22"))),
        path: create_labeled_entry(&bx, &tr_text("Remote Directory:"), Some("~"), Some(&tr_text("default: ~ or /var/www"))),
        key: create_labeled_entry(&bx, &tr_text("Identity Key Path (optional):"), Some(""),
                                  Some(&tr_text("e.g. ~/.ssh/id_ed25519"))),
    };
    let folder_dd = create_folder_dropdown(&bx, app, remote_context_folder(app).as_ref());

    let resp = remote_run_modal(&dlg, APP_RESPONSE_CANCEL, Some(e.host.upcast_ref()));
    if (resp == APP_RESPONSE_OK || resp == APP_RESPONSE_APPLY) && !e.host.text().is_empty() {
        let mut m = RemoteMachine::new();
        let f = folder_from_dropdown(app, &folder_dd);
        let id = new_machine_id();
        m.set_id(Some(&id));
        fill_machine(&mut m, &e);
        m.from_ssh_config = false;
        m.is_connected = false;
        place_in_folder(&mut m, f.as_ref());
        add_machine(app.as_raw(), m);
        save(app);
        remote_refresh_select(app.as_raw(), Some((REMOTE, &id)));
        if resp == APP_RESPONSE_APPLY {
            dlg.destroy();
            remote_connect_machine(app.as_raw(), &id);
            return;
        }
    }
    dlg.destroy();
}

/// (`app` NULL or the application)
pub fn remote_edit_dialog(app: *mut AppData) {
    let app = app_static(app);
    if remote_get_selected_folder(app.as_raw()).is_some() {
        remote_edit_folder_dialog(app.as_raw());
        return;
    }
    let Some(rm) = remote_get_selected(app.as_raw()) else { return };
    let m = rm.borrow().clone();
    let dlg = dialog_new(app, &tr_text("Edit Remote Machine"), &[
        (&tr_text("_Cancel"), APP_RESPONSE_CANCEL),
        (&tr_text("_Save"), APP_RESPONSE_OK),
    ]);
    dlg.set_default_response(APP_RESPONSE_OK);
    let bx = remote_dialog_body(&dlg);
    let value = |v: Option<Vec<u8>>| v.map(|v| text(&v));
    let e = MachineEntries {
        name: create_labeled_entry(&bx, &tr_text("Friendly Name:"), value(m.name_bytes()).as_deref(), Some("")),
        host: create_labeled_entry(&bx, &tr_text("Host / IP Address *:"), value(m.host_bytes()).as_deref(), Some("")),
        user: create_labeled_entry(&bx, &tr_text("User:"), value(m.user_bytes()).as_deref(), Some("")),
        port: create_labeled_entry(&bx, &tr_text("Port:"), Some(&m.port.to_string()), Some("")),
        path: create_labeled_entry(&bx, &tr_text("Remote Directory:"), value(m.remote_path_bytes()).as_deref(), Some("")),
        key: create_labeled_entry(&bx, &tr_text("Identity Key Path (optional):"), value(m.identity_file_bytes()).as_deref(),
                                  Some("")),
    };
    let folder_dd = create_folder_dropdown(&bx, app, machine_folder(app.as_raw(), &m).as_ref());
    let id = m.id_bytes().unwrap_or_default();

    let resp = remote_run_modal(&dlg, APP_RESPONSE_CANCEL, Some(e.name.upcast_ref()));
    let rm = find_machine(app.as_raw(), &id); // the interface ran meanwhile: rm may be gone
    if resp == APP_RESPONSE_OK && !e.host.text().is_empty() {
        if let Some(rm) = rm {
            let f = folder_from_dropdown(app, &folder_dd);
            {
                let mut m = rm.borrow_mut();
                fill_machine(&mut m, &e);
                m.from_ssh_config = false; // the user explicitly saved this machine
                place_in_folder(&mut m, f.as_ref());
            }
            save(app);
            remote_refresh_select(app.as_raw(), Some((REMOTE, &id)));
        }
    }
    dlg.destroy();
}

/// A confirmation with Cancel (the default) and Delete; true on Delete
fn remote_confirm_delete(app: App, title: &str, msg: &str) -> bool {
    let dlg = dialog_new(app, title, &[(&tr_text("_Cancel"), APP_RESPONSE_CANCEL), (&tr_text("_Delete"), APP_RESPONSE_OK)]);
    dlg.set_default_response(APP_RESPONSE_CANCEL);
    let bx = remote_dialog_body(&dlg);
    let lbl = gtk4::Label::new(Some(msg));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);
    bx.append(&lbl);
    let resp = remote_run_modal(&dlg, APP_RESPONSE_CANCEL, None);
    dlg.destroy();
    resp == APP_RESPONSE_OK
}

/// (`app` NULL or the application)
pub fn remote_delete_selected(app: *mut AppData) {
    let app = app_static(app);
    if remote_get_selected_folder(app.as_raw()).is_some() {
        remote_delete_folder_selected(app.as_raw());
        return;
    }
    let Some(m) = remote_get_selected(app.as_raw()).map(|rm| rm.borrow().clone()) else { return };
    let msg = g::printf_strs(tr("Are you sure you want to remove remote machine '%s' (%s)?").as_c_str(),
                             &[&m.display_name(), &m.host_bytes().unwrap_or_default()]);
    let id = m.id_bytes().unwrap_or_default();
    let ok = remote_confirm_delete(app, &tr_text("Remove Remote Machine"), &text(&msg));
    let rm = find_machine(app.as_raw(), &id); // the interface ran meanwhile: rm may be gone
    if ok {
        if let Some(rm) = rm {
            let connected = rm.borrow().is_connected;
            if connected {
                remote_disconnect_machine(app.as_raw(), &id);
            }
            delete_machine(app.as_raw(), &rm);
            save(app);
            refresh(app);
        }
    }
}

/// Name and icon of a folder; Some((name, icon)) on OK with a name
fn remote_folder_dialog(app: App, title: &str, ok_label: &str, init_name: Option<&str>, init_icon: &'static CStr)
                        -> Option<(String, &'static CStr)> {
    let dlg = dialog_new(app, title, &[(&tr_text("_Cancel"), APP_RESPONSE_CANCEL), (ok_label, APP_RESPONSE_OK)]);
    dlg.set_default_response(APP_RESPONSE_OK);
    let bx = remote_dialog_body(&dlg);
    let name_ent = create_labeled_entry(&bx, &tr_text("Name:"), init_name, Some(&tr_text("e.g. Production")));
    name_ent.set_activates_default(true);
    bx.append(&field_label(&tr_text("Icon:")));
    let picker = icon_picker::new(&NOTEBOOK_ICONS, Some(init_icon), None);
    bx.append(&picker);

    let resp = remote_run_modal(&dlg, APP_RESPONSE_CANCEL, Some(name_ent.upcast_ref()));
    let mut out = None;
    if resp == APP_RESPONSE_OK {
        let name = name_ent.text().trim_matches(|c: char| c.is_ascii_whitespace()).to_string(); // g_strstrip()
        if !name.is_empty() {
            out = Some((name, icon_picker::icon(&picker).unwrap_or(init_icon)));
        }
    }
    dlg.destroy();
    out
}

/// (`app` NULL or the application)
pub fn remote_new_folder_dialog(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if let Some((name, icon)) = remote_folder_dialog(app, &tr_text("New Remote Folder"), &tr_text("_Create"), None,
                                                     BOOKMARK_FOLDER_ICON_DEFAULT)
    {
        let f = add_folder(app.as_raw(), Some(name.as_bytes()), Some(icon.to_bytes()));
        save(app);
        let id = f.map(|f| f.borrow().id.clone()).unwrap_or_default();
        remote_refresh_select(app.as_raw(), Some((REMOTE_FOLDER, &id)));
    }
}

/// (`app` NULL or the application)
pub fn remote_edit_folder_dialog(app: *mut AppData) {
    let app = app_static(app);
    let Some(fo) = remote_get_selected_folder(app.as_raw()).map(|f| f.borrow().clone()) else { return };
    let id = fo.id.clone();
    let name = text(&fo.name);
    let answer = remote_folder_dialog(app, &tr_text("Edit Remote Folder"), &tr_text("_Save"), Some(&name), fo.icon);
    let f = find_folder(app.as_raw(), &id); // the interface ran meanwhile: it may be gone
    if let (Some((name, icon)), Some(f)) = (answer, f) {
        {
            let mut fo = f.borrow_mut();
            fo.name = g::until_nul(name.as_bytes()).to_vec();
            fo.icon = icon;
        }
        save(app);
        remote_refresh_select(app.as_raw(), Some((REMOTE_FOLDER, &id)));
    }
}

/// (`app` NULL or the application)
pub fn remote_delete_folder_selected(app: *mut AppData) {
    let app = app_static(app);
    let Some(fo) = remote_get_selected_folder(app.as_raw()).map(|f| f.borrow().clone()) else { return };
    let n = folder_count(app.as_raw(), &fo.id);
    let name = fo.name.clone();
    let msg = if n > 0 {
        let fmt = ntr("Delete the folder “%s”? Its %u machine moves to the top level.",
                      "Delete the folder “%s”? Its %u machines move to the top level.", n as u64);
        g::printf_su(&fmt, &name, &[n])
    } else {
        g::printf_s(tr("Delete the empty folder “%s”?").as_c_str(), &name)
    };
    let id = fo.id;
    let ok = remote_confirm_delete(app, &tr_text("Delete Remote Folder"), &text(&msg));
    let f = find_folder(app.as_raw(), &id); // the interface ran meanwhile: it may be gone
    if let (true, Some(f)) = (ok, f) {
        remove_folder(app.as_raw(), &f);
        save(app);
        remote_refresh_select(app.as_raw(), None);
    }
}

// ---- Connecting and disconnecting ---------------------------------------

/// Message dialog with a Close button
fn remote_show_message(app: App, title: &str, message: &str) {
    let dlg = dialog_new(app, title, &[(&tr_text("_Close"), APP_RESPONSE_OK)]);
    let bx = remote_dialog_body(&dlg);
    let lbl = gtk4::Label::new(Some(message));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);
    bx.append(&lbl);
    remote_run_modal(&dlg, APP_RESPONSE_OK, None);
    dlg.destroy();
}

/// Switch to the files view, into the machine's folder
fn open_files(app: App, mount_point: &[u8]) {
    tree_nav_set_view(app.as_raw(), SIDEBAR_VIEW_FILES);
    let m = g::cstring(mount_point);
    // SAFETY: the application, a C string
    unsafe { reload_directory(app.as_raw(), m.as_ptr()) };
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Connect the machine id; with open, also browse its files in the explorer
pub(crate) fn connect_machine(app: *mut AppData, id: &[u8], open: bool) -> bool {
    // A copy: connecting runs the main loop (password dialog)
    let Some(m) = machine_copy(app, id).filter(|_| !app.is_null()) else { return false };
    let app = app_static(app);
    let id = m.id_bytes().unwrap_or_default();
    let Some(mount_dir) = remote_mounts_dir(&id) else {
        remote_show_message(app, &tr_text("Connection Failed"),
                            &tr_text("Could not create a private folder for the machine. Check that $XDG_RUNTIME_DIR (or the temporary folder) is yours and closed to other users."));
        return false;
    };

    // Already connected: simply switch to the files view
    if let Some(mount_point) = m.mount_point_bytes().filter(|_| m.is_connected) {
        remote_session_files_open(&m);
        remote_session_open_master(&m); // unless it is open: it may have dropped
        set_current_remote(app.as_raw(), Some(&id));
        open_files(app, &mount_point);
        return true;
    }

    // The master SSH connection (password asked if needed): its files are
    // then read over SFTP through it (vfs.rs), seen at mount_dir
    let result = remote_session_connect(app.as_raw(), &m, &mount_dir);
    let connected = result.is_ok();
    let error_text = result.err().flatten();
    let rm = find_machine(app.as_raw(), &id); // the interface ran meanwhile: rm may be gone
    let Some(rm) = rm.filter(|_| connected) else {
        if let (false, Some(err), Some(m)) = (connected, error_text, machine_copy(app.as_raw(), &id)) {
            let msg = g::printf_strs(tr("Could not connect to '%s' (%s):\n\n%s").as_c_str(),
                                     &[&m.display_name(), &m.host_bytes().unwrap_or_default(), &err]);
            remote_show_message(app, &tr_text("Connection Failed"), &text(&msg));
        }
        return false;
    };

    rm.borrow_mut().is_connected = true;
    machine_disks_forget(Some(&id));
    machine_containers_forget(Some(&id));
    rm.borrow_mut().set_mount_point(Some(&mount_dir));
    let m = rm.borrow().clone();
    remote_session_files_open(&m);

    if !open {
        // Stay in the Machines view, the machine now shown connected
        refresh(app);
        emit(app, APP_EVENT_CHROME_CHANGED);
        return true;
    }
    set_current_remote(app.as_raw(), Some(&id));
    open_files(app, &mount_dir);
    true
}

/// Connect the machine id and browse its files; false when it did not
/// connect (or is gone)
pub fn remote_connect_machine(app: *mut AppData, id: &[u8]) -> bool {
    connect_machine(app, id, true)
}

/// Disconnect the machine id; false when there is no such machine
pub fn remote_disconnect_machine(app: *mut AppData, id: &[u8]) -> bool {
    let app = app_static(app);
    let Some(rm) = find_machine(app.as_raw(), id) else { return false };
    let m = rm.borrow().clone();
    if let Some(mp) = m.mount_point_bytes() {
        remote_mounts_unmount(&mp);
    }
    remote_session_close(&m);
    rm.borrow_mut().clear_disk_mounts();
    let id = m.id_bytes();
    machine_disks_forget(id.as_deref());
    machine_containers_forget(id.as_deref());
    rm.borrow_mut().is_connected = false;

    let current = app.current_remote_id.get();
    if current == id {
        set_current_remote(app.as_raw(), None);
        // Fall back to home directory
        let home = glib::home_dir();
        if !home.as_os_str().is_empty() {
            let h = g::cstring(&g::path_bytes(&home));
            // SAFETY: the application, a C string
            unsafe { reload_directory(app.as_raw(), h.as_ptr()) };
        }
    }
    refresh(app);
    emit(app, APP_EVENT_CHROME_CHANGED);
    true
}

/// A shell on the machine id in a new terminal tab, connected or not: the
/// workspace stays on its own machine, so its other terminals stay where
/// they were
pub fn remote_open_terminal(app: *mut AppData, id: &[u8]) {
    if app.is_null() {
        return;
    }
    if let Some(id) = find_machine(app, id).and_then(|m| m.borrow().id_bytes()) {
        terminal_open_remote(app, Some(&id));
    }
}
