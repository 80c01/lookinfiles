//! The Machines view (explorer/remote.rs): the local machine, the folders
//! and the remote machines (remote_store) as explorer rows, their expansion
//! remembered; the machine and folder dialogs; connecting a machine (its
//! files then browsed in the explorer) and disconnecting it. The keys, the
//! activation and the right-click menu are in remote_menu.rs.
//!
//! Rows are RowObj and the dialogs AppDialog of gtk4-rs. The machines and
//! folders stay the C structures of remote_store (pointers of its lists),
//! and AppData a raw pointer (step 6). The C used the machine or folder it
//! had before a dialog once the dialog was answered (its main loop runs the
//! interface meanwhile): here it is found again by its id.

use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::AppData;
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
    find_folder, find_machine, remote_folder_add, remote_folder_count, remote_folder_remove, remote_folders,
    remote_machine_add, remote_machine_clear_disk_mounts, remote_machine_delete, remote_machine_folder,
    remote_machine_set_folder, remote_machines, remote_reload_ssh_config, remote_save, RemoteFolder, RemoteMachine,
};
use crate::explorer::tree_nav::{block_selection_handler, cancel_dir_scan, tree_nav_reveal, tree_nav_select_first, tree_nav_selected_row,
                                tree_nav_set_view, tree_nav_tree};
use crate::gettext::{ntr, tr};
use crate::glib::{self as g, Gboolean, FALSE, TRUE};
use crate::notes::notebook_icons::NOTEBOOK_ICONS;
use crate::terminal::terminal::terminal_open_remote;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use crate::widgets::dialog::AppDialog;
use crate::widgets::icon_picker;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::null_mut;

type Row = *mut ExplorerRow;

use crate::core::app_types::SIDEBAR_VIEW_FILES;
pub(crate) use crate::core::app_types::SIDEBAR_VIEW_REMOTE;
use crate::explorer::local_machine::LOCAL_MACHINE_ROW;
use crate::notes::notebook_icons::BOOKMARK_FOLDER_ICON_DEFAULT;
use crate::widgets::dialog::{APP_RESPONSE_APPLY, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

const REMOTE: &str = "remote";
const REMOTE_FOLDER: &str = "remote_folder";

// ---- The application, machines and folders (raw until step 6) -----------

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: the application (step 6)
    unsafe { app_emit(app, event) };
}

fn view(app: *mut AppData) -> c_int {
    // SAFETY: the application (step 6)
    unsafe { (*app).sidebar_view }
}

/// The machine behind a pointer of the store
fn machine<'a>(rm: *mut RemoteMachine) -> Option<&'a mut RemoteMachine> {
    // SAFETY: NULL or a live machine of the store (main thread); never kept
    // across a call that can change the store
    unsafe { rm.as_mut() }
}

fn folder<'a>(f: *mut RemoteFolder) -> Option<&'a mut RemoteFolder> {
    // SAFETY: NULL or a live folder of the store, as above
    unsafe { f.as_mut() }
}

fn folder_of(app: *mut AppData, rm: *mut RemoteMachine) -> *mut RemoteFolder {
    // SAFETY: the application, NULL or one of its machines
    unsafe { remote_machine_folder(app, rm) }
}

fn folder_count(app: *mut AppData, f: *mut RemoteFolder) -> c_uint {
    // SAFETY: the application, NULL or one of its folders
    unsafe { remote_folder_count(app, f) }
}

fn save(app: *mut AppData) {
    // SAFETY: the application
    unsafe { remote_save(app) };
}

/// The id of a machine or folder ("" for none)
fn machine_id(rm: *mut RemoteMachine) -> Vec<u8> {
    machine(rm).and_then(|m| m.id_bytes()).unwrap_or_default()
}

