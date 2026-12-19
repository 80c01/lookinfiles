//! The disks of the remote machines in the Machines view
//! (explorer/machine_disks.rs): below a connected machine, a Disks row
//! listing them (REMOTE_DISKS_COMMAND run on the machine on a worker thread
//! when the machine is first expanded, kept until it disconnects or F5);
//! opening a disk in the explorer, through a mount of its own when it is
//! outside the machine's remote directory, and a terminal in it.

use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::remote_session::remote_session_files_open;
use crate::terminal::terminal::terminal_open;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::disk_volumes::disk_volume_glyph;
use crate::core::remote_disks::{self, Disk};
use crate::core::vfs::vfs_exec;
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_get_parent, explorer_row_is,
    explorer_row_n_children, explorer_row_set_badge, explorer_row_set_glyph, ExplorerRow,
};
use crate::explorer::explorer_tree::{explorer_tree_is_expanded, explorer_tree_set_expanded, explorer_tree_toggle_expanded};
use crate::explorer::remote_store::{remote_find_by_id, remote_machine_disk_local, remote_machine_list, RemoteMachine};
use crate::explorer::tree_nav::{explorer_set_view, tree_nav_selected};
use crate::gettext::tr;
use crate::glib::{self as g, Gboolean, FALSE, TRUE};
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};

type Row = *mut ExplorerRow;

pub const MACHINE_DISKS_ROW: &CStr = c"remote_disks";
pub const MACHINE_DISK_ROW: &CStr = c"remote_disk";
const MACHINE_HINT_ROW: &CStr = c"remote_hint";
const REMOTE_DISKS_COMMAND: &CStr =
    c"findmnt -P -b -o TARGET,SOURCE,FSTYPE,SIZE,AVAIL 2>/dev/null || df -P -k 2>/dev/null";
use crate::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};

/// Per machine id: its disks, why they could not be listed, whether a
/// listing runs, whether its row is expanded and its Disks row collapsed
/// (session only: machines start collapsed, their Disks row expanded)
#[derive(Default)]
struct Md {
    /// id -> its disks
    lists: HashMap<Vec<u8>, Rc<Vec<Disk>>>,
    errors: HashMap<Vec<u8>, CString>,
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

unsafe fn key(p: *const c_char) -> Vec<u8> {
    CStr::from_ptr(p).to_bytes().to_vec()
}

unsafe fn is(row: Row, kind: &CStr) -> bool {
    explorer_row_is(row, kind.as_ptr()) != FALSE
}

/// Drop the disks listed for the machine id (NULL: every machine)
///
/// # Safety
/// `id` NULL or a C string.
pub unsafe extern "C" fn machine_disks_forget(id: *const c_char) {
    let id = if id.is_null() { None } else { Some(key(id)) };
    let lists: Vec<Rc<Vec<Disk>>> = MD.with_borrow_mut(|md| match &id {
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

struct ListJob {
    id: CString,
    /// the machine's folder: vfs_exec() runs there
    mount: CString,
}

unsafe extern "C" fn list_job_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut ListJob));
}

unsafe extern "C" fn disks_unref(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Vec<Disk>));
}

unsafe extern "C" fn list_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancel: *mut gio::GCancellable) {
    let job = &*(data as *const ListJob);
    let mut status: c_int = 0;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut c_void = null_mut();
    if vfs_exec(job.mount.as_ptr(), REMOTE_DISKS_COMMAND.as_ptr(), null_mut(), cancel.cast(), &mut status, &mut out,
                &mut error) == FALSE
    {
        gio::g_task_return_error(task, error.cast());
        return;
    }
    let mut len: usize = 0;
    let bytes = if out.is_null() { null() } else { gffi::g_bytes_get_data(out.cast(), &mut len) as *const c_char };
    let text = gffi::g_strndup(if bytes.is_null() { c"".as_ptr() } else { bytes }, len);
    if !out.is_null() {
        gffi::g_bytes_unref(out.cast());
    }
    let disks = remote_disks::parse(CStr::from_ptr(text).to_bytes());
    gffi::g_free(text.cast());
    if disks.is_empty() {
        gio::g_task_return_new_error(task, gio::g_io_error_quark(), gio::G_IO_ERROR_NOT_SUPPORTED, c"%s".as_ptr(),
                                     tr("neither findmnt nor df answered on the machine").as_ptr());
        return;
    }
    gio::g_task_return_pointer(task, Box::into_raw(Box::new(disks)).cast(), Some(disks_unref));
}

