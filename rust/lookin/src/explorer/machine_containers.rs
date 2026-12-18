//! The Docker and Podman containers of each machine in the Machines view
//! (explorer/machine_containers.rs): a Docker and a Podman row below the
//! local machine and below each connected remote machine, when the program
//! is installed there, listed on a worker thread when the machine is
//! expanded (here, or over vfs_exec() on a remote machine) and again on F5
//! or after an action; starting, stopping, restarting a container and a
//! terminal in it (`docker exec -it`, through ssh on a remote machine).

use crate::terminal::terminal::terminal_open_command;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::containers::{
    container_action_argv, container_action_command, container_engine_from_program, container_engine_name,
    container_engine_program, container_shell_argv, container_shell_command, containers_error_text, containers_find,
    containers_list_argv, containers_list_command, containers_parse, Container,
};
use crate::core::ssh_session::ssh_session_argv;
use crate::core::vfs::vfs_exec;
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_get_parent, explorer_row_is,
    explorer_row_n_children, explorer_row_set_badge, explorer_row_set_glyph, ExplorerRow,
};
use crate::explorer::explorer_tree::{explorer_tree_is_expanded, explorer_tree_set_expanded, explorer_tree_toggle_expanded};
use crate::explorer::remote_store::{remote_find_by_id, remote_machine_target, RemoteMachine};
use crate::explorer::tree_nav::tree_nav_selected;
use crate::gettext::{ctr_static, tr, tr_static};
use crate::glib::{self as g, Gboolean, GPtrArray, FALSE, TRUE};
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};

type Row = *mut ExplorerRow;

pub const CONTAINERS_ROW: &CStr = c"containers";
const CONTAINER_ROW: &CStr = c"container";
const CONTAINER_HINT_ROW: &CStr = c"container_hint";
use crate::explorer::local_machine::LOCAL_MACHINE_ROW;
/// CONTAINER_ENGINE_COUNT, CONTAINER_START / STOP / RESTART,
/// CONTAINERS_MISSING (containers.rs)
const ENGINE_COUNT: c_int = 2;
use crate::core::containers::{CONTAINERS_MISSING, CONTAINER_RESTART, CONTAINER_START, CONTAINER_STOP};
use crate::core::ssh_session::{SSH_ARGV_NO_MUX, SSH_ARGV_TTY};
use crate::core::app_types::SIDEBAR_VIEW_REMOTE;

/// What is known of one engine on one machine
#[derive(Default)]
struct EngineState {
    /// Container*, NULL until listed
    list: Option<*mut GPtrArray>,
    /// why it could not list, None when it could
    error: Option<CString>,
    /// the program is not installed there
    absent: bool,
    /// list, error or absent is the answer
    listed: bool,
    loading: bool,
}

// Per "<machine key>/<program>" (key "" for the local machine): its
// state, and the Docker / Podman rows collapsed (session only: they start
// expanded)
// No borrow of STATES or COLLAPSED is held across a call out of this
// module: expanding a row and redrawing the view come back here
thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static STATES: RefCell<HashMap<Vec<u8>, EngineState>> = RefCell::new(HashMap::new());
    static COLLAPSED: RefCell<HashSet<Vec<u8>>> = RefCell::new(HashSet::new());
}

unsafe fn is(row: Row, kind: &CStr) -> bool {
    explorer_row_is(row, kind.as_ptr()) != FALSE
}

unsafe fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

unsafe fn state_key(machine: &[u8], engine: c_int) -> Vec<u8> {
    let mut k = machine.to_vec();
    k.push(b'/');
    k.extend_from_slice(bytes(container_engine_program(engine)));
    k
}

/// f on the state of engine on machine (created empty); f calls nothing
/// out of this module
unsafe fn with_state<R>(machine: &[u8], engine: c_int, f: impl FnOnce(&mut EngineState) -> R) -> R {
    let key = state_key(machine, engine);
    STATES.with_borrow_mut(|states| f(states.entry(key).or_default()))
}

