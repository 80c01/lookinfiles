//! The disks of the remote machines in the Machines view
//! (explorer/machine_disks.rs): below a connected machine, a Disks row
//! listing them (REMOTE_DISKS_COMMAND run on the machine on a worker thread
//! when the machine is first expanded, kept until it disconnects or F5);
//! opening a disk in the explorer, through a mount of its own when it is
//! outside the machine's remote directory, and a terminal in it.

use crate::core::app_events::notice;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Explorer};
use crate::core::remote_disks::{self, Disk};
use crate::core::vfs::vfs_exec_output;
use crate::core::view_modes::SidebarView;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::remote_store::{set_current_remote, RemoteMachine};
use crate::gettext::tr;
use crate::glib as g;
use crate::terminal::terminal::terminal_open;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE};
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const MACHINE_DISKS_ROW: &str = "remote_disks";
pub const MACHINE_DISK_ROW: &str = "remote_disk";
const MACHINE_HINT_ROW: &str = "remote_hint";
const DISKS: &str = "remote_disks";
const DISK: &str = "remote_disk";
const REMOTE_DISKS_COMMAND: &[u8] =
    b"findmnt -P -b -o TARGET,SOURCE,FSTYPE,SIZE,AVAIL 2>/dev/null || df -P -k 2>/dev/null";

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
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static MD: RefCell<Md> = RefCell::new(Md::default());
}

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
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
    let disks = remote_disks::parse(g::until_nul(&out));
    if disks.is_empty() {
        return Err(tr("neither findmnt nor df answered on the machine").into_bytes());
    }
    Ok(disks)
}

