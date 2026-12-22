//! The disks of the remote machines in the Machines view
//! (explorer/machine_disks.rs): below a connected machine, a Disks row
//! listing them (REMOTE_DISKS_COMMAND run on the machine on a worker thread
//! when the machine is first expanded, kept until it disconnects or F5);
//! opening a disk in the explorer, through a mount of its own when it is
//! outside the machine's remote directory, and a terminal in it.

use crate::core::app_events::{notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, app_static, App};
use crate::core::disk_volumes::disk_volume_glyph;
use crate::core::remote_disks::{self, Disk};
use crate::core::vfs::vfs_exec_output;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::remote_session::remote_session_files_open;
use crate::explorer::remote_store::{find_machine, machine_copy, remote_machines, set_current_remote, RemoteMachine};
use crate::explorer::tree_nav::{explorer_view, tree_nav_selected_row, tree_nav_set_view, tree_nav_tree};
use crate::gettext::tr;
use crate::glib as g;
use crate::terminal::terminal::terminal_open;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE};
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

pub const MACHINE_DISKS_ROW: &CStr = c"remote_disks";
pub const MACHINE_DISK_ROW: &CStr = c"remote_disk";
const MACHINE_HINT_ROW: &str = "remote_hint";
const DISKS: &str = "remote_disks";
const DISK: &str = "remote_disk";
const REMOTE_DISKS_COMMAND: &[u8] = b"findmnt -P -b -o TARGET,SOURCE,FSTYPE,SIZE,AVAIL 2>/dev/null || df -P -k 2>/dev/null";
use crate::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};

/// Per machine id: its disks, why they could not be listed, whether a
/// listing runs, whether its row is expanded and its Disks row collapsed
/// (session only: machines start collapsed, their Disks row expanded)
#[derive(Default)]
struct Md {
    /// id -> its disks
    lists: HashMap<Vec<u8>, Rc<Vec<Disk>>>,
    errors: HashMap<Vec<u8>, Vec<u8>>,
    loading: HashSet<Vec<u8>>,
    expanded: HashSet<Vec<u8>>,
    disks_collapsed: HashSet<Vec<u8>>,
}

// No borrow of MD is held across a call out of this module: expanding a
// row and redrawing the view come back here
thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static MD: RefCell<Md> = RefCell::new(Md::default());
}

fn emit(app: App, event: c_int) {
    crate::core::app_events::emit(app.as_raw(), event);
}

/// Drop the disks listed for the machine id (None: every machine)
pub fn machine_disks_forget(id: Option<&[u8]>) {
    let lists: Vec<Rc<Vec<Disk>>> = MD.with_borrow_mut(|md| match id {
        None => {
            md.errors.clear();
            md.lists.drain().map(|(_, list)| list).collect()
        }
        Some(id) => {
            md.errors.remove(id);
            md.lists.remove(id).into_iter().collect()
        }
    });
    drop(lists);
}

// ---- Listing on a worker thread ----------------------------------------

/// REMOTE_DISKS_COMMAND in mount (worker thread): the disks, or why not
fn list_disks(mount: &[u8]) -> Result<Vec<Disk>, Vec<u8>> {
    let (out, _) = vfs_exec_output(mount, REMOTE_DISKS_COMMAND, None).map_err(|e| e.message().as_bytes().to_vec())?;
    let disks = remote_disks::parse(g::until_nul(out.as_deref().unwrap_or_default()));
    if disks.is_empty() {
        return Err(tr("neither findmnt nor df answered on the machine").into_bytes());
    }
    Ok(disks)
}