/// List the containers of the machine id again ("" the local machine, NULL
/// every machine) at the next redraw; at disconnect, forget them
///
/// # Safety
/// `id` NULL or a C string.
pub unsafe extern "C" fn machine_containers_forget(id: *const c_char) {
    let id = if id.is_null() { None } else { Some(bytes(id)) };
    STATES.with_borrow_mut(|states| {
        for (k, s) in states.iter_mut() {
            if id.is_none_or(|id| k.starts_with(id) && k.get(id.len()) == Some(&b'/')) {
                s.listed = false; // the rows stay until the new answer
            }
        }
    });
}

unsafe fn redraw() {
    let app = APP.get();
    if !app.is_null() && (*app).sidebar_view == SIDEBAR_VIEW_REMOTE {
        app_emit(app, APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
}

// ---- Commands on a worker thread ----------------------------------------

struct Job {
    /// "" for the local machine, else the machine id
    machine: Vec<u8>,
    /// its folder (vfs_exec()), None for the local machine
    mount: Option<CString>,
    engine: c_int,
    /// here
    argv: *mut *mut c_char,
    /// on the remote machine
    command: *mut c_char,
    /// the container acted on, None for a listing
    name: Option<CString>,
    action: c_int,
    // answer
    ran: bool,
    status: c_int,
    output: *mut c_char,
    error: Option<CString>,
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: owned strings
        unsafe {
            gffi::g_strfreev(self.argv);
            gffi::g_free(self.command.cast());
            gffi::g_free(self.output.cast());
        }
    }
}

unsafe extern "C" fn job_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Job));
}

unsafe extern "C" fn job_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                cancel: *mut gio::GCancellable) {
    let j = &mut *(data as *mut Job);
    let mut out: *mut gffi::GBytes = null_mut();
    let mut error: *mut gffi::GError = null_mut();
    if let Some(mount) = &j.mount {
        j.ran = vfs_exec(mount.as_ptr(), j.command, null_mut(), cancel.cast(), &mut j.status,
                         (&mut out as *mut *mut gffi::GBytes).cast(), (&mut error as *mut *mut gffi::GError).cast())
            != FALSE;
    } else {
        let found = gffi::g_find_program_in_path(*j.argv);
        if found.is_null() {
            j.ran = true;
            j.status = CONTAINERS_MISSING;
        } else {
            gffi::g_free(found.cast());
            let proc_ = gio::g_subprocess_newv(j.argv as *const *const c_char,
                                               gio::G_SUBPROCESS_FLAGS_STDOUT_PIPE | gio::G_SUBPROCESS_FLAGS_STDERR_MERGE,
                                               &mut error);
            if !proc_.is_null()
                && gio::g_subprocess_communicate(proc_, null_mut(), cancel, &mut out, null_mut(), &mut error) != FALSE
            {
                j.ran = true;
                j.status = if gio::g_subprocess_get_if_exited(proc_) != FALSE {
                    gio::g_subprocess_get_exit_status(proc_)
                } else {
                    -1
                };
            }
            if !proc_.is_null() {
                gobject::g_object_unref(proc_.cast());
            }
        }
    }
    if !out.is_null() {
        let mut len = 0usize;
        let b = gffi::g_bytes_get_data(out, &mut len) as *const c_char;
        j.output = gffi::g_utf8_make_valid(if b.is_null() { c"".as_ptr() } else { b }, len as isize);
        gffi::g_bytes_unref(out);
    }
    if !error.is_null() {
        j.error = Some(CStr::from_ptr((*error).message).to_owned());
        gffi::g_error_free(error);
    }
    gio::g_task_return_boolean(task, TRUE);
}

/// A remote machine still connected, NULL for the local machine or one gone
unsafe fn job_machine(j: &Job) -> *mut RemoteMachine {
    let app = APP.get();
    if j.machine.is_empty() || app.is_null() {
        return null_mut();
    }
    let id = g::cstring(&j.machine);
    let rm = remote_find_by_id(app, id.as_ptr());
    if !rm.is_null() && (*rm).is_connected != FALSE {
        rm
    } else {
        null_mut()
    }
}

unsafe fn error_or_empty(j: &Job) -> CString {
    j.error.clone().unwrap_or_default()
}