fn folder_id(f: *mut RemoteFolder) -> Vec<u8> {
    folder(f).and_then(|f| f.id_bytes()).unwrap_or_default()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The selected row when it is of type_
fn selected_of(app: *mut AppData, type_: &str) -> Option<RowObj> {
    if app.is_null() {
        return None;
    }
    tree_nav_selected_row(app).filter(|r| r.is(type_))
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_get_selected(app: *mut AppData) -> *mut RemoteMachine {
    selected_of(app, REMOTE).map_or(null_mut(), |r| find_machine(app, &r.path_bytes()))
}

/// Folder row selected in the remote view, NULL otherwise
pub(crate) fn remote_get_selected_folder(app: *mut AppData) -> *mut RemoteFolder {
    selected_of(app, REMOTE_FOLDER).map_or(null_mut(), |r| find_folder(app, &r.path_bytes()))
}

fn selected_machine(app: *mut AppData) -> *mut RemoteMachine {
    // SAFETY: NULL or the application
    unsafe { remote_get_selected(app) }
}

/// Folder where a new machine goes: the selected folder, or the selected machine's
fn remote_context_folder(app: *mut AppData) -> *mut RemoteFolder {
    let f = remote_get_selected_folder(app);
    if f.is_null() {
        folder_of(app, selected_machine(app))
    } else {
        f
    }
}

// ---- Rows ---------------------------------------------------------------

fn remote_append_machine_row(parent: &RowObj, app: *mut AppData, rm: *mut RemoteMachine) {
    let Some(m) = machine(rm) else { return };
    let host = m.host_bytes().unwrap_or_default();
    let user = m.user_bytes().unwrap_or_default();
    let target = if user.is_empty() { text(&host) } else { format!("{}@{}", text(&user), text(&host)) };
    let target = glib::markup_escape_text(&target);
    let port = m.port;
    let connected = m.is_connected != FALSE;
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
    let cid = g::cstring(&id);
    // SAFETY: a live row, the application and one of its machines
    unsafe {
        machine_disks_append(row.as_raw(), app, rm);
        machine_containers_append(row.as_raw(), app, rm, machine_disks_is_expanded(cid.as_ptr()));
    }
}

/// The local machine, then the folders (their machines inside), then the
/// remote machines of the top level
fn append_rows(root: &RowObj, app: *mut AppData) {
    // SAFETY: a live row, the application
    unsafe {
        let local = local_machine_append_row(root.as_raw(), app);
        machine_wsl_append(local, app);
        machine_containers_append(local, app, null_mut(), local_machine_any_expanded());
    }
    let (machines, folders) = (remote_machines(app), remote_folders(app));
    if machines.is_empty() && folders.is_empty() {
        root.append("-", b"", tr("No remote machines yet — press a to add one").to_bytes(), b"");
        return;
    }
    for &f in &folders {
        let Some(fo) = folder(f) else { continue };
        // The row path holds the folder id (see remote_get_selected_folder())
        let name = fo.name_bytes().unwrap_or_default();
        let Some(row) = root.append_container(REMOTE_FOLDER, &name, &name, fo.id_bytes().unwrap_or_default()) else {
            continue;
        };
        row.set_glyph(fo.icon_bytes().unwrap_or_default());
        let n = folder_count(app, f);
        if n > 0 {
            row.set_badge(format!("<span foreground=\"{}\">{n}</span>", palette_color(PAL_FG_FAINT as c_int).as_str()));
        }
        for &rm in &machines {
            if folder_of(app, rm) == f {
                remote_append_machine_row(&row, app, rm);
            }
        }
        if n == 0 {
            row.append("-", b"", tr("  (empty)").to_bytes(), b"");
        }
    }
    for &rm in &machines {
        if folder_of(app, rm).is_null() {
            remote_append_machine_row(root, app, rm);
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
        append_rows(&root, app);
    }
}

/// F5 / refresh button: re-read ~/.ssh/config, then redraw the list
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_rescan(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    remote_reload_ssh_config(app);
    machine_disks_forget(std::ptr::null());
    machine_wsl_forget();
    machine_containers_forget(std::ptr::null());
    refresh(app);
}

/// Rebuild the list, expand the folders left expanded and select the row of
/// the given type ("remote" or "remote_folder") and id, else the first row
pub(crate) fn remote_refresh_select(app: *mut AppData, select: Option<(&str, &[u8])>) {
    let Some(tree) = tree_nav_tree(app) else { return };
    if view(app) != SIDEBAR_VIEW_REMOTE {
        return;
    }
    // A pending directory scan would overwrite the remote listing
    cancel_dir_scan(app);
    // SAFETY: the application (step 6)
    unsafe { (*app).dir_scan_pending = FALSE };

    block_selection_handler(app, true);
    tree.clear();
    let root = tree.root();
    append_rows(&root, app);
    for child in root.children() {
        let f = if child.is(REMOTE_FOLDER) { find_folder(app, &child.path_bytes()) } else { null_mut() };
        if folder(f).is_some_and(|f| f.expanded != FALSE) {
            tree.set_expanded(&child, true);
        }
    }
    // SAFETY: the application, its live root
    unsafe {
        local_machine_restore_expanded(app, root.as_raw());
        machine_wsl_restore_expanded(app, root.as_raw());
        machine_disks_restore_expanded(app, root.as_raw());
        machine_containers_restore_expanded(app, root.as_raw());
    }
    block_selection_handler(app, false);

    let row = select.and_then(|(type_, id)| root.find(&mut |r| r.is(type_) && r.path_is(id)));
    if !row.is_some_and(|r| tree_nav_reveal(app, &r)) {
        tree_nav_select_first(app);
    }
    emit(app, APP_EVENT_CHROME_CHANGED);
}

fn refresh(app: *mut AppData) {
    if app.is_null() || tree_nav_tree(app).is_none() || view(app) != SIDEBAR_VIEW_REMOTE {
        return;
    }
    let sel = tree_nav_selected_row(app).map(|s| (s.type_name(), s.path_bytes()));
    remote_refresh_select(app, sel.as_ref().map(|(t, p)| (t.as_str(), &p[..])));
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_refresh(app: *mut AppData) {
    refresh(app);
}

/// Expand / collapse of a folder row (remembered); FALSE for other rows
///
/// # Safety
/// `app` NULL or the application, `row` NULL or a row.
pub unsafe extern "C" fn remote_handle_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    if machine_containers_row_toggled(app, row, expanded) != FALSE
        || local_machine_row_toggled(row, expanded) != FALSE
        || machine_wsl_row_toggled(row, expanded) != FALSE
        || machine_disks_row_toggled(app, row, expanded) != FALSE
    {
        return TRUE;
    }
    let Some(row) = RowObj::from_raw(row).filter(|r| !app.is_null() && r.is(REMOTE_FOLDER)) else { return FALSE };
    if let Some(f) = folder(find_folder(app, &row.path_bytes())).filter(|f| f.expanded != expanded) {
        f.expanded = expanded;
        save(app);
    }
    TRUE
}

fn any_expanded(app: *mut AppData) -> bool {
    if local_machine_any_expanded() != FALSE || machine_disks_any_expanded() != FALSE {
        return true;
    }
    remote_folders(app).into_iter().filter_map(folder).any(|f| f.expanded != FALSE)
}

/// TRUE when a folder is expanded: the collapse / expand toggle collapses
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_any_expanded(app: *mut AppData) -> Gboolean {
    any_expanded(app) as Gboolean
}

/// Collapse every folder if one is expanded, else expand them all
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_toggle_collapse_expand(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let expand = !any_expanded(app);
    let e = expand as Gboolean;
    local_machine_set_expanded(e);
    machine_wsl_set_expanded(e);
    machine_containers_set_expanded(e);
    machine_disks_set_expanded(app, e);
    for f in remote_folders(app).into_iter().filter_map(folder) {
        f.expanded = e;
    }
    save(app);

    // Keep a visible row selected when collapsing
    let parent = folder_of(app, selected_machine(app));
    let disk_machine = g::cstr(machine_disks_selected_machine(app)).map(<[u8]>::to_vec);
    let ctr_machine = RowObj::from_raw(machine_containers_selected_machine_row(app));
    if !expand {
        if let Some(r) = ctr_machine {
            remote_refresh_select(app, Some((&r.type_name(), &r.path_bytes())));
            return;
        }
    }
    if !expand && (local_machine_owns_selected(app) != FALSE || machine_wsl_owns_selected(app) != FALSE) {
        remote_refresh_select(app, Some((LOCAL_MACHINE_ROW.to_str().unwrap_or_default(), b"")));
    } else if let (false, Some(id)) = (expand, &disk_machine) {
        remote_refresh_select(app, Some((REMOTE, id)));
    } else if !expand && !parent.is_null() {
        remote_refresh_select(app, Some((REMOTE_FOLDER, &folder_id(parent))));
    } else {
        refresh(app);
    }
}

// ---- Modal dialogs ------------------------------------------------------

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    // SAFETY: the application (step 6); NULL or its window
    let w: Option<gtk4::Widget> = unsafe { from_glib_none((*app).window.cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

/// A dialog with its title and buttons (label, response)
fn dialog_new(app: *mut AppData, title: &str, buttons: &[(&str, c_int)]) -> AppDialog {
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
fn create_folder_dropdown(bx: &gtk4::Box, app: *mut AppData, current: *mut RemoteFolder) -> gtk4::DropDown {
    let mut labels = vec![tr_text("Remote machines (top level)")];
    let mut selected = 0;
    for f in remote_folders(app) {
        if f == current {
            selected = labels.len() as c_uint;
        }
        labels.push(text(&folder(f).and_then(|f| f.name_bytes()).unwrap_or_default()));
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

fn folder_from_dropdown(app: *mut AppData, dd: &gtk4::DropDown) -> *mut RemoteFolder {
    let idx = dd.selected();
    if idx == 0 || idx == gtk4::INVALID_LIST_POSITION {
        return null_mut();
    }
    remote_folders(app).get(idx as usize - 1).copied().unwrap_or(null_mut())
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

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_add_dialog(app: *mut AppData) {
    if app.is_null() {
        return;
    }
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
    let folder_dd = create_folder_dropdown(&bx, app, remote_context_folder(app));

    let resp = remote_run_modal(&dlg, APP_RESPONSE_CANCEL, Some(e.host.upcast_ref()));
    if (resp == APP_RESPONSE_OK || resp == APP_RESPONSE_APPLY) && !e.host.text().is_empty() {
        let rm = RemoteMachine::alloc();
        let f = folder_from_dropdown(app, &folder_dd);
        if let Some(m) = machine(rm) {
            m.set_id(Some(&new_machine_id()));
            fill_machine(m, &e);
            m.from_ssh_config = FALSE;
            m.is_connected = FALSE;
        }
        remote_machine_set_folder(rm, f);
        if let Some(f) = folder(f) {
            f.expanded = TRUE;
        }
        remote_machine_add(app, rm);
        save(app);
        let id = machine_id(rm);
        remote_refresh_select(app, Some((REMOTE, &id)));
        if resp == APP_RESPONSE_APPLY {
            dlg.destroy();
            remote_connect_machine(app, rm);
            return;
        }
    }
    dlg.destroy();
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_edit_dialog(app: *mut AppData) {
    if !remote_get_selected_folder(app).is_null() {
        remote_edit_folder_dialog(app);
        return;
    }
    let rm = remote_get_selected(app);
    let Some(m) = machine(rm) else { return };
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
    let folder_dd = create_folder_dropdown(&bx, app, folder_of(app, rm));
    let id = m.id_bytes().unwrap_or_default();

    let resp = remote_run_modal(&dlg, APP_RESPONSE_CANCEL, Some(e.name.upcast_ref()));
    let rm = find_machine(app, &id); // the interface ran meanwhile: rm may be gone
    if resp == APP_RESPONSE_OK && !e.host.text().is_empty() {
        if let Some(m) = machine(rm) {
            fill_machine(m, &e);
            m.from_ssh_config = FALSE; // the user explicitly saved this machine
            let f = folder_from_dropdown(app, &folder_dd);
            remote_machine_set_folder(rm, f);
            if let Some(f) = folder(f) {
                f.expanded = TRUE;
            }
            save(app);
            remote_refresh_select(app, Some((REMOTE, &id)));
        }
    }
    dlg.destroy();
}

/// A confirmation with Cancel (the default) and Delete; true on Delete
fn remote_confirm_delete(app: *mut AppData, title: &str, msg: &str) -> bool {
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

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_delete_selected(app: *mut AppData) {
    if !remote_get_selected_folder(app).is_null() {
        remote_delete_folder_selected(app);
        return;
    }
    let Some(m) = machine(remote_get_selected(app)) else { return };
    let msg = g::printf_strs(tr("Are you sure you want to remove remote machine '%s' (%s)?").as_c_str(),
                             &[&m.display_name(), &m.host_bytes().unwrap_or_default()]);
    let id = m.id_bytes().unwrap_or_default();
    let ok = remote_confirm_delete(app, &tr_text("Remove Remote Machine"), &text(&msg));
    let rm = find_machine(app, &id); // the interface ran meanwhile: rm may be gone
    if ok {
        if let Some(m) = machine(rm) {
            if m.is_connected != FALSE {
                remote_disconnect_machine(app, rm);
            }
            remote_machine_delete(app, rm);
            save(app);
            refresh(app);
        }
    }
}

/// Name and icon of a folder; Some((name, icon)) on OK with a name
fn remote_folder_dialog(app: *mut AppData, title: &str, ok_label: &str, init_name: Option<&str>, init_icon: &'static CStr)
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

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_new_folder_dialog(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if let Some((name, icon)) = remote_folder_dialog(app, &tr_text("New Remote Folder"), &tr_text("_Create"), None,
                                                     BOOKMARK_FOLDER_ICON_DEFAULT)
    {
        let name = g::cstring(name.as_bytes());
        let f = remote_folder_add(app, name.as_ptr(), icon.as_ptr());
        save(app);
        remote_refresh_select(app, Some((REMOTE_FOLDER, &folder_id(f))));
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_edit_folder_dialog(app: *mut AppData) {
    let Some(fo) = folder(remote_get_selected_folder(app)) else { return };
    let id = fo.id_bytes().unwrap_or_default();
    let name = fo.name_bytes().map(|n| text(&n));
    let icon: &'static CStr = if fo.icon.is_null() { BOOKMARK_FOLDER_ICON_DEFAULT } else {
        // SAFETY: a folder's icon is one of the static NOTEBOOK_ICONS
        unsafe { CStr::from_ptr(fo.icon) }
    };
    let answer = remote_folder_dialog(app, &tr_text("Edit Remote Folder"), &tr_text("_Save"), name.as_deref(), icon);
    let f = find_folder(app, &id); // the interface ran meanwhile: it may be gone
    if let (Some((name, icon)), Some(fo)) = (answer, folder(f)) {
        fo.set_name(Some(name.as_bytes()));
        fo.icon = icon.as_ptr();
        save(app);
        remote_refresh_select(app, Some((REMOTE_FOLDER, &id)));
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_delete_folder_selected(app: *mut AppData) {
    let f = remote_get_selected_folder(app);
    let Some(fo) = folder(f) else { return };
    let n = folder_count(app, f);
    let name = fo.name_bytes().unwrap_or_default();
    let msg = if n > 0 {
        let fmt = ntr("Delete the folder “%s”? Its %u machine moves to the top level.",
                      "Delete the folder “%s”? Its %u machines move to the top level.", n as u64);
        g::printf_su(&fmt, &name, &[n])
    } else {
        g::printf_s(tr("Delete the empty folder “%s”?").as_c_str(), &name)
    };
    let id = fo.id_bytes().unwrap_or_default();
    let ok = remote_confirm_delete(app, &tr_text("Delete Remote Folder"), &text(&msg));
    let f = find_folder(app, &id); // the interface ran meanwhile: it may be gone
    if ok && !f.is_null() {
        remote_folder_remove(app, f);
        save(app);
        remote_refresh_select(app, None);
    }
}

// ---- Connecting and disconnecting ---------------------------------------

/// Message dialog with a Close button
fn remote_show_message(app: *mut AppData, title: &str, message: &str) {
    let dlg = dialog_new(app, title, &[(&tr_text("_Close"), APP_RESPONSE_OK)]);
    let bx = remote_dialog_body(&dlg);
    let lbl = gtk4::Label::new(Some(message));
    lbl.set_wrap(true);
    lbl.set_xalign(0.0);
    bx.append(&lbl);
    remote_run_modal(&dlg, APP_RESPONSE_OK, None);
    dlg.destroy();
}

/// The workspace shown and the application on machine id (None: none)
fn set_current_remote(app: *mut AppData, id: Option<&[u8]>) {
    let dup = || id.map_or(null_mut(), g::strdup);
    // SAFETY: the application (step 6), its strings of g_malloc()
    unsafe {
        glib::ffi::g_free((*app).current_remote_id.cast());
        (*app).current_remote_id = dup();
        if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
            let cur = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
            glib::ffi::g_free(cur.remote_id.cast());
            cur.remote_id = dup();
        }
    }
}

/// Switch to the files view, into the machine's folder
fn open_files(app: *mut AppData, mount_point: &[u8]) {
    tree_nav_set_view(app, SIDEBAR_VIEW_FILES);
    let m = g::cstring(mount_point);
    // SAFETY: the application, a C string
    unsafe { reload_directory(app, m.as_ptr()) };
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Connect rm; with open, also browse its files in the explorer
pub(crate) fn connect_machine(app: *mut AppData, rm: *mut RemoteMachine, open: bool) -> bool {
    let Some(m) = machine(rm).filter(|_| !app.is_null()) else { return false };
    let id = m.id_bytes().unwrap_or_default();
    let Some(mount_dir) = remote_mounts_dir(&id) else {
        remote_show_message(app, &tr_text("Connection Failed"),
                            &tr_text("Could not create a private folder for the machine. Check that $XDG_RUNTIME_DIR (or the temporary folder) is yours and closed to other users."));
        return false;
    };

    // Already connected: simply switch to the files view
    if let Some(mount_point) = m.mount_point_bytes().filter(|_| m.is_connected != FALSE) {
        // SAFETY: one of the application's machines
        unsafe {
            remote_session_files_open(rm);
            remote_session_open_master(rm); // unless it is open: it may have dropped
        }
        set_current_remote(app, Some(&id));
        open_files(app, &mount_point);
        return true;
    }

    // The master SSH connection (password asked if needed): its files are
    // then read over SFTP through it (vfs.rs), seen at mount_dir
    let mount_c = g::cstring(&mount_dir);
    let mut error_text: *mut c_char = null_mut();
    // SAFETY: the application, one of its machines, a C string; the error
    // is taken below
    let connected = unsafe { remote_session_connect(app, rm, mount_c.as_ptr(), &mut error_text) } != FALSE;
    // SAFETY: NULL or a string of g_malloc() handed over
    let error_text = unsafe { g::take(error_text) };
    let rm = find_machine(app, &id); // the interface ran meanwhile: rm may be gone
    let Some(m) = machine(rm).filter(|_| connected) else {
        if let (false, Some(err), Some(m)) = (connected, error_text, machine(rm)) {
            let msg = g::printf_strs(tr("Could not connect to '%s' (%s):\n\n%s").as_c_str(),
                                     &[&m.display_name(), &m.host_bytes().unwrap_or_default(), &err]);
            remote_show_message(app, &tr_text("Connection Failed"), &text(&msg));
        }
        return false;
    };

    m.is_connected = TRUE;
    let cid = g::cstring(&id);
    // SAFETY: a C string; one of the application's machines
    unsafe {
        machine_disks_forget(cid.as_ptr());
        machine_containers_forget(cid.as_ptr());
    }
    m.set_mount_point(Some(&mount_dir));
    // SAFETY: one of the application's machines
    unsafe { remote_session_files_open(rm) };

    if !open {
        // Stay in the Machines view, the machine now shown connected
        refresh(app);
        emit(app, APP_EVENT_CHROME_CHANGED);
        return true;
    }
    set_current_remote(app, Some(&id));
    open_files(app, &mount_dir);
    true
}

/// # Safety
/// `app` NULL or the application, `rm` NULL or one of its machines.
pub unsafe extern "C" fn remote_connect_machine(app: *mut AppData, rm: *mut RemoteMachine) -> Gboolean {
    connect_machine(app, rm, true) as Gboolean
}

/// # Safety
/// `app` NULL or the application, `rm` NULL or one of its machines.
pub unsafe extern "C" fn remote_disconnect_machine(app: *mut AppData, rm: *mut RemoteMachine) -> Gboolean {
    let Some(m) = machine(rm) else { return FALSE };
    if let Some(mp) = m.mount_point_bytes() {
        remote_mounts_unmount(&mp);
    }
    remote_session_close(rm);
    remote_machine_clear_disk_mounts(rm);
    let id = m.id_bytes();
    let cid = id.as_deref().map(g::cstring);
    let idp = cid.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
    machine_disks_forget(idp);
    machine_containers_forget(idp);
    m.is_connected = FALSE;

    if !app.is_null() && g::cstr((*app).current_remote_id).map(<[u8]>::to_vec) == id {
        set_current_remote(app, None);
        // Fall back to home directory
        let home = glib::home_dir();
        if !home.as_os_str().is_empty() {
            let h = g::cstring(&g::path_bytes(&home));
            reload_directory(app, h.as_ptr());
        }
    }
    if !app.is_null() {
        refresh(app);
        emit(app, APP_EVENT_CHROME_CHANGED);
    }
    TRUE
}

/// A shell on rm in a new terminal tab, connected or not: the workspace
/// stays on its own machine, so its other terminals stay where they were
///
/// # Safety
/// `app` NULL or the application, `rm` NULL or one of its machines.
pub unsafe extern "C" fn remote_open_terminal(app: *mut AppData, rm: *mut RemoteMachine) {
    if app.is_null() {
        return;
    }
    if let Some(id) = machine(rm).and_then(|m| m.id_bytes()) {
        terminal_open_remote(app, Some(&id));
    }
}