unsafe extern "C" fn on_listed(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let job = &*(gio::g_task_get_task_data(task) as *const ListJob);
    let mut error: *mut gffi::GError = null_mut();
    let disks = gio::g_task_propagate_pointer(task, &mut error) as *mut Vec<Disk>;
    let app = APP.get();
    MD.with_borrow_mut(|md| md.loading.remove(job.id.to_bytes()));
    let rm = if app.is_null() { null_mut() } else { remote_find_by_id(app, job.id.as_ptr()) };
    if rm.is_null() || (*rm).is_connected == FALSE {
        // Gone or disconnected meanwhile: nothing to show
        if !disks.is_null() {
            disks_unref(disks.cast());
        }
        if !error.is_null() {
            gffi::g_error_free(error);
        }
        return;
    }
    let id = job.id.to_bytes().to_vec();
    if !disks.is_null() {
        let disks = Rc::new(*Box::from_raw(disks));
        let old = MD.with_borrow_mut(|md| md.lists.insert(id, disks));
        drop(old);
    } else {
        let message = if error.is_null() { CString::default() } else { CStr::from_ptr((*error).message).to_owned() };
        MD.with_borrow_mut(|md| md.errors.insert(id, message));
        if !error.is_null() {
            gffi::g_error_free(error);
        }
    }
    if (*app).sidebar_view == SIDEBAR_VIEW_REMOTE {
        app_emit(app, APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
}

/// List the disks of rm unless they are listed or being listed
unsafe fn maybe_list(rm: *mut RemoteMachine) {
    if rm.is_null() || (*rm).is_connected == FALSE || (*rm).mount_point.is_null() {
        return;
    }
    let id = key((*rm).id);
    let known = MD.with_borrow_mut(|md| {
        md.lists.contains_key(&id) || md.errors.contains_key(&id) || !md.loading.insert(id.clone())
    });
    if known {
        return;
    }
    let job = Box::new(ListJob {
        id: CStr::from_ptr((*rm).id).to_owned(),
        mount: CStr::from_ptr((*rm).mount_point).to_owned(),
    });
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_listed), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(job).cast(), Some(list_job_free));
    gio::g_task_run_in_thread(task, Some(list_thread));
    gobject::g_object_unref(task.cast());
}

// ---- Rows ---------------------------------------------------------------

unsafe fn append_hint(parent: Row, id: *const c_char, text: *const c_char) {
    explorer_row_append(parent, MACHINE_HINT_ROW.as_ptr(), text, text, id);
}

unsafe fn append_disk_row(parent: Row, d: &Disk) {
    let (name, target) = (g::cstring(&d.name), g::cstring(&d.target));
    let row = explorer_row_append(parent, MACHINE_DISK_ROW.as_ptr(), name.as_ptr(), name.as_ptr(), target.as_ptr());
    explorer_row_set_glyph(row, disk_volume_glyph(d.kind).as_ptr());
    let badge = if d.size > 0 {
        let avail = gffi::g_format_size(d.avail);
        let text = gffi::g_strdup_printf(tr("%1$s, %2$s free").as_ptr(), target.as_ptr(), avail);
        let b = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                              palette_color(PAL_FG_SUBTLE as c_int).as_ptr(), text);
        gffi::g_free(text.cast());
        gffi::g_free(avail.cast());
        b
    } else {
        gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(), palette_color(PAL_FG_SUBTLE as c_int).as_ptr(),
                                      target.as_ptr())
    };
    explorer_row_set_badge(row, badge);
    gffi::g_free(badge.cast());
}