unsafe extern "C" fn on_listed(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let j = &*(gio::g_task_get_task_data(res.cast()) as *const Job);
    if !j.machine.is_empty() && job_machine(j).is_null() {
        with_state(&j.machine, j.engine, |s| s.loading = false);
        return; // disconnected meanwhile
    }
    let (mut list, mut error, mut absent) = (None, None, false);
    if !j.ran {
        error = Some(error_or_empty(j));
    } else if j.status == CONTAINERS_MISSING {
        absent = true;
    } else if j.status != 0 {
        let text = containers_error_text(j.output);
        error = Some(CStr::from_ptr(text).to_owned());
        gffi::g_free(text.cast());
    } else {
        list = Some(containers_parse(j.output));
    }
    let (was_shown, old) = with_state(&j.machine, j.engine, |s| {
        s.loading = false;
        s.listed = true;
        let was_shown = s.list.is_some() || s.error.is_some();
        s.error = error;
        s.absent = absent;
        (was_shown, std::mem::replace(&mut s.list, list))
    });
    if let Some(old) = old {
        g::g_ptr_array_unref(old);
    }
    if was_shown || !absent {
        redraw();
    }
}

unsafe fn job_new(machine: &[u8], rm: *mut RemoteMachine, engine: c_int) -> Box<Job> {
    Box::new(Job {
        machine: machine.to_vec(),
        mount: if rm.is_null() || (*rm).mount_point.is_null() { None } else { Some(CStr::from_ptr((*rm).mount_point).to_owned()) },
        engine,
        argv: null_mut(),
        command: null_mut(),
        name: None,
        action: CONTAINER_START,
        ran: false,
        status: 0,
        output: null_mut(),
        error: None,
    })
}

type Done = unsafe extern "C" fn(*mut gobject::GObject, *mut gio::GAsyncResult, *mut c_void);

unsafe fn run_job(j: Box<Job>, done: Done) {
    let task = gio::g_task_new(null_mut(), null_mut(), Some(done), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(j).cast(), Some(job_free));
    gio::g_task_run_in_thread(task, Some(job_thread));
    gobject::g_object_unref(task.cast());
}

/// List the containers of both engines on the machine (rm NULL: here)
/// unless done
unsafe fn maybe_list(machine: &[u8], rm: *mut RemoteMachine) {
    if !rm.is_null() && ((*rm).is_connected == FALSE || (*rm).mount_point.is_null()) {
        return;
    }
    for e in 0..ENGINE_COUNT {
        let start = with_state(machine, e, |s| {
            let start = !s.listed && !s.loading;
            s.loading |= start;
            start
        });
        if !start {
            continue;
        }
        let mut j = job_new(machine, rm, e);
        if !rm.is_null() {
            j.command = containers_list_command(e);
        } else {
            j.argv = containers_list_argv(e);
        }
        run_job(j, on_listed);
    }
}

// ---- Rows ---------------------------------------------------------------

unsafe fn append_container_row(parent: Row, c: *const Container) {
    let row = explorer_row_append(parent, CONTAINER_ROW.as_ptr(), (*c).name, (*c).name, (*c).id);
    let running = (*c).running != FALSE;
    explorer_row_set_glyph(row, if running { c"container-running".as_ptr() } else { c"container".as_ptr() });
    let state = if running { ctr_static("container", "running") } else { ctr_static("container", "stopped") };
    let text = gffi::g_strdup_printf(c"%s \xc2\xb7 %s".as_ptr(), (*c).image, state);
    let badge = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                              palette_color(if running { PAL_SUCCESS } else { PAL_FG_SUBTLE } as c_int), text);
    explorer_row_set_badge(row, badge);
    gffi::g_free(badge.cast());
    gffi::g_free(text.cast());
}

