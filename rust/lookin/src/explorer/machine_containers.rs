//! The Docker and Podman containers of each machine in the Machines view
//! (explorer/machine_containers.rs): a Docker and a Podman row below the
//! local machine and below each connected remote machine, when the program
//! is installed there, listed on a worker thread when the machine is
//! expanded (here, or over vfs_exec_output() on a remote machine) and again on F5
//! or after an action; starting, stopping, restarting a container and a
//! terminal in it (`docker exec -it`, through ssh on a remote machine).

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Explorer};
use crate::core::containers::ContainerAction;
use crate::core::containers::{self, engine_from_program, Container, Engine};
use crate::core::vfs::vfs_exec_bytes;
use crate::core::view_modes::SidebarView;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::remote_store::RemoteMachine;
use crate::gettext::{ctr, tr};
use crate::glib as g;
use crate::terminal::terminal::terminal_open_command;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const CONTAINERS_ROW: &str = "containers";
const GROUP: &str = "containers";
const CONTAINER: &str = "container";
const HINT: &str = "container_hint";
const LOCAL_MACHINE: &str = "local_machine";
use crate::core::containers::CONTAINERS_MISSING;
use crate::core::ssh_session::SshArgv;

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
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static STATES: RefCell<HashMap<Vec<u8>, EngineState>> = RefCell::new(HashMap::new());
    static COLLAPSED: RefCell<HashSet<Vec<u8>>> = RefCell::new(HashSet::new());
}

fn state_key(machine: &[u8], engine: Engine) -> Vec<u8> {
    let mut k = machine.to_vec();
    k.push(b'/');
    k.extend_from_slice(engine.program().as_bytes());
    k
}

/// f on the state of engine on machine (created empty); f calls nothing
/// out of this module
fn with_state<R>(machine: &[u8], engine: Engine, f: impl FnOnce(&mut EngineState) -> R) -> R {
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
    let Some(app) = APP.get() else { return };
    if app.explorer.view() == SidebarView::Remote {
        app_emit(app, AppEvent::FilesChanged); // rebuilds the Machines view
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
    status: i32,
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
                a.output = g::make_valid(&out);
            }
            Err(e) => a.error = Some(e.message().as_bytes().to_vec()),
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
    APP.get()?.explorer.machine_copy(machine).filter(|m| m.is_connected)
}

fn on_listed(machine: Vec<u8>, engine: Engine, a: Answer) {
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
    for e in Engine::ALL {
        let start = with_state(machine, e, |s| {
            let start = !s.listed && !s.loading;
            s.loading |= start;
            start
        });
        if !start {
            continue;
        }
        let job = match (rm, mount_of(rm)) {
            (Some(_), Some(mount)) => Run::There { mount, command: e.list_command() },
            _ => Run::Here(e.list_argv()),
        };
        let machine = machine.to_vec();
        run_job(job, move |a| on_listed(machine, e, a));
    }
}

// ---- Rows ---------------------------------------------------------------

impl RowObj {
    fn append_container_row(&self, c: &Container) {
        let Some(row) = self.append(CONTAINER, c.name.as_bytes(), c.name.as_bytes(), c.id.as_bytes()) else { return };
        let running = c.running;
        row.set_glyph(if running { &b"container-running"[..] } else { b"container" });
        let state = if running { ctr("container", "running") } else { ctr("container", "stopped") };
        let mut text = c.image.as_bytes().to_vec();
        text.extend_from_slice(" \u{b7} ".as_bytes());
        text.extend_from_slice(state.as_bytes());
        let mut badge = format!(
            "<span foreground=\"{}\">",
            palette_color(if running { PAL_SUCCESS } else { PAL_FG_SUBTLE } as i32).as_str()
        )
        .into_bytes();
        badge.extend_from_slice(&g::markup_escape(&text));
        badge.extend_from_slice(b"</span>");
        row.set_badge(badge);
    }