/// Append the rows below machine_row (a container) for rm
///
/// # Safety
/// `machine_row` NULL or a row, `app` the application, `rm` NULL or a machine.
pub unsafe extern "C" fn machine_disks_append(machine_row: Row, app: *mut AppData, rm: *mut RemoteMachine) {
    if machine_row.is_null() || rm.is_null() {
        return;
    }
    APP.set(app);
    if (*rm).is_connected == FALSE {
        append_hint(machine_row, (*rm).id, tr("Not connected — Enter to connect").as_ptr());
        return;
    }
    let id = key((*rm).id);
    if MD.with_borrow(|md| md.expanded.contains(&id)) {
        maybe_list(rm);
    }
    let label = tr("Disks");
    let group = explorer_row_append_container(machine_row, MACHINE_DISKS_ROW.as_ptr(), label.as_ptr(), label.as_ptr(),
                                              (*rm).id);
    explorer_row_set_glyph(group, c"root".as_ptr());
    let (disks, error) = MD.with_borrow(|md| (md.lists.get(&id).cloned(), md.errors.get(&id).cloned()));
    if let Some(disks) = disks {
        let count = gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(),
                                          palette_color(PAL_FG_FAINT as c_int).as_ptr(), disks.len() as std::ffi::c_uint);
        explorer_row_set_badge(group, count);
        gffi::g_free(count.cast());
        for d in disks.iter() {
            append_disk_row(group, d);
        }
    } else if let Some(error) = error {
        let text = gffi::g_strdup_printf(tr("Could not list the disks: %s").as_ptr(), error.as_ptr());
        append_hint(group, (*rm).id, text);
        gffi::g_free(text.cast());
    } else {
        append_hint(group, (*rm).id, tr("Loading…").as_ptr());
    }
}

unsafe fn restore_machine(app: *mut AppData, machine: Row) {
    let id = key((*machine).path);
    if !MD.with_borrow(|md| md.expanded.contains(&id)) {
        return;
    }
    explorer_tree_set_expanded((*app).tree, machine, TRUE);
    for j in 0..explorer_row_n_children(machine) {
        let group = explorer_row_child(machine, j);
        if is(group, MACHINE_DISKS_ROW) && !MD.with_borrow(|md| md.disks_collapsed.contains(&id)) {
            explorer_tree_set_expanded((*app).tree, group, TRUE);
        }
    }
}

/// Expand the machine and Disks rows below root left expanded
///
/// # Safety
/// `app` NULL or the application, `root` NULL or a row.
pub unsafe extern "C" fn machine_disks_restore_expanded(app: *mut AppData, root: Row) {
    if app.is_null() || (*app).tree.is_null() || root.is_null() {
        return;
    }
    for i in 0..explorer_row_n_children(root) {
        let row = explorer_row_child(root, i);
        if is(row, c"remote") {
            restore_machine(app, row);
        } else if is(row, c"remote_folder") && explorer_tree_is_expanded((*app).tree, row) != FALSE {
            for j in 0..explorer_row_n_children(row) {
                let machine = explorer_row_child(row, j);
                if is(machine, c"remote") {
                    restore_machine(app, machine);
                }
            }
        }
    }
}

/// Remember that a machine or Disks row was expanded or collapsed (and list
/// the disks of a machine expanded the first time); FALSE for other rows
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn machine_disks_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    if is(row, c"remote") {
        let id = key((*row).path);
        if expanded != FALSE {
            MD.with_borrow_mut(|md| md.expanded.insert(id));
            APP.set(app);
            maybe_list(remote_find_by_id(app, (*row).path));
        } else {
            MD.with_borrow_mut(|md| md.expanded.remove(&id));
        }
        return TRUE;
    }
    if is(row, MACHINE_DISKS_ROW) {
        let id = key((*row).path);
        MD.with_borrow_mut(|md| {
            if expanded != FALSE {
                md.disks_collapsed.remove(&id);
            } else {
                md.disks_collapsed.insert(id);
            }
        });
        return TRUE;
    }
    FALSE
}

/// The row of the machine id is expanded
///
/// # Safety
/// `id` NULL or a C string.
pub unsafe extern "C" fn machine_disks_is_expanded(id: *const c_char) -> Gboolean {
    (!id.is_null() && {
        let id = key(id);
        MD.with_borrow(|md| md.expanded.contains(&id))
    }) as Gboolean
}

/// A machine row is expanded
pub extern "C" fn machine_disks_any_expanded() -> Gboolean {
    MD.with_borrow(|md| !md.expanded.is_empty()) as Gboolean
}