/// Append the Docker and Podman rows below machine_row: the local machine
/// (rm NULL) or a connected remote machine. expanded: machine_row is shown
/// expanded, so its containers are listed if they are not yet.
///
/// # Safety
/// `machine_row` NULL or a row, `app` the application, `rm` NULL or a machine.
pub unsafe extern "C" fn machine_containers_append(machine_row: Row, app: *mut AppData, rm: *mut RemoteMachine,
                                                   expanded: Gboolean) {
    if machine_row.is_null() {
        return;
    }
    APP.set(app);
    let machine: Vec<u8> = if rm.is_null() { Vec::new() } else { bytes((*rm).id).to_vec() };
    if !rm.is_null() && (*rm).is_connected == FALSE {
        return;
    }
    if expanded != FALSE {
        maybe_list(&machine, rm);
    }
    for engine in 0..ENGINE_COUNT {
        let (list, error) = with_state(&machine, engine, |s| (s.list, s.error.clone()));
        if list.is_none() && error.is_none() {
            continue; // not listed yet, or not installed
        }
        let name = container_engine_name(engine);
        let program = container_engine_program(engine);
        let group = explorer_row_append_container(machine_row, CONTAINERS_ROW.as_ptr(), name, name, program);
        explorer_row_set_glyph(group, c"container".as_ptr());
        if let Some(error) = &error {
            let text = gffi::g_strdup_printf(tr("%1$s does not answer: %2$s").as_ptr(), name, error.as_ptr());
            explorer_row_append(group, CONTAINER_HINT_ROW.as_ptr(), text, text, program);
            gffi::g_free(text.cast());
            continue;
        }
        let list = list.unwrap_or(null_mut());
        let count = gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(), palette_color(PAL_FG_FAINT as c_int),
                                          (*list).len);
        explorer_row_set_badge(group, count);
        gffi::g_free(count.cast());
        if (*list).len == 0 {
            let none = tr("No containers");
            explorer_row_append(group, CONTAINER_HINT_ROW.as_ptr(), none.as_ptr(), none.as_ptr(), program);
        }
        for &c in g::ptr_array_items::<Container>(list) {
            append_container_row(group, c);
        }
    }
}

/// The machine key of a machine row: "" here, else the machine id
unsafe fn machine_key<'a>(machine_row: Row) -> &'a [u8] {
    if is(machine_row, LOCAL_MACHINE_ROW) {
        b""
    } else {
        bytes((*machine_row).path)
    }
}

unsafe fn group_key(machine_row: Row, group: Row) -> Vec<u8> {
    let mut k = machine_key(machine_row).to_vec();
    k.push(b'/');
    k.extend_from_slice(bytes((*group).path));
    k
}

unsafe fn restore_machine(app: *mut AppData, machine: Row) {
    if explorer_tree_is_expanded((*app).tree, machine) == FALSE {
        return;
    }
    for j in 0..explorer_row_n_children(machine) {
        let group = explorer_row_child(machine, j);
        if !is(group, CONTAINERS_ROW) {
            continue;
        }
        let key = group_key(machine, group);
        if !COLLAPSED.with_borrow(|c| c.contains(&key)) {
            explorer_tree_set_expanded((*app).tree, group, TRUE);
        }
    }
}

