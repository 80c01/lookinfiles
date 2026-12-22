//! The Docker and Podman containers of each machine in the Machines view
//! (explorer/machine_containers.rs): a Docker and a Podman row below the
//! local machine and below each connected remote machine, when the program
//! is installed there, listed on a worker thread when the machine is
//! expanded (here, or over vfs_exec() on a remote machine) and again on F5
//! or after an action; starting, stopping, restarting a container and a
//! terminal in it (`docker exec -it`, through ssh on a remote machine).

use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, app_static, App};
use crate::core::containers::{self, engine_from_program, engine_name, engine_program, Container};
use crate::core::ssh_session::ssh_session_argv;
use crate::core::vfs::vfs_exec_bytes;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::remote_store::{machine_copy, RemoteMachine};
use crate::explorer::tree_nav::{explorer_view, tree_nav_selected_row, tree_nav_tree};
use crate::gettext::{ctr, tr};
use crate::glib as g;
use crate::terminal::terminal::terminal_open_command;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

pub const CONTAINERS_ROW: &CStr = c"containers";
const GROUP: &str = "containers";
const CONTAINER: &str = "container";
const HINT: &str = "container_hint";
const LOCAL_MACHINE: &str = "local_machine";
/// CONTAINER_ENGINE_COUNT, CONTAINER_START / STOP / RESTART,
/// CONTAINERS_MISSING (containers.rs)
const ENGINE_COUNT: c_int = 2;
use crate::core::app_types::SIDEBAR_VIEW_REMOTE;
use crate::core::containers::{CONTAINERS_MISSING, CONTAINER_RESTART, CONTAINER_START, CONTAINER_STOP};
use crate::core::ssh_session::{SSH_ARGV_NO_MUX, SSH_ARGV_TTY};