/// The listing of machine id is done
fn on_listed(id: Vec<u8>, result: Result<Vec<Disk>, Vec<u8>>) {
    let app = APP.get();
    MD.with_borrow_mut(|md| md.loading.remove(&id));
    if !find_machine(app, &id).is_some_and(|m| m.borrow().is_connected) {
        return; // gone or disconnected meanwhile: nothing to show
    }
    match result {
        Ok(disks) => {
            let old = MD.with_borrow_mut(|md| md.lists.insert(id, Rc::new(disks)));
            drop(old);
        }
        Err(message) => {
            MD.with_borrow_mut(|md| md.errors.insert(id, message));
        }
    }
    if explorer_view(app) == Some(SIDEBAR_VIEW_REMOTE) {
        emit(app_static(app), APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
}

/// List the disks of rm unless they are listed or being listed
fn maybe_list(rm: Option<&RemoteMachine>) {
    let Some(rm) = rm.filter(|m| m.is_connected) else { return };
    let (Some(id), Some(mount)) = (rm.id_bytes(), rm.mount_point_bytes()) else { return };
    let known = MD.with_borrow_mut(|md| {
        md.lists.contains_key(&id) || md.errors.contains_key(&id) || !md.loading.insert(id.clone())
    });
    if known {
        return;
    }
    let worker = gtk4::gio::spawn_blocking(move || list_disks(&mount));
    glib::MainContext::default().spawn_local(async move {
        let result = worker.await.unwrap_or_else(|_| Err(Vec::new()));
        on_listed(id, result);
    });
}

// ---- Rows ---------------------------------------------------------------

fn append_hint(parent: &RowObj, id: &[u8], text: &[u8]) {
    parent.append(MACHINE_HINT_ROW, text, text, id);
}

fn span(color: c_int, text: &[u8]) -> Vec<u8> {
    let mut b = format!("<span foreground=\"{}\">", palette_color(color).as_str()).into_bytes();
    b.extend_from_slice(&g::markup_escape(text));
    b.extend_from_slice(b"</span>");
    b
}

fn append_disk_row(parent: &RowObj, d: &Disk) {
    let Some(row) = parent.append(DISK, &d.name, &d.name, &d.target) else { return };
    row.set_glyph(disk_volume_glyph(d.kind).to_bytes());
    let badge = if d.size > 0 {
        let avail = g::format_size(d.avail);
        let text = g::printf_strs(&tr("%1$s, %2$s free"), &[&d.target, &avail]);
        span(PAL_FG_SUBTLE as c_int, &text)
    } else {
        span(PAL_FG_SUBTLE as c_int, &d.target)
    };
    row.set_badge(badge);
}

/// Append the rows below machine_row (a container) for rm
pub fn machine_disks_append(machine_row: &RowObj, app: *mut AppData, rm: &RemoteMachine) {
    APP.set(app);
    let id = rm.id_bytes().unwrap_or_default();
    if !rm.is_connected {
        append_hint(machine_row, &id, tr("Not connected — Enter to connect").as_bytes());
        return;
    }
    if MD.with_borrow(|md| md.expanded.contains(&id)) {
        maybe_list(Some(rm));
    }
    let label = tr("Disks");
    let Some(group) = machine_row.append_container(DISKS, label.as_bytes(), label.as_bytes(), &id) else { return };
    group.set_glyph(b"root");
    let (disks, error) = MD.with_borrow(|md| (md.lists.get(&id).cloned(), md.errors.get(&id).cloned()));
    if let Some(disks) = disks {
        group.set_badge(format!("<span foreground=\"{}\">{}</span>", palette_color(PAL_FG_FAINT as c_int).as_str(),
                                disks.len()));
        for d in disks.iter() {
            append_disk_row(&group, d);
        }
    } else if let Some(error) = error {
        append_hint(&group, &id, &g::printf_s(&tr("Could not list the disks: %s"), &error));
    } else {
        append_hint(&group, &id, tr("Loading…").as_bytes());
    }
}

fn restore_machine(app: App, machine: &RowObj) {
    let id = machine.path_bytes();
    if !MD.with_borrow(|md| md.expanded.contains(&id)) {
        return;
    }
    let Some(tree) = tree_nav_tree(app.as_raw()) else { return };
    tree.set_expanded(machine, true);
    let mut j = 0;
    while let Some(group) = machine.child(j) {
        if group.is(DISKS) && !MD.with_borrow(|md| md.disks_collapsed.contains(&id)) {
            tree.set_expanded(&group, true);
        }
        j += 1;
    }
}

/// Expand the machine and Disks rows below root left expanded
pub fn machine_disks_restore_expanded(app: *mut AppData, root: &RowObj) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(tree) = tree_nav_tree(app.as_raw()) else { return };
    let mut i = 0;
    while let Some(row) = root.child(i) {
        if row.is("remote") {
            restore_machine(app, &row);
        } else if row.is("remote_folder") && tree.is_expanded(&row) {
            let mut j = 0;
            while let Some(machine) = row.child(j) {
                if machine.is("remote") {
                    restore_machine(app, &machine);
                }
                j += 1;
            }
        }
        i += 1;
    }
}

/// Remember that a machine or Disks row was expanded or collapsed (and list
/// the disks of a machine expanded the first time); false for other rows
pub fn machine_disks_row_toggled(app: *mut AppData, row: &RowObj, expanded: bool) -> bool {
    if row.is("remote") {
        let id = row.path_bytes();
        if expanded {
            MD.with_borrow_mut(|md| md.expanded.insert(id.clone()));
            APP.set(app);
            maybe_list(machine_copy(app, &id).as_ref());
        } else {
            MD.with_borrow_mut(|md| md.expanded.remove(&id));
        }
        return true;
    }
    if row.is(DISKS) {
        let id = row.path_bytes();
        MD.with_borrow_mut(|md| {
            if expanded {
                md.disks_collapsed.remove(&id);
            } else {
                md.disks_collapsed.insert(id);
            }
        });
        return true;
    }
    false
}

/// The row of the machine id is expanded
pub fn machine_disks_is_expanded(id: &[u8]) -> bool {
    MD.with_borrow(|md| md.expanded.contains(id))
}

/// A machine row is expanded
pub fn machine_disks_any_expanded() -> bool {
    MD.with_borrow(|md| !md.expanded.is_empty())
}

/// Expand or collapse them all (next redraw)
pub fn machine_disks_set_expanded(app: *mut AppData, expanded: bool) {
    MD.with_borrow_mut(|md| {
        md.expanded.clear();
        md.disks_collapsed.clear();
    });
    if !expanded {
        return;
    }
    for rm in remote_machines(app) {
        let m = rm.borrow().clone();
        if m.is_connected {
            let id = m.id_bytes().unwrap_or_default();
            MD.with_borrow_mut(|md| md.expanded.insert(id));
            APP.set(app);
            maybe_list(Some(&m));
        }
    }
}

// ---- Selection and keys -------------------------------------------------

/// The selected row is a Disks row, a disk or a hint row
pub fn machine_disks_owns_selected(app: *mut AppData) -> bool {
    tree_nav_selected_row(app).is_some_and(|r| r.is(DISKS) || r.is(DISK) || r.is(MACHINE_HINT_ROW))
}

/// The machine (id) the selected row is of, None for another row
pub fn machine_disks_selected_machine(app: *mut AppData) -> Option<Vec<u8>> {
    let row = tree_nav_selected_row(app)?;
    if row.is(DISKS) || row.is(MACHINE_HINT_ROW) {
        return Some(row.path_bytes());
    }
    let group = row.parent().filter(|_| row.is(DISK))?;
    group.is(DISKS).then(|| group.path_bytes())
}

/// The disk listed for machine id at target, None when none
pub fn machine_disks_find(id: &[u8], target: &[u8]) -> Option<Disk> {
    MD.with_borrow(|md| md.lists.get(id)?.iter().find(|d| g::until_nul(&d.target) == target).cloned())
}

/// The selected disk's machine (connected) and local folder, None when the
/// row is not a disk
fn selected_disk_local(app: App) -> Option<Vec<u8>> {
    let row = tree_nav_selected_row(app.as_raw()).filter(|r| r.is(DISK))?;
    let rm = find_machine(app.as_raw(), &machine_disks_selected_machine(app.as_raw())?).filter(|m| m.borrow().is_connected)?;
    let local = rm.borrow_mut().disk_local(&row.path_bytes());
    let Some(local) = local else {
        notice(app.as_raw(), Some(tr("Could not create a private folder for the disk").as_bytes()), false);
        return None;
    };
    let m = rm.borrow().clone();
    remote_session_files_open(&m); // the disk's own mount, when it has one
    set_current_remote(app.as_raw(), m.id_bytes().as_deref());
    Some(local)
}

/// Enter / c: open the disk in the explorer; expand the Disks row. False
/// for a hint row (the machine's own keys then)
pub fn machine_disks_activate_selected(app: *mut AppData) -> bool {
    let app = app_static(app);
    let Some(row) = tree_nav_selected_row(app.as_raw()) else { return true };
    if row.is(MACHINE_HINT_ROW) {
        return false;
    }
    if row.is(DISKS) {
        if let Some(tree) = tree_nav_tree(app.as_raw()) {
            tree.toggle_expanded(&row);
        }
        return true;
    }
    if let Some(local) = selected_disk_local(app) {
        tree_nav_set_view(app.as_raw(), SIDEBAR_VIEW_FILES);
        let c = g::cstring(&local);
        // SAFETY: the application (step 6), a C string
        unsafe { reload_directory(app.as_raw(), c.as_ptr()) };
        emit(app, APP_EVENT_CHROME_CHANGED);
    }
    true
}

/// t: a terminal in the disk
pub fn machine_disks_terminal_selected(app: *mut AppData) {
    let app = app_static(app);
    if let Some(local) = selected_disk_local(app) {
        emit(app, APP_EVENT_CHROME_CHANGED);
        terminal_open(app.as_raw(), false, Some(&local));
    }
}