/// Expand the Docker and Podman rows of the expanded machines below root,
/// unless they were collapsed
///
/// # Safety
/// `app` NULL or the application, `root` NULL or a row.
pub unsafe extern "C" fn machine_containers_restore_expanded(app: *mut AppData, root: Row) {
    if app.is_null() || (*app).tree.is_null() || root.is_null() {
        return;
    }
    for i in 0..explorer_row_n_children(root) {
        let row = explorer_row_child(root, i);
        if is(row, LOCAL_MACHINE_ROW) || is(row, c"remote") {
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

/// A machine row was expanded: list its containers (FALSE: the row is also
/// the other modules'); a Docker or Podman row was expanded or collapsed:
/// remembered (TRUE)
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn machine_containers_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    APP.set(app);
    if expanded != FALSE && is(row, LOCAL_MACHINE_ROW) {
        maybe_list(b"", null_mut());
        return FALSE;
    }
    if expanded != FALSE && is(row, c"remote") {
        maybe_list(bytes((*row).path), remote_find_by_id(app, (*row).path));
        return FALSE;
    }
    if !is(row, CONTAINERS_ROW) {
        return FALSE;
    }
    let machine = explorer_row_get_parent(row);
    if machine.is_null() {
        return TRUE;
    }
    let key = group_key(machine, row);
    COLLAPSED.with_borrow_mut(|c| {
        if expanded != FALSE {
            c.remove(&key);
        } else {
            c.insert(key);
        }
    });
    TRUE
}

/// Expand or collapse every Docker and Podman row (next redraw)
pub extern "C" fn machine_containers_set_expanded(expanded: Gboolean) {
    if expanded != FALSE {
        COLLAPSED.with_borrow_mut(|c| c.clear());
        return;
    }
    let keys: Vec<Vec<u8>> = STATES.with_borrow(|states| states.keys().cloned().collect());
    COLLAPSED.with_borrow_mut(|c| c.extend(keys));
}

// ---- Selection and actions ----------------------------------------------

unsafe fn selected(app: *mut AppData) -> Row {
    if app.is_null() {
        null_mut()
    } else {
        tree_nav_selected(app)
    }
}

/// The selected row is a Docker or Podman row, a container or a hint
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_containers_owns_selected(app: *mut AppData) -> Gboolean {
    let row = selected(app);
    (is(row, CONTAINERS_ROW) || is(row, CONTAINER_ROW) || is(row, CONTAINER_HINT_ROW)) as Gboolean
}

/// The Docker / Podman row of the selected row, NULL for another row
unsafe fn selected_group(app: *mut AppData) -> Row {
    let row = selected(app);
    if is(row, CONTAINERS_ROW) {
        return row;
    }
    if is(row, CONTAINER_ROW) || is(row, CONTAINER_HINT_ROW) {
        let group = explorer_row_get_parent(row);
        return if is(group, CONTAINERS_ROW) { group } else { null_mut() };
    }
    null_mut()
}

/// The machine row of the selected row of machine_containers_owns_selected()
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_containers_selected_machine_row(app: *mut AppData) -> Row {
    let group = selected_group(app);
    if group.is_null() {
        null_mut()
    } else {
        explorer_row_get_parent(group)
    }
}

/// The selected container with its engine, machine key and remote machine
/// (NULL for the local one)
struct Selected {
    c: *mut Container,
    engine: c_int,
    machine: Vec<u8>,
    rm: *mut RemoteMachine,
}

unsafe fn selected_full(app: *mut AppData) -> Option<Selected> {
    let row = tree_nav_selected(app);
    let group = selected_group(app);
    let mrow = if group.is_null() { null_mut() } else { explorer_row_get_parent(group) };
    if !is(row, CONTAINER_ROW) || mrow.is_null() {
        return None;
    }
    let e = container_engine_from_program((*group).path);
    if e < 0 {
        return None;
    }
    let key = machine_key(mrow).to_vec();
    let list = with_state(&key, e, |s| s.list);
    let rm = if key.is_empty() { null_mut() } else { remote_find_by_id(app, (*mrow).path) };
    let c = containers_find(list.unwrap_or(null_mut()), (*row).path);
    if c.is_null() {
        return None;
    }
    Some(Selected { c, engine: e, machine: key, rm })
}

/// The selected container, NULL for another row (borrowed); *engine (may
/// be NULL) gets "Docker" or "Podman", *machine (may be NULL; caller frees)
/// the name of its remote machine, NULL for the local one
///
/// # Safety
/// `app` NULL or the application, the outputs NULL or writable.
pub unsafe extern "C" fn machine_containers_selected(app: *mut AppData, engine: *mut *const c_char,
                                                     machine: *mut *mut c_char) -> *const Container {
    if !machine.is_null() {
        *machine = null_mut();
    }
    let Some(sel) = (if app.is_null() { None } else { selected_full(app) }) else { return null() };
    if !engine.is_null() {
        *engine = container_engine_name(sel.engine);
    }
    if !machine.is_null() && !sel.rm.is_null() {
        let rm = sel.rm;
        *machine = gffi::g_strdup(if (*rm).name.is_null() { (*rm).host } else { (*rm).name });
    }
    sel.c
}

/// t: a terminal in the container
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn machine_containers_terminal_selected(app: *mut AppData) {
    let Some(sel) = selected_full(app) else { return };
    let c = sel.c;
    if (*c).running == FALSE {
        let msg = gffi::g_strdup_printf(tr("%s is stopped: start it first (c)").as_ptr(), (*c).name);
        app_notice(app, msg, FALSE);
        gffi::g_free(msg.cast());
        return;
    }
    if sel.machine.is_empty() {
        let argv = container_shell_argv(sel.engine, (*c).id);
        terminal_open_command(app, argv as *const *const c_char, null());
        gffi::g_strfreev(argv);
        return;
    }
    let rm = sel.rm;
    if rm.is_null() || (*rm).is_connected == FALSE {
        return;
    }
    // ssh -t to the machine, docker exec -it there (never through the
    // master connection, as the machine's own terminals)
    let t = remote_machine_target(rm);
    let args = ssh_session_argv(&t, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
    gffi::g_ptr_array_add(args.cast(), container_shell_command(sel.engine, (*c).id).cast());
    gffi::g_ptr_array_add(args.cast(), null_mut());
    terminal_open_command(app, (*args).pdata as *const *const c_char, null());
    gffi::g_ptr_array_free(args.cast(), TRUE);
}

unsafe extern "C" fn on_action_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let j = &*(gio::g_task_get_task_data(res.cast()) as *const Job);
    let app = APP.get();
    let name = j.name.clone().unwrap_or_default();
    if !app.is_null() {
        if !j.ran || j.status != 0 {
            let why = if j.ran { containers_error_text(j.output) } else { gffi::g_strdup(error_or_empty(j).as_ptr()) };
            let msg = gffi::g_strdup_printf(tr("%1$s: %2$s").as_ptr(), name.as_ptr(), why);
            app_notice(app, msg, FALSE);
            gffi::g_free(msg.cast());
            gffi::g_free(why.cast());
        } else {
            let format = if j.action == CONTAINER_STOP {
                ctr_static("container", "%s stopped")
            } else if j.action == CONTAINER_RESTART {
                tr_static("%s restarted")
            } else {
                tr_static("%s started")
            };
            let msg = gffi::g_strdup_printf(format, name.as_ptr());
            app_notice(app, msg, FALSE);
            gffi::g_free(msg.cast());
        }
    }
    // List again, the machine's rows as they are until the answer
    let rm = job_machine(j);
    with_state(&j.machine, j.engine, |s| s.listed = false);
    if j.machine.is_empty() || !rm.is_null() {
        maybe_list(&j.machine, rm);
    }
}

/// Start, stop or restart the selected container (menu)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn machine_containers_action_selected(app: *mut AppData, action: c_int) {
    let Some(sel) = selected_full(app) else { return };
    let local = sel.machine.is_empty();
    if !local && (sel.rm.is_null() || (*sel.rm).is_connected == FALSE) {
        return;
    }
    let c = sel.c;
    let mut j = job_new(&sel.machine, if local { null_mut() } else { sel.rm }, sel.engine);
    j.name = Some(CStr::from_ptr((*c).name).to_owned());
    j.action = action;
    if j.mount.is_some() {
        j.command = container_action_command(sel.engine, action, (*c).id);
    } else {
        j.argv = container_action_argv(sel.engine, action, (*c).id);
    }
    let format = if action == CONTAINER_STOP {
        tr("Stopping %s…")
    } else if action == CONTAINER_RESTART {
        tr("Restarting %s…")
    } else {
        tr("Starting %s…")
    };
    let msg = gffi::g_strdup_printf(format.as_ptr(), (*c).name);
    app_notice(app, msg, FALSE);
    gffi::g_free(msg.cast());
    run_job(j, on_action_done);
}

/// c: start the container, or stop it when it runs (expand / collapse a
/// Docker or Podman row)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_containers_toggle_selected(app: *mut AppData) {
    let group = selected_group(app);
    let sel = if app.is_null() { None } else { selected_full(app) };
    if let Some(sel) = sel {
        machine_containers_action_selected(app, if (*sel.c).running != FALSE { CONTAINER_STOP } else { CONTAINER_START });
    } else if !group.is_null() && is(tree_nav_selected(app), CONTAINERS_ROW) {
        explorer_tree_toggle_expanded((*app).tree, group);
    }
}

/// Enter: a terminal in the container (expand / collapse a Docker or
/// Podman row)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn machine_containers_activate_selected(app: *mut AppData) {
    let row = selected(app);
    if is(row, CONTAINERS_ROW) {
        explorer_tree_toggle_expanded((*app).tree, row);
    } else if is(row, CONTAINER_ROW) {
        machine_containers_terminal_selected(app);
    }
}