/// Expand or collapse them all (next redraw)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn machine_disks_set_expanded(app: *mut AppData, expanded: Gboolean) {
    MD.with_borrow_mut(|md| {
        md.expanded.clear();
        md.disks_collapsed.clear();
    });
    if expanded == FALSE {
        return;
    }
    let mut l = remote_machine_list(app);
    while !l.is_null() {
        let rm = (*l).data as *mut RemoteMachine;
        if (*rm).is_connected != FALSE {
            let id = key((*rm).id);
            MD.with_borrow_mut(|md| md.expanded.insert(id));
            APP.set(app);
            maybe_list(rm);
        }
        l = (*l).next;
    }
}

// ---- Selection and keys -------------------------------------------------

unsafe fn selected(app: *mut AppData) -> Row {
    if app.is_null() {
        null_mut()
    } else {
        tree_nav_selected(app)
    }
}

/// The selected row is a Disks row, a disk or a hint row
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_disks_owns_selected(app: *mut AppData) -> Gboolean {
    let row = selected(app);
    (is(row, MACHINE_DISKS_ROW) || is(row, MACHINE_DISK_ROW) || is(row, MACHINE_HINT_ROW)) as Gboolean
}

/// The machine (id) the selected row is of, NULL for another row (borrowed)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_disks_selected_machine(app: *mut AppData) -> *const c_char {
    let row = selected(app);
    if is(row, MACHINE_DISKS_ROW) || is(row, MACHINE_HINT_ROW) {
        return (*row).path;
    }
    let group = if is(row, MACHINE_DISK_ROW) { explorer_row_get_parent(row) } else { null_mut() };
    if is(group, MACHINE_DISKS_ROW) {
        (*group).path
    } else {
        null()
    }
}

/// The disk listed for machine id at target, NULL when none (borrowed)
///
/// # Safety
/// `id` and `target` NULL or C strings.
pub unsafe extern "C" fn machine_disks_find(id: *const c_char, target: *const c_char) -> *const Disk {
    if id.is_null() || target.is_null() {
        return null();
    }
    let id = key(id);
    let t = CStr::from_ptr(target).to_bytes();
    // The disks stay in MD (behind their Rc) until forgotten
    MD.with_borrow(|md| {
        let disks = md.lists.get(&id)?;
        disks.iter().find(|d| g::cstring(&d.target).as_bytes() == t).map(|d| d as *const Disk)
    })
    .unwrap_or(null())
}

/// The selected disk's machine (connected) and local folder, NULL when the
/// row is not a disk. Caller frees.
unsafe fn selected_disk_local(app: *mut AppData) -> *mut c_char {
    let row = tree_nav_selected(app);
    if !is(row, MACHINE_DISK_ROW) {
        return null_mut();
    }
    let rm = remote_find_by_id(app, machine_disks_selected_machine(app));
    if rm.is_null() || (*rm).is_connected == FALSE {
        return null_mut();
    }
    let local = remote_machine_disk_local(rm, (*row).path);
    if local.is_null() {
        app_notice(app, tr("Could not create a private folder for the disk").as_ptr(), FALSE);
        return null_mut();
    }
    remote_session_files_open(&*rm); // the disk's own mount, when it has one
    gffi::g_free((*app).current_remote_id.cast());
    (*app).current_remote_id = gffi::g_strdup((*rm).id);
    if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
        let cur = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
        gffi::g_free(cur.remote_id.cast());
        cur.remote_id = gffi::g_strdup((*rm).id);
    }
    local
}

/// Enter / c: open the disk in the explorer; expand the Disks row. FALSE
/// for a hint row (the machine's own keys then)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_disks_activate_selected(app: *mut AppData) -> Gboolean {
    let row = selected(app);
    if is(row, MACHINE_HINT_ROW) {
        return FALSE;
    }
    if is(row, MACHINE_DISKS_ROW) {
        explorer_tree_toggle_expanded((*app).tree, row);
        return TRUE;
    }
    let local = selected_disk_local(app);
    if !local.is_null() {
        explorer_set_view(app, SIDEBAR_VIEW_FILES);
        reload_directory(app, local);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        gffi::g_free(local.cast());
    }
    TRUE
}

/// t: a terminal in the disk
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn machine_disks_terminal_selected(app: *mut AppData) {
    let local = selected_disk_local(app);
    if !local.is_null() {
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        terminal_open(app, false, crate::glib::cstr(local));
        gffi::g_free(local.cast());
    }
}