/// What is known of one engine on one machine
#[derive(Default)]
struct EngineState {
    /// None until listed
    list: Option<Rc<Vec<Container>>>,
    /// why it could not list, None when it could
    error: Option<Vec<u8>>,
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

fn state_key(machine: &[u8], engine: c_int) -> Vec<u8> {
    let mut k = machine.to_vec();
    k.push(b'/');
    k.extend_from_slice(engine_program(engine).to_bytes());
    k
}

/// f on the state of engine on machine (created empty); f calls nothing
/// out of this module
fn with_state<R>(machine: &[u8], engine: c_int, f: impl FnOnce(&mut EngineState) -> R) -> R {
    let key = state_key(machine, engine);
    STATES.with_borrow_mut(|states| f(states.entry(key).or_default()))
}

fn notice(app: App, msg: &[u8]) {
    crate::core::app_events::notice(app, Some(msg), false);
}

/// List the containers of the machine id again ("" the local machine, None
/// every machine) at the next redraw; at disconnect, forget them
pub fn machine_containers_forget(id: Option<&[u8]>) {
    STATES.with_borrow_mut(|states| {
        for (k, s) in states.iter_mut() {
            if id.is_none_or(|id| k.starts_with(id) && k.get(id.len()) == Some(&b'/')) {
                s.listed = false; // the rows stay until the new answer
            }
        }
    });
}

fn redraw() {
    let app = APP.get();
    if explorer_view(app) == Some(SIDEBAR_VIEW_REMOTE) {
        app_emit(app_static(app), APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
}

// ---- Commands on a worker thread ----------------------------------------

/// What a job runs: argv here, or a command in the folder of a remote machine
enum Run {
    Here(Vec<Vec<u8>>),
    There { mount: Vec<u8>, command: Vec<u8> },
}

/// The answer of a job
#[derive(Default)]
struct Answer {
    ran: bool,
    status: c_int,
    output: Vec<u8>,
    error: Option<Vec<u8>>,
}

/// argv here (worker thread)
fn run_here(argv: &[Vec<u8>], a: &mut Answer) {
    let Some(program) = argv.first() else { return };
    if glib::find_program_in_path(g::path_from_bytes(program)).is_none() {
        a.ran = true;
        a.status = CONTAINERS_MISSING;
        return;
    }
    let args: Vec<std::ffi::OsString> = argv.iter().map(|s| g::path_from_bytes(s).into_os_string()).collect();
    let args: Vec<&std::ffi::OsStr> = args.iter().map(|s| s.as_os_str()).collect();
    let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE;
    let result = gio::Subprocess::newv(&args, flags).and_then(|p| {
        let (out, _) = p.communicate(None, None::<&gio::Cancellable>)?;
        Ok((p, out))
    });
    match result {
        Ok((p, out)) => {
            a.ran = true;
            a.status = if p.has_exited() { p.exit_status() } else { -1 };
            if let Some(out) = out {
                a.output = g::make_valid(&out);
            }
        }
        Err(e) => a.error = Some(e.message().as_bytes().to_vec()),
    }
}

/// A job's run (worker thread)
fn run(job: &Run) -> Answer {
    let mut a = Answer::default();
    match job {
        Run::There { mount, command } => match vfs_exec_bytes(mount, command, None, None) {
            Ok((out, status)) => {
                a.ran = true;
                a.status = status;
                if let Some(out) = out {
                    a.output = g::make_valid(&out);
                }
            }
            Err(e) => a.error = Some(e.map(|e| e.message().as_bytes().to_vec()).unwrap_or_default()),
        },
        Run::Here(argv) => run_here(argv, &mut a),
    }
    a
}

/// Run job on a worker thread, then done with the answer on this one
fn run_job(job: Run, done: impl FnOnce(Answer) + 'static) {
    let worker = gio::spawn_blocking(move || run(&job));
    glib::MainContext::default().spawn_local(async move {
        done(worker.await.unwrap_or_default());
    });
}

/// A remote machine still connected (None for the local machine or one gone)
fn job_machine(machine: &[u8]) -> Option<RemoteMachine> {
    if machine.is_empty() {
        return None;
    }
    machine_copy(APP.get(), machine).filter(|m| m.is_connected)
}

fn on_listed(machine: Vec<u8>, engine: c_int, a: Answer) {
    if !machine.is_empty() && job_machine(&machine).is_none() {
        with_state(&machine, engine, |s| s.loading = false);
        return; // disconnected meanwhile
    }
    let (mut list, mut error, mut absent) = (None, None, false);
    if !a.ran {
        error = Some(a.error.unwrap_or_default());
    } else if a.status == CONTAINERS_MISSING {
        absent = true;
    } else if a.status != 0 {
        error = Some(containers::error_text(&a.output));
    } else {
        list = Some(Rc::new(containers::parse(&a.output)));
    }
    // the old list is dropped here, out of the borrow
    let (was_shown, _old) = with_state(&machine, engine, |s| {
        s.loading = false;
        s.listed = true;
        let was_shown = s.list.is_some() || s.error.is_some();
        s.error = error;
        s.absent = absent;
        (was_shown, std::mem::replace(&mut s.list, list))
    });
    if was_shown || !absent {
        redraw();
    }
}

/// The folder of a remote machine (None: the local machine)
fn mount_of(rm: Option<&RemoteMachine>) -> Option<Vec<u8>> {
    rm.and_then(RemoteMachine::mount_point_bytes)
}

/// List the containers of both engines on the machine (rm None: here)
/// unless done
fn maybe_list(machine: &[u8], rm: Option<&RemoteMachine>) {
    if rm.is_some_and(|m| !m.is_connected || m.mount_point_bytes().is_none()) {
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
        let job = match (rm, mount_of(rm)) {
            (Some(_), Some(mount)) => Run::There { mount, command: containers::list_command(e) },
            _ => Run::Here(containers::list_argv(e)),
        };
        let machine = machine.to_vec();
        run_job(job, move |a| on_listed(machine, e, a));
    }
}

// ---- Rows ---------------------------------------------------------------

fn append_container_row(parent: &RowObj, c: &Container) {
    let Some(row) = parent.append(CONTAINER, c.name.to_bytes(), c.name.to_bytes(), c.id.to_bytes()) else { return };
    let running = c.running;
    row.set_glyph(if running { &b"container-running"[..] } else { b"container" });
    let state = if running { ctr("container", "running") } else { ctr("container", "stopped") };
    let mut text = c.image.to_bytes().to_vec();
    text.extend_from_slice(" \u{b7} ".as_bytes());
    text.extend_from_slice(state.as_bytes());
    let mut badge = format!("<span foreground=\"{}\">",
                            palette_color(if running { PAL_SUCCESS } else { PAL_FG_SUBTLE } as c_int).as_str()).into_bytes();
    badge.extend_from_slice(&g::markup_escape(&text));
    badge.extend_from_slice(b"</span>");
    row.set_badge(badge);
}

/// Append the Docker and Podman rows below machine_row: the local machine
/// (rm None) or a connected remote machine. expanded: machine_row is shown
/// expanded, so its containers are listed if they are not yet.
pub fn machine_containers_append(machine_row: &RowObj, app: *mut AppData, rm: Option<&RemoteMachine>, expanded: bool) {
    APP.set(app);
    let machine: Vec<u8> = rm.map(|m| m.id_bytes().unwrap_or_default()).unwrap_or_default();
    if rm.is_some_and(|m| !m.is_connected) {
        return;
    }
    if expanded {
        maybe_list(&machine, rm);
    }
    for engine in 0..ENGINE_COUNT {
        let (list, error) = with_state(&machine, engine, |s| (s.list.clone(), s.error.clone()));
        if list.is_none() && error.is_none() {
            continue; // not listed yet, or not installed
        }
        let name = engine_name(engine).to_bytes();
        let program = engine_program(engine).to_bytes();
        let Some(group) = machine_row.append_container(GROUP, name, name, program) else { continue };
        group.set_glyph(b"container");
        if let Some(error) = &error {
            let text = g::printf_strs(&tr("%1$s does not answer: %2$s"), &[name, error]);
            group.append(HINT, &text, &text, program);
            continue;
        }
        let list = list.unwrap_or_default();
        group.set_badge(format!("<span foreground=\"{}\">{}</span>", palette_color(PAL_FG_FAINT as c_int).as_str(),
                                list.len()));
        if list.is_empty() {
            let none = tr("No containers");
            group.append(HINT, none.as_bytes(), none.as_bytes(), program);
        }
        for c in list.iter() {
            append_container_row(&group, c);
        }
    }
}

/// The machine key of a machine row: "" here, else the machine id
fn machine_key(machine_row: &RowObj) -> Vec<u8> {
    if machine_row.is(LOCAL_MACHINE) {
        Vec::new()
    } else {
        machine_row.path_bytes()
    }
}

fn group_key(machine_row: &RowObj, group: &RowObj) -> Vec<u8> {
    let mut k = machine_key(machine_row);
    k.push(b'/');
    k.extend_from_slice(&group.path_bytes());
    k
}

fn restore_machine(app: App, machine: &RowObj) {
    let Some(tree) = tree_nav_tree(app.as_raw()).filter(|t| t.is_expanded(machine)) else { return };
    let mut j = 0;
    while let Some(group) = machine.child(j) {
        j += 1;
        if !group.is(GROUP) {
            continue;
        }
        let key = group_key(machine, &group);
        if !COLLAPSED.with_borrow(|c| c.contains(&key)) {
            tree.set_expanded(&group, true);
        }
    }
}

/// Expand the Docker and Podman rows of the expanded machines below root,
/// unless they were collapsed
pub fn machine_containers_restore_expanded(app: *mut AppData, root: &RowObj) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(tree) = tree_nav_tree(app.as_raw()) else { return };
    let mut i = 0;
    while let Some(row) = root.child(i) {
        i += 1;
        if row.is(LOCAL_MACHINE) || row.is("remote") {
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
    }
}

/// A machine row was expanded: list its containers (false: the row is also
/// the other modules'); a Docker or Podman row was expanded or collapsed:
/// remembered (true)
pub fn machine_containers_row_toggled(app: *mut AppData, row: &RowObj, expanded: bool) -> bool {
    APP.set(app);
    if expanded && row.is(LOCAL_MACHINE) {
        maybe_list(b"", None);
        return false;
    }
    if expanded && row.is("remote") {
        let id = row.path_bytes();
        maybe_list(&id, machine_copy(app, &id).as_ref());
        return false;
    }
    if !row.is(GROUP) {
        return false;
    }
    let Some(machine) = row.parent_or_root() else { return true };
    let key = group_key(&machine, row);
    COLLAPSED.with_borrow_mut(|c| {
        if expanded {
            c.remove(&key);
        } else {
            c.insert(key);
        }
    });
    true
}

/// Expand or collapse every Docker and Podman row (next redraw)
pub fn machine_containers_set_expanded(expanded: bool) {
    if expanded {
        COLLAPSED.with_borrow_mut(|c| c.clear());
        return;
    }
    let keys: Vec<Vec<u8>> = STATES.with_borrow(|states| states.keys().cloned().collect());
    COLLAPSED.with_borrow_mut(|c| c.extend(keys));
}

// ---- Selection and actions ----------------------------------------------

/// The selected row is a Docker or Podman row, a container or a hint
pub fn machine_containers_owns_selected(app: *mut AppData) -> bool {
    tree_nav_selected_row(app).is_some_and(|r| r.is(GROUP) || r.is(CONTAINER) || r.is(HINT))
}

/// The Docker / Podman row of the selected row, None for another row
fn selected_group(app: App) -> Option<RowObj> {
    let row = tree_nav_selected_row(app.as_raw())?;
    if row.is(GROUP) {
        return Some(row);
    }
    if row.is(CONTAINER) || row.is(HINT) {
        return row.parent().filter(|g| g.is(GROUP));
    }
    None
}

/// The machine row of the selected row of machine_containers_owns_selected()
pub fn machine_containers_selected_machine_row(app: *mut AppData) -> Option<RowObj> {
    let app = app_static(app);
    selected_group(app)?.parent_or_root()
}

/// The selected container with its engine, machine key and remote machine
/// id (None for the local one)
struct Selected {
    c: Container,
    engine: c_int,
    machine: Vec<u8>,
}

fn selected_full(app: App) -> Option<Selected> {
    let row = tree_nav_selected_row(app.as_raw())?;
    let group = selected_group(app)?;
    let mrow = group.parent_or_root()?;
    if !row.is(CONTAINER) {
        return None;
    }
    let e = engine_from_program(&group.path_bytes());
    if e < 0 {
        return None;
    }
    let key = machine_key(&mrow);
    let list = with_state(&key, e, |s| s.list.clone())?;
    let c = containers::find(&list, &row.path_bytes())?.clone();
    Some(Selected { c, engine: e, machine: key })
}

/// The selected container, None for another row, with its engine
/// ("Docker" or "Podman") and the name of its remote machine (None for the
/// local one)
pub fn machine_containers_selected(app: *mut AppData) -> Option<(Container, &'static CStr, Option<Vec<u8>>)> {
    let app = app_static(app);
    let sel = selected_full(app)?;
    let machine = if sel.machine.is_empty() {
        None
    } else {
        machine_copy(app.as_raw(), &sel.machine).map(|m| m.display_name())
    };
    Some((sel.c, engine_name(sel.engine), machine))
}

/// t: a terminal in the container
pub fn machine_containers_terminal_selected(app: *mut AppData) {
    let app = app_static(app);
    let Some(sel) = selected_full(app) else { return };
    let c = &sel.c;
    if !c.running {
        notice(app, &g::printf_s(&tr("%s is stopped: start it first (c)"), c.name.to_bytes()));
        return;
    }
    if sel.machine.is_empty() {
        terminal_open_command(app.as_raw(), &containers::shell_argv(sel.engine, c.id.to_bytes()), None);
        return;
    }
    let Some(rm) = machine_copy(app.as_raw(), &sel.machine).filter(|m| m.is_connected) else { return };
    // ssh -t to the machine, docker exec -it there (never through the
    // master connection, as the machine's own terminals)
    let mut argv = ssh_argv(&rm, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
    argv.push(containers::shell_command(sel.engine, c.id.to_bytes()));
    terminal_open_command(app.as_raw(), &argv, None);
}

/// ssh_session_argv() of the machine
fn ssh_argv(rm: &RemoteMachine, flags: c_int) -> Vec<Vec<u8>> {
    // SAFETY: a live machine; its target borrows its strings for the call;
    // the array is ours, of C strings, freed with them
    unsafe {
        let t = rm.target();
        let args = ssh_session_argv(&t, flags);
        let argv = g::ptr_array_items(args.cast())
            .iter()
            .map(|&a| g::cstr(a as *const std::ffi::c_char).unwrap_or_default().to_vec())
            .collect();
        gtk4::glib::ffi::g_ptr_array_free(args.cast(), glib::ffi::GTRUE);
        argv
    }
}

fn on_action_done(machine: Vec<u8>, engine: c_int, name: Vec<u8>, action: c_int, a: Answer) {
    let app = APP.get();
    if !app.is_null() {
        if !a.ran || a.status != 0 {
            let why = if a.ran { containers::error_text(&a.output) } else { a.error.unwrap_or_default() };
            notice(app_static(app), &g::printf_strs(&tr("%1$s: %2$s"), &[&name, &why]));
        } else {
            let format = if action == CONTAINER_STOP {
                ctr("container", "%s stopped")
            } else if action == CONTAINER_RESTART {
                tr("%s restarted")
            } else {
                tr("%s started")
            };
            notice(app_static(app), &g::printf_s(&format, &name));
        }
    }
    // List again, the machine's rows as they are until the answer
    with_state(&machine, engine, |s| s.listed = false);
    let rm = job_machine(&machine);
    if machine.is_empty() || rm.is_some() {
        maybe_list(&machine, rm.as_ref());
    }
}

/// Start, stop or restart the selected container (menu)
pub fn machine_containers_action_selected(app: *mut AppData, action: c_int) {
    let app = app_static(app);
    let Some(sel) = selected_full(app) else { return };
    let local = sel.machine.is_empty();
    let rm = if local { None } else { machine_copy(app.as_raw(), &sel.machine) };
    if !local && !rm.as_ref().is_some_and(|m| m.is_connected) {
        return;
    }
    let c = &sel.c;
    let job = match mount_of(rm.as_ref()) {
        Some(mount) => Run::There { mount, command: containers::action_command(sel.engine, action, c.id.to_bytes()) },
        None => Run::Here(containers::action_argv(sel.engine, action, c.id.to_bytes())),
    };
    let format = if action == CONTAINER_STOP {
        tr("Stopping %s…")
    } else if action == CONTAINER_RESTART {
        tr("Restarting %s…")
    } else {
        tr("Starting %s…")
    };
    notice(app, &g::printf_s(&format, c.name.to_bytes()));
    let (machine, engine, name) = (sel.machine.clone(), sel.engine, c.name.to_bytes().to_vec());
    run_job(job, move |a| on_action_done(machine, engine, name, action, a));
}

/// c: start the container, or stop it when it runs (expand / collapse a
/// Docker or Podman row)
pub fn machine_containers_toggle_selected(app: *mut AppData) {
    let app = app_static(app);
    if let Some(sel) = selected_full(app) {
        machine_containers_action_selected(app.as_raw(), if sel.c.running { CONTAINER_STOP } else { CONTAINER_START });
    } else if let Some(group) = selected_group(app).filter(|_| tree_nav_selected_row(app.as_raw()).is_some_and(|r| r.is(GROUP))) {
        if let Some(tree) = tree_nav_tree(app.as_raw()) {
            tree.toggle_expanded(&group);
        }
    }
}

/// Enter: a terminal in the container (expand / collapse a Docker or
/// Podman row)
pub fn machine_containers_activate_selected(app: *mut AppData) {
    let Some(row) = tree_nav_selected_row(app) else { return };
    if row.is(GROUP) {
        if let Some(tree) = tree_nav_tree(app) {
            tree.toggle_expanded(&row);
        }
    } else if row.is(CONTAINER) {
        machine_containers_terminal_selected(app);
    }
}