    /// Append the Docker and Podman rows below machine_row: the local machine
    /// (rm None) or a connected remote machine. expanded: machine_row is shown
    /// expanded, so its containers are listed if they are not yet.
    pub fn append_containers(&self, app: App, rm: Option<&RemoteMachine>, expanded: bool) {
        APP.set(Some(app));
        let machine: Vec<u8> = rm.map(|m| m.id_bytes().unwrap_or_default()).unwrap_or_default();
        if rm.is_some_and(|m| !m.is_connected) {
            return;
        }
        if expanded {
            maybe_list(&machine, rm);
        }
        for engine in Engine::ALL {
            let (list, error) = with_state(&machine, engine, |s| (s.list.clone(), s.error.clone()));
            if list.is_none() && error.is_none() {
                continue; // not listed yet, or not installed
            }
            let name = engine.name().as_bytes();
            let program = engine.program().as_bytes();
            let Some(group) = self.append_container(GROUP, name, name, program) else { continue };
            group.set_glyph(b"container");
            if let Some(error) = &error {
                let text = g::printf_strs(&tr("%1$s does not answer: %2$s"), &[name, error]);
                group.append(HINT, &text, &text, program);
                continue;
            }
            let list = list.unwrap_or_default();
            group.set_badge(format!(
                "<span foreground=\"{}\">{}</span>",
                palette_color(PAL_FG_FAINT as i32).as_str(),
                list.len()
            ));
            if list.is_empty() {
                let none = tr("No containers");
                group.append(HINT, none.as_bytes(), none.as_bytes(), program);
            }
            for c in list.iter() {
                group.append_container_row(c);
            }
        }
    }

    /// The machine key of a machine row: "" here, else the machine id
    fn machine_key(&self) -> Vec<u8> {
        if self.is(LOCAL_MACHINE) {
            Vec::new()
        } else {
            self.path_bytes()
        }
    }

    fn group_key(&self, group: &RowObj) -> Vec<u8> {
        let mut k = self.machine_key();
        k.push(b'/');
        k.extend_from_slice(&group.path_bytes());
        k
    }
}

impl Explorer {
    fn restore_machine_groups(&self, machine: &RowObj) {
        let Some(tree) = self.tree().filter(|t| t.is_expanded(machine)) else { return };
        let mut j = 0;
        while let Some(group) = machine.child(j) {
            j += 1;
            if !group.is(GROUP) {
                continue;
            }
            let key = machine.group_key(&group);
            if !COLLAPSED.with_borrow(|c| c.contains(&key)) {
                tree.set_expanded(&group, true);
            }
        }
    }

    /// Expand the Docker and Podman rows of the expanded machines below root,
    /// unless they were collapsed
    pub fn machine_containers_restore_expanded(&self, root: &RowObj) {
        let Some(tree) = self.tree() else { return };
        let mut i = 0;
        while let Some(row) = root.child(i) {
            i += 1;
            if row.is(LOCAL_MACHINE) || row.is("remote") {
                self.restore_machine_groups(&row);
            } else if row.is("remote_folder") && tree.is_expanded(&row) {
                let mut j = 0;
                while let Some(machine) = row.child(j) {
                    if machine.is("remote") {
                        self.restore_machine_groups(&machine);
                    }
                    j += 1;
                }
            }
        }
    }
}