/// The listing of machine id is done
fn on_listed(id: Vec<u8>, result: Result<Vec<Disk>, Vec<u8>>) {
    MD.with_borrow_mut(|md| md.loading.remove(&id));
    let Some(app) = APP.get() else { return };
    if !app.explorer.find_machine(&id).is_some_and(|m| m.borrow().is_connected) {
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
    if app.explorer.view() == SidebarView::Remote {
        emit(app, AppEvent::FilesChanged); // rebuilds the Machines view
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

impl RowObj {
    fn append_hint(&self, id: &[u8], text: &[u8]) {
        self.append(MACHINE_HINT_ROW, text, text, id);
    }
}

fn span(color: i32, text: &[u8]) -> Vec<u8> {
    let mut b = format!("<span foreground=\"{}\">", palette_color(color).as_str()).into_bytes();
    b.extend_from_slice(&g::markup_escape(text));
    b.extend_from_slice(b"</span>");
    b
}

impl RowObj {
    fn append_remote_disk(&self, d: &Disk) {
        let Some(row) = self.append(DISK, &d.name, &d.name, &d.target) else { return };
        row.set_glyph(d.kind.glyph().as_bytes());
        let badge = if d.size > 0 {
            let avail = g::format_size(d.avail);
            let text = g::printf_strs(&tr("%1$s, %2$s free"), &[&d.target, &avail]);
            span(PAL_FG_SUBTLE as i32, &text)
        } else {
            span(PAL_FG_SUBTLE as i32, &d.target)
        };
        row.set_badge(badge);
    }

    /// Append the rows below machine_row (a container) for rm
    pub fn append_machine_disks(&self, app: App, rm: &RemoteMachine) {
        APP.set(Some(app));
        let id = rm.id_bytes().unwrap_or_default();
        if !rm.is_connected {
            self.append_hint(&id, tr("Not connected — Enter to connect").as_bytes());
            return;
        }
        if MD.with_borrow(|md| md.expanded.contains(&id)) {
            maybe_list(Some(rm));
        }
        let label = tr("Disks");
        let Some(group) = self.append_container(DISKS, label.as_bytes(), label.as_bytes(), &id) else { return };
        group.set_glyph(b"root");
        let (disks, error) = MD.with_borrow(|md| (md.lists.get(&id).cloned(), md.errors.get(&id).cloned()));
        if let Some(disks) = disks {
            group.set_badge(format!(
                "<span foreground=\"{}\">{}</span>",
                palette_color(PAL_FG_FAINT as i32).as_str(),
                disks.len()
            ));
            for d in disks.iter() {
                group.append_remote_disk(d);
            }
        } else if let Some(error) = error {
            group.append_hint(&id, &g::printf_s(&tr("Could not list the disks: %s"), &error));
        } else {
            group.append_hint(&id, tr("Loading…").as_bytes());
        }
    }
}

impl Explorer {
    fn restore_machine_disks(&self, machine: &RowObj) {
        let id = machine.path_bytes();
        if !MD.with_borrow(|md| md.expanded.contains(&id)) {
            return;
        }
        let Some(tree) = self.tree() else { return };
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
    pub fn machine_disks_restore_expanded(&self, root: &RowObj) {
        let Some(tree) = self.tree() else { return };
        let mut i = 0;
        while let Some(row) = root.child(i) {
            if row.is("remote") {
                self.restore_machine_disks(&row);
            } else if row.is("remote_folder") && tree.is_expanded(&row) {
                let mut j = 0;
                while let Some(machine) = row.child(j) {
                    if machine.is("remote") {
                        self.restore_machine_disks(&machine);
                    }
                    j += 1;
                }
            }
            i += 1;
        }
    }
}

/// Remember that a machine or Disks row was expanded or collapsed (and list
/// the disks of a machine expanded the first time); false for other rows
pub fn machine_disks_row_toggled(app: App, row: &RowObj, expanded: bool) -> bool {
    if row.is("remote") {
        let id = row.path_bytes();
        if expanded {
            MD.with_borrow_mut(|md| md.expanded.insert(id.clone()));
            APP.set(Some(app));
            maybe_list(app.explorer.machine_copy(&id).as_ref());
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
pub fn machine_disks_set_expanded(app: App, expanded: bool) {
    MD.with_borrow_mut(|md| {
        md.expanded.clear();
        md.disks_collapsed.clear();
    });
    if !expanded {
        return;
    }
    for rm in app.explorer.remote_machines() {
        let m = rm.borrow().clone();
        if m.is_connected {
            let id = m.id_bytes().unwrap_or_default();
            MD.with_borrow_mut(|md| md.expanded.insert(id));
            APP.set(Some(app));
            maybe_list(Some(&m));
        }
    }
}

// ---- Selection and keys -------------------------------------------------

impl Explorer {
    /// The selected row is a Disks row, a disk or a hint row
    pub fn machine_disks_owns_selected(&self) -> bool {
        self.selected_row().is_some_and(|r| r.is(DISKS) || r.is(DISK) || r.is(MACHINE_HINT_ROW))
    }

    /// The machine (id) the selected row is of, None for another row
    pub fn machine_disks_selected_machine(&self) -> Option<Vec<u8>> {
        let row = self.selected_row()?;
        if row.is(DISKS) || row.is(MACHINE_HINT_ROW) {
            return Some(row.path_bytes());
        }
        let group = row.parent().filter(|_| row.is(DISK))?;
        group.is(DISKS).then(|| group.path_bytes())
    }
}

/// The disk listed for machine id at target, None when none
pub fn machine_disks_find(id: &[u8], target: &[u8]) -> Option<Disk> {
    MD.with_borrow(|md| md.lists.get(id)?.iter().find(|d| g::until_nul(&d.target) == target).cloned())
}

/// The selected disk's machine (connected) and local folder, None when the
/// row is not a disk
fn selected_disk_local(app: App) -> Option<Vec<u8>> {
    let row = app.explorer.selected_row().filter(|r| r.is(DISK))?;
    let rm = app
        .explorer
        .find_machine(&app.explorer.machine_disks_selected_machine()?)
        .filter(|m| m.borrow().is_connected)?;
    let local = rm.borrow_mut().disk_local(&row.path_bytes());
    let Some(local) = local else {
        notice(app, Some(tr("Could not create a private folder for the disk").as_bytes()), false);
        return None;
    };
    let m = rm.borrow().clone();
    m.open_files(); // the disk's own mount, when it has one
    set_current_remote(app, m.id_bytes().as_deref());
    Some(local)
}

/// Enter / c: open the disk in the explorer; expand the Disks row. False
/// for a hint row (the machine's own keys then)
pub fn machine_disks_activate_selected(app: App) -> bool {
    let Some(row) = app.explorer.selected_row() else { return true };
    if row.is(MACHINE_HINT_ROW) {
        return false;
    }
    if row.is(DISKS) {
        if let Some(tree) = app.explorer.tree() {
            tree.toggle_expanded(&row);
        }
        return true;
    }
    if let Some(local) = selected_disk_local(app) {
        app.explorer.set_view(SidebarView::Files);
        reload_directory(app, &local);
        emit(app, AppEvent::ChromeChanged);
    }
    true
}

/// t: a terminal in the disk
pub fn machine_disks_terminal_selected(app: App) {
    if let Some(local) = selected_disk_local(app) {
        emit(app, AppEvent::ChromeChanged);
        terminal_open(app, false, Some(&local));
    }
}