/// A machine row was expanded: list its containers (false: the row is also
/// the other modules'); a Docker or Podman row was expanded or collapsed:
/// remembered (true)
pub fn machine_containers_row_toggled(app: App, row: &RowObj, expanded: bool) -> bool {
    APP.set(Some(app));
    if expanded && row.is(LOCAL_MACHINE) {
        maybe_list(b"", None);
        return false;
    }
    if expanded && row.is("remote") {
        let id = row.path_bytes();
        maybe_list(&id, app.explorer.machine_copy(&id).as_ref());
        return false;
    }
    if !row.is(GROUP) {
        return false;
    }
    let Some(machine) = row.parent_or_root() else { return true };
    let key = machine.group_key(row);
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

impl Explorer {
    /// The selected row is a Docker or Podman row, a container or a hint
    pub fn machine_containers_owns_selected(&self) -> bool {
        self.selected_row().is_some_and(|r| r.is(GROUP) || r.is(CONTAINER) || r.is(HINT))
    }

    /// The Docker / Podman row of the selected row, None for another row
    fn containers_selected_group(&self) -> Option<RowObj> {
        let row = self.selected_row()?;
        if row.is(GROUP) {
            return Some(row);
        }
        if row.is(CONTAINER) || row.is(HINT) {
            return row.parent().filter(|g| g.is(GROUP));
        }
        None
    }

    /// The machine row of the selected row of Explorer::machine_containers_owns_selected()
    pub fn machine_containers_selected_machine_row(&self) -> Option<RowObj> {
        self.containers_selected_group()?.parent_or_root()
    }
}

/// The selected container with its engine, machine key and remote machine
/// id (None for the local one)
struct Selected {
    c: Container,
    engine: Engine,
    machine: Vec<u8>,
}

impl Explorer {
    fn selected_container(&self) -> Option<Selected> {
        let row = self.selected_row()?;
        let group = self.containers_selected_group()?;
        let mrow = group.parent_or_root()?;
        if !row.is(CONTAINER) {
            return None;
        }
        let e = engine_from_program(&group.path_bytes())?;
        let key = mrow.machine_key();
        let list = with_state(&key, e, |s| s.list.clone())?;
        let c = containers::find(&list, &row.path_bytes())?.clone();
        Some(Selected { c, engine: e, machine: key })
    }

    /// The selected container, None for another row, with its engine
    /// ("Docker" or "Podman") and the name of its remote machine (None for the
    /// local one)
    pub fn machine_containers_selected(&self) -> Option<(Container, &'static str, Option<Vec<u8>>)> {
        let sel = self.selected_container()?;
        let machine =
            if sel.machine.is_empty() { None } else { self.machine_copy(&sel.machine).map(|m| m.display_name()) };
        Some((sel.c, sel.engine.name(), machine))
    }
}

/// t: a terminal in the container
pub fn machine_containers_terminal_selected(app: App) {
    let Some(sel) = app.explorer.selected_container() else { return };
    let c = &sel.c;
    if !c.running {
        notice(app, &g::printf_s(&tr("%s is stopped: start it first (c)"), c.name.as_bytes()));
        return;
    }
    if sel.machine.is_empty() {
        terminal_open_command(app, &sel.engine.shell_argv(c.id.as_bytes()), None);
        return;
    }
    let Some(rm) = app.explorer.machine_copy(&sel.machine).filter(|m| m.is_connected) else { return };
    // ssh -t to the machine, docker exec -it there (never through the
    // master connection, as the machine's own terminals)
    let mut argv = rm.ssh_argv(SshArgv::TTY | SshArgv::NO_MUX);
    argv.push(sel.engine.shell_command(c.id.as_bytes()));
    terminal_open_command(app, &argv, None);
}

impl RemoteMachine {
    /// SshTarget::argv() of the machine
    fn ssh_argv(&self, flags: SshArgv) -> Vec<Vec<u8>> {
        self.target().argv(flags)
    }
}

fn on_action_done(machine: Vec<u8>, engine: Engine, name: Vec<u8>, action: ContainerAction, a: Answer) {
    if let Some(app) = APP.get() {
        if !a.ran || a.status != 0 {
            let why = if a.ran { containers::error_text(&a.output) } else { a.error.unwrap_or_default() };
            notice(app, &g::printf_strs(&tr("%1$s: %2$s"), &[&name, &why]));
        } else {
            let format = if action == ContainerAction::Stop {
                ctr("container", "%s stopped")
            } else if action == ContainerAction::Restart {
                tr("%s restarted")
            } else {
                tr("%s started")
            };
            notice(app, &g::printf_s(&format, &name));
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
pub fn machine_containers_action_selected(app: App, action: ContainerAction) {
    let Some(sel) = app.explorer.selected_container() else { return };
    let local = sel.machine.is_empty();
    let rm = if local { None } else { app.explorer.machine_copy(&sel.machine) };
    if !local && !rm.as_ref().is_some_and(|m| m.is_connected) {
        return;
    }
    let c = &sel.c;
    let job = match mount_of(rm.as_ref()) {
        Some(mount) => Run::There { mount, command: sel.engine.action_command(action, c.id.as_bytes()) },
        None => Run::Here(sel.engine.action_argv(action, c.id.as_bytes())),
    };
    let format = if action == ContainerAction::Stop {
        tr("Stopping %s…")
    } else if action == ContainerAction::Restart {
        tr("Restarting %s…")
    } else {
        tr("Starting %s…")
    };
    notice(app, &g::printf_s(&format, c.name.as_bytes()));
    let (machine, engine, name) = (sel.machine.clone(), sel.engine, c.name.as_bytes().to_vec());
    run_job(job, move |a| on_action_done(machine, engine, name, action, a));
}

/// c: start the container, or stop it when it runs (expand / collapse a
/// Docker or Podman row)
pub fn machine_containers_toggle_selected(app: App) {
    if let Some(sel) = app.explorer.selected_container() {
        machine_containers_action_selected(
            app,
            if sel.c.running { ContainerAction::Stop } else { ContainerAction::Start },
        );
    } else if let Some(group) =
        app.explorer.containers_selected_group().filter(|_| app.explorer.selected_row().is_some_and(|r| r.is(GROUP)))
    {
        if let Some(tree) = app.explorer.tree() {
            tree.toggle_expanded(&group);
        }
    }
}

/// Enter: a terminal in the container (expand / collapse a Docker or
/// Podman row)
pub fn machine_containers_activate_selected(app: App) {
    let Some(row) = app.explorer.selected_row() else { return };
    if row.is(GROUP) {
        if let Some(tree) = app.explorer.tree() {
            tree.toggle_expanded(&row);
        }
    } else if row.is(CONTAINER) {
        machine_containers_terminal_selected(app);
    }
}
