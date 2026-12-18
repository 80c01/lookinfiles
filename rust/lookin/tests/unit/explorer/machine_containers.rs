//! Unit tests of machine_containers
//! (rust/lookin/src/explorer/machine_containers.rs): the Docker and Podman
//! rows below the local machine and a remote one (listed when the machine
//! is expanded, absent programs left out, an error, no containers, the
//! containers with their badges), listed again after forget or an action,
//! dropped when the machine disconnects meanwhile, the expanded state kept
//! and restored, the selection queries, and the keys (a terminal in a
//! running container here or through ssh, a stopped one, start / stop /
//! restart with their notices, Enter and c on a Docker row). docker and
//! podman are fake scripts in folders put in PATH (here) or in the PATH of
//! the commands the machine's fake ssh runs (a script standing for the C
//! test's program run as ssh); the terminals are real
//! (support/terminal_spy.rs), their docker the fake one. Needs a display:
//! skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use lookin::core::app_events::{app_events_subscribe, app_notice, app_notice_get, APP_EVENT_FILES_CHANGED};
use lookin::core::app_types::AppData;
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program};
use lookin::core::vfs::{vfs_mount, vfs_shutdown};
use lookin::explorer::explorer_row::{explorer_row_append_container, explorer_row_child, explorer_row_is,
                                     explorer_row_n_children, explorer_row_remove_children, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_is_expanded,
                                      explorer_tree_new, explorer_tree_select, explorer_tree_set_expanded,
                                      explorer_tree_unselect_all};
use lookin::explorer::machine_containers::{machine_containers_action_selected, machine_containers_activate_selected,
                                           machine_containers_append, machine_containers_forget,
                                           machine_containers_owns_selected, machine_containers_restore_expanded,
                                           machine_containers_row_toggled, machine_containers_selected,
                                           machine_containers_selected_machine_row, machine_containers_set_expanded,
                                           machine_containers_terminal_selected, machine_containers_toggle_selected};
use lookin::explorer::remote_store::{remote_machine_add, remote_machine_target, RemoteMachine};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int};
use std::os::unix::fs::PermissionsExt;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "machine_containers",
    display: true,
    cases: &[
        ("rows", rows),
        ("disconnected_meanwhile", disconnected_meanwhile),
        ("listed_once", listed_once),
        ("hint_keys", hint_keys),
        ("expanded", expanded),
        ("selection_and_keys", selection_and_keys),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

const HOST: &str = "mctest-host";
// SidebarView of app_types.h
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_REMOTE: c_int = 3;
// Row types of explorer/local_machine.h and explorer/machine_containers.h
const LOCAL_MACHINE_ROW: &str = "local_machine";
const CONTAINERS_ROW: &str = "containers";
// core/containers.h
const CONTAINERS_FORMAT: &str = "{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.CreatedAt}}|{{.Ports}}";
const CONTAINER_START: c_int = 0;
const CONTAINER_STOP: c_int = 1;
const CONTAINER_RESTART: c_int = 2;

type Row = *mut ExplorerRow;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static FAKE_DIR: RefCell<String> = const { RefCell::new(String::new()) };
    static RUNTIME: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<*mut std::ffi::c_void> = const { Cell::new(null_mut()) };
    static RM: Cell<*mut RemoteMachine> = const { Cell::new(null_mut()) };
}

/// The machine's ssh (the C test ran itself as ssh): the command, its last
/// argument, in a shell with the remote engines
const FAKE_SSH: &str = "#!/bin/sh\n\
    n=$#; i=0; found=\n\
    for a; do i=$((i+1)); last=$a; if [ $i -lt $n ]; then case $a in *mctest-host*) found=1;; esac; fi; done\n\
    [ -n \"$found\" ] || exit 127\n\
    PATH=\"$FAKE_DIR/bin-remote:$FAKE_DIR/tools\" FAKE_HOST=remote exec /bin/sh -c \"$last\"\n";

fn init() {
    setenv("LANGUAGE", "C");
    setenv("LOOKINFILES_SSH_LIBSSH", "0");
    let runtime = tmp_dir("machine-containers-XXXXXX").to_str().unwrap().to_string();
    setenv("XDG_RUNTIME_DIR", &runtime);
    let fake_dir = format!("{runtime}/fake");
    for sub in ["local", "remote", "bin-local", "bin-remote", "tools"] {
        // (the C ignored failures here)
        let _ = std::fs::create_dir_all(format!("{fake_dir}/{sub}"));
    }
    std::os::unix::fs::symlink("/bin/sh", format!("{fake_dir}/tools/sh")).unwrap();
    let ssh = format!("{runtime}/ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(&ssh);
    // SAFETY: a C string
    unsafe { ssh_session_set_program(p.as_ptr()) };
    setenv("FAKE_DIR", &fake_dir);
    setenv("PATH", &format!("{fake_dir}/bin-local:{fake_dir}/tools"));
    FAKE_DIR.set(fake_dir);
    RUNTIME.set(runtime);
}

fn fini() {
    // SAFETY: no mount used after this
    unsafe { vfs_shutdown() };
    let runtime = RUNTIME.with_borrow(String::clone);
    let _ = std::process::Command::new("/bin/rm").args(["-rf", &runtime]).status();
}

unsafe extern "C" fn on_files(_app: *mut AppData) {
    CALLS.with_borrow_mut(|c| c.push_str("[files]"));
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

const SCRIPT: &str = "#!/bin/sh\n\
    e=${0##*/}; d=$FAKE_DIR/${FAKE_HOST:-local}\n\
    echo \"$e $*\" >> \"$d/log\"\n\
    if [ \"$1\" = ps ]; then f=$d/$e.ps; else f=$d/$e.act; fi\n\
    [ -f \"$f\" ] && while IFS= read -r l || [ -n \"$l\" ]; do printf '%s\\n' \"$l\"; done < \"$f\"\n\
    s=0; [ -f \"$f.status\" ] && read -r s < \"$f.status\"\n\
    exit $s\n";

const LISTING: &str = "a1|web|nginx:latest|running|Up 3 hours|2026-01-01|80/tcp\n\
                       b2|db|postgres:16|exited|Exited (0)|2026-01-02|\n";

fn fake(rel: &str) -> String {
    FAKE_DIR.with_borrow(|d| format!("{d}/{rel}"))
}

fn put(host: &str, name: &str, text: Option<&str>) {
    let p = fake(&format!("{host}/{name}"));
    // (the C ignored failures here)
    match text {
        None => {
            let _ = std::fs::remove_file(&p);
        }
        Some(t) => {
            let _ = std::fs::write(&p, t);
        }
    }
}

fn install(host: &str, engine: &str, yes: bool) {
    let bin = fake(&format!("bin-{host}/{engine}"));
    if yes {
        let _ = std::fs::write(&bin, SCRIPT);
        let _ = std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755));
    } else {
        let _ = std::fs::remove_file(&bin);
    }
}

fn take_log(host: &str) -> String {
    let p = fake(&format!("{host}/log"));
    let text = std::fs::read_to_string(&p).unwrap_or_default();
    let _ = std::fs::remove_file(&p);
    text
}

fn app() -> *mut AppData {
    APP.get()
}

fn tree() -> *mut std::ffi::c_void {
    TREE.get()
}

fn rm() -> *mut RemoteMachine {
    RM.get()
}

fn set_connected(yes: bool) {
    // SAFETY: the machine
    unsafe { (*rm()).is_connected = yes as glib::gboolean };
}

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
}

/// A child of this process still runs: the fake docker or the ssh stand-in
fn has_children() -> bool {
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else { return false };
    for tid in dir.flatten() {
        let p = tid.path().join("children");
        if let Ok(text) = std::fs::read_to_string(p) {
            if !text.trim().is_empty() {
                return true;
            }
        }
    }
    false
}

/// Spin ms, then until the commands started meanwhile are done (up to 10
/// s) and their answers read: no fixed wait is long enough on a loaded
/// machine
fn settle(ms: i64) {
    spin(ms);
    let end = now() + 10_000_000;
    while has_children() && now() < end {
        spin(20);
    }
    spin(100);
}

fn gstr(s: &str) -> *mut c_char {
    crate::support::app::gstr(s)
}

fn setup() {
    if app().is_null() {
        calls_clear();
        // SAFETY: GTK started; a zeroed AppData and machine (kept, as in the C)
        unsafe {
            let app = crate::support::app::app_new();
            APP.set(app);
            app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
            let rm = glib::g_malloc0(std::mem::size_of::<RemoteMachine>()) as *mut RemoteMachine;
            RM.set(rm);
            (*rm).id = gstr("rem_r");
            (*rm).name = gstr("Server");
            (*rm).host = gstr(HOST);
            (*rm).remote_path = gstr("/");
            (*rm).mount_point = gstr("/virtual/r");
            (*rm).is_connected = 1;
            remote_machine_add(app, rm);
            let t = remote_machine_target(rm);
            let sock = owned(ssh_session_control_path(&t)).unwrap();
            // the master is "up" (the C ignored a failure here)
            let _ = std::fs::write(&sock, "");
            vfs_mount((*rm).mount_point, &t, c"/".as_ptr());
            let tr = explorer_tree_new();
            TREE.set(tr);
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_scrolled_window_set_child(scroll.cast(), explorer_tree_get_widget(tr));
            let win = g::gtk_window_new();
            g::gtk_window_set_child(win.cast(), scroll);
            g::gtk_window_present(win.cast());
            (*app).tree = tr.cast();
            crate::support::terminal_spy::setup(app);
        }
    }
    for host in ["local", "remote"] {
        install(host, "docker", true);
        install(host, "podman", false);
        put(host, "docker.ps", Some(LISTING));
        put(host, "docker.ps.status", None);
        put(host, "docker.act", Some("a1\n"));
        put(host, "docker.act.status", None);
    }
    set_connected(true);
    // SAFETY: the app and its tree
    unsafe {
        machine_containers_forget(null());
        machine_containers_set_expanded(1);
        explorer_row_remove_children(explorer_tree_get_root(tree()));
        (*app()).sidebar_view = SIDEBAR_VIEW_REMOTE;
        app_notice(app(), null(), 0);
    }
    spin(50);
    calls_clear();
    take_log("local");
    take_log("remote");
}

fn is(row: Row, t: &str) -> bool {
    let c = cstr(t);
    // SAFETY: a live row
    unsafe { explorer_row_is(row, c.as_ptr()) != 0 }
}

fn rows_text(s: &mut String, row: Row) {
    // SAFETY: live rows and their strings
    unsafe {
        for i in 0..explorer_row_n_children(row) {
            let c = explorer_row_child(row, i);
            s.push_str(&format!(" {} {}", borrowed((*c).type_).unwrap(), borrowed((*c).name).unwrap()));
            if !(*c).badge.is_null() && *(*c).badge != 0 {
                let mut plain: *mut c_char = null_mut();
                gtk4::pango::ffi::pango_parse_markup((*c).badge, -1, 0, null_mut(), &mut plain, null_mut(), null_mut());
                s.push_str(&format!(" [{}]", owned(plain).unwrap_or_default()));
            }
            if explorer_row_n_children(c) > 0 {
                s.push_str(&format!(" {}{{", if explorer_tree_is_expanded(tree(), c) != 0 { "+" } else { "-" }));
                rows_text(s, c);
                s.push_str(" }");
            }
        }
    }
}

fn root() -> Row {
    // SAFETY: the tree
    unsafe { explorer_tree_get_root(tree()) }
}

/// The local machine and the remote one (expanded), the containers below
fn rebuild(expanded: bool) -> String {
    let root = root();
    // SAFETY: the tree's rows, the app, the machine
    unsafe {
        explorer_row_remove_children(root);
        let lm = cstr(LOCAL_MACHINE_ROW);
        let local = explorer_row_append_container(root, lm.as_ptr(), c"host".as_ptr(), c"host".as_ptr(), c"".as_ptr());
        machine_containers_append(local, app(), null_mut(), expanded as glib::gboolean);
        let remote = explorer_row_append_container(root, c"remote".as_ptr(), c"r".as_ptr(), c"r".as_ptr(),
                                                   c"rem_r".as_ptr());
        machine_containers_append(remote, app(), rm(), expanded as glib::gboolean);
        if expanded {
            explorer_tree_set_expanded(tree(), local, 1);
            explorer_tree_set_expanded(tree(), remote, 1);
        }
        machine_containers_restore_expanded(app(), root);
    }
    let mut s = String::new();
    rows_text(&mut s, root);
    s
}

fn find_row(t: &str, path: Option<&str>, nth: usize) -> Row {
    let mut stack = vec![root()];
    let mut found = Vec::new();
    while !stack.is_empty() {
        let r = stack.remove(0);
        // SAFETY: live rows
        unsafe {
            for i in 0..explorer_row_n_children(r) {
                let c = explorer_row_child(r, i);
                if is(c, t) && (path.is_none() || borrowed((*c).path) == path) {
                    found.push(c);
                }
                stack.push(c);
            }
        }
    }
    assert!(found.len() > nth);
    found[nth]
}

const ROWS: &str = " local_machine host +{ containers Docker [2] +{ container web [nginx:latest · running] \
                    container db [postgres:16 · stopped] } } \
                    remote r +{ containers Docker [2] +{ container web [nginx:latest · running] \
                    container db [postgres:16 · stopped] } }";

fn ps_line() -> String {
    format!("docker ps -a --format {CONTAINERS_FORMAT}\n")
}

fn forget(id: Option<&str>) {
    let c = id.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { machine_containers_forget(c.as_ref().map_or(null(), |c| c.as_ptr())) };
}

fn toggled(row: Row, expanded: bool) -> bool {
    // SAFETY: the app, NULL or a live row
    unsafe { machine_containers_row_toggled(app(), row, expanded as glib::gboolean) != 0 }
}

fn glyph(row: Row) -> Option<&'static str> {
    // SAFETY: a live row
    unsafe { borrowed((*row).glyph) }
}

fn rows() {
    if no_display() {
        return;
    }
    setup();
    // Collapsed: nothing listed, no rows
    assert_eq!(rebuild(false), " local_machine host remote r");
    spin(300);
    assert_eq!(take_log("local"), "");
    // Expanded: both engines asked here and there; podman absent
    rebuild(true);
    settle(600);
    assert_eq!(take_log("local"), ps_line());
    assert_eq!(take_log("remote"), ps_line());
    assert_eq!(calls(), "[files][files]");
    assert_eq!(rebuild(true), ROWS);
    assert_eq!(glyph(find_row("container", Some("a1"), 0)), Some("container-running"));
    assert_eq!(glyph(find_row("container", Some("b2"), 0)), Some("container"));
    // Kept until forgotten
    spin(300);
    assert_eq!(take_log("local"), "");
    // Forgotten here only: the rows stay until the new answer
    put("local", "docker.ps", Some(""));
    forget(Some(""));
    assert_eq!(rebuild(true), ROWS);
    settle(500);
    assert!(take_log("local").starts_with("docker ps"));
    assert_eq!(take_log("remote"), "");
    assert!(rebuild(true).starts_with(" local_machine host +{ containers Docker [0] +{ container_hint No containers } }"));
    // An error
    put("remote", "docker.ps", Some("\nCannot connect to the Docker daemon\n"));
    put("remote", "docker.ps.status", Some("1"));
    forget(Some("rem_r"));
    rebuild(true);
    settle(500);
    assert!(rebuild(true).contains(
        " remote r +{ containers Docker +{ container_hint Docker does not answer: Cannot connect to the Docker daemon } }"
    ));
    // Uninstalled: the rows go (redrawn: they were shown)
    install("local", "docker", false);
    forget(None);
    rebuild(true);
    calls_clear();
    settle(500);
    assert_eq!(calls(), "[files][files]");
    assert!(rebuild(true).starts_with(" local_machine host remote r"));
    // Not connected: nothing
    set_connected(false);
    assert_eq!(rebuild(true), " local_machine host remote r");
    // SAFETY: NULL allowed
    unsafe { machine_containers_append(null_mut(), app(), null_mut(), 1) };
}

fn disconnected_meanwhile() {
    if no_display() {
        return;
    }
    setup();
    let before = rebuild(false); // the rows of the last answers
    assert!(!toggled(find_row("remote", Some("rem_r"), 0), true));
    set_connected(false);
    settle(600);
    assert_eq!(calls(), "");
    set_connected(true);
    assert_eq!(rebuild(false), before); // the answer dropped
    // Asked again when expanded: listed then
    assert!(!toggled(find_row(LOCAL_MACHINE_ROW, None, 0), true));
    assert!(!toggled(find_row("remote", Some("rem_r"), 0), true));
    // SAFETY: the app
    unsafe { (*app()).sidebar_view = SIDEBAR_VIEW_FILES }; // not shown: no redraw
    settle(600);
    assert_eq!(calls(), "");
    assert_eq!(rebuild(true), ROWS);
}

/// A listing asked twice while it runs: run once
fn listed_once() {
    if no_display() {
        return;
    }
    setup();
    rebuild(false);
    let local = find_row(LOCAL_MACHINE_ROW, None, 0);
    assert!(!toggled(local, true));
    assert!(!toggled(local, true));
    // SAFETY: the app, a live row
    unsafe { machine_containers_append(local, app(), null_mut(), 1) };
    settle(600);
    assert_eq!(take_log("local"), ps_line());
    assert_eq!(calls(), "[files]");
}

fn select(row: Row) -> bool {
    // SAFETY: the tree, a live row
    unsafe { explorer_tree_select(tree(), row) != 0 }
}

fn owns_selected() -> bool {
    // SAFETY: the app
    unsafe { machine_containers_owns_selected(app()) != 0 }
}

fn selected_machine_row() -> Row {
    // SAFETY: the app
    unsafe { machine_containers_selected_machine_row(app()) }
}

fn is_expanded(row: Row) -> bool {
    // SAFETY: the tree, a live row
    unsafe { explorer_tree_is_expanded(tree(), row) != 0 }
}

fn call(f: unsafe extern "C" fn(*mut AppData)) {
    // SAFETY: the app
    unsafe { f(app()) };
}

fn action(a: c_int) {
    // SAFETY: the app
    unsafe { machine_containers_action_selected(app(), a) };
}

fn notice() -> Option<String> {
    // SAFETY: the app; the notice kept by app_events
    unsafe { borrowed(app_notice_get(app(), null_mut(), null_mut())).map(str::to_string) }
}

/// The hint row of a Docker row without containers: its keys do nothing
fn hint_keys() {
    if no_display() {
        return;
    }
    setup();
    put("local", "docker.ps", Some(""));
    rebuild(true);
    settle(600);
    assert!(rebuild(true).starts_with(" local_machine host +{ containers Docker [0] +{ container_hint No containers } }"));
    let group = find_row(CONTAINERS_ROW, Some("docker"), 0);
    assert!(select(find_row("container_hint", Some("docker"), 0)));
    assert!(owns_selected());
    assert!(selected_machine_row() == find_row(LOCAL_MACHINE_ROW, None, 0));
    // SAFETY: the app; NULL outputs allowed
    assert!(unsafe { machine_containers_selected(app(), null_mut(), null_mut()) }.is_null());
    calls_clear();
    call(machine_containers_toggle_selected);
    assert!(is_expanded(group));
    call(machine_containers_activate_selected);
    assert!(is_expanded(group));
    spin(200);
    assert_eq!(calls(), "");
    take_log("local");
}

fn expanded() {
    if no_display() {
        return;
    }
    setup();
    rebuild(true);
    settle(600);
    rebuild(true);
    // The local Docker row collapsed: kept, the remote one not
    assert!(toggled(find_row(CONTAINERS_ROW, Some("docker"), 0), false));
    let text = rebuild(true);
    assert!(text.starts_with(" local_machine host +{ containers Docker [2] -{"));
    assert!(text.contains(" remote r +{ containers Docker [2] +{"));
    assert!(toggled(find_row(CONTAINERS_ROW, Some("docker"), 0), true));
    assert_eq!(rebuild(true), ROWS);
    // Everything collapsed, then expanded
    machine_containers_set_expanded(0);
    assert!(!rebuild(true).contains("+{ containers Docker [2] +{"));
    machine_containers_set_expanded(1);
    assert_eq!(rebuild(true), ROWS);
    // A machine collapsed: its rows not expanded
    assert!(!rebuild(false).contains("+{"));
    // Other rows
    assert!(!toggled(find_row("remote", Some("rem_r"), 0), false));
    assert!(!toggled(null_mut(), true));
    // SAFETY: NULL allowed
    unsafe { machine_containers_restore_expanded(null_mut(), root()) };
}

fn selection_and_keys() {
    if no_display() {
        return;
    }
    setup();
    rebuild(true);
    settle(600);
    rebuild(true);
    calls_clear();
    take_log("local");
    take_log("remote");
    // Nothing of ours
    // SAFETY: the tree
    unsafe { explorer_tree_unselect_all(tree()) };
    assert!(!owns_selected());
    // SAFETY: the app; NULL outputs allowed
    assert!(unsafe { machine_containers_selected(app(), null_mut(), null_mut()) }.is_null());
    assert!(selected_machine_row().is_null());
    // SAFETY: NULL allowed
    assert!(unsafe { machine_containers_owns_selected(null_mut()) } == 0);
    // The local Docker row: Enter and c expand / collapse it
    let group = find_row(CONTAINERS_ROW, Some("docker"), 0);
    assert!(select(group));
    assert!(owns_selected());
    assert!(selected_machine_row() == find_row(LOCAL_MACHINE_ROW, None, 0));
    // SAFETY: the app; NULL outputs allowed
    assert!(unsafe { machine_containers_selected(app(), null_mut(), null_mut()) }.is_null());
    call(machine_containers_activate_selected);
    assert!(!is_expanded(group));
    call(machine_containers_toggle_selected);
    assert!(is_expanded(group));
    // The local running container: a terminal in it
    assert!(select(find_row("container", Some("a1"), 0)));
    let mut engine: *const c_char = null();
    let unset = cstr("unset");
    let mut machine: *mut c_char = unset.as_ptr() as *mut c_char;
    // SAFETY: the app, writable outputs; the container borrowed
    unsafe {
        let c = machine_containers_selected(app(), &mut engine, &mut machine);
        assert_eq!(borrowed((*c).name), Some("web"));
        assert_eq!(borrowed(engine), Some("Docker"));
        assert!(machine.is_null());
    }
    call(machine_containers_activate_selected);
    call(machine_containers_terminal_selected);
    assert_eq!(calls(), "");
    #[cfg(have_vte)]
    {
        // (the fake docker of the terminals: run, then closed)
        settle(100);
        assert_eq!(
            take_log("local"),
            "docker exec -it a1 sh -c command -v bash >/dev/null 2>&1 && exec bash || exec sh\n\
             docker exec -it a1 sh -c command -v bash >/dev/null 2>&1 && exec bash || exec sh\n"
        );
    }
    // c: stopped, its notice, listed again
    calls_clear();
    call(machine_containers_toggle_selected);
    assert_eq!(notice().as_deref(), Some("Stopping web…"));
    settle(600);
    assert_eq!(notice().as_deref(), Some("web stopped"));
    assert_eq!(take_log("local"), format!("docker stop a1\n{}", ps_line()));
    // Restarted; a failure as notice
    rebuild(true);
    assert!(select(find_row("container", Some("a1"), 0)));
    action(CONTAINER_RESTART);
    settle(600);
    assert_eq!(notice().as_deref(), Some("web restarted"));
    put("local", "docker.act", Some("Error response from daemon: No such container: a1\n"));
    put("local", "docker.act.status", Some("1"));
    rebuild(true);
    assert!(select(find_row("container", Some("a1"), 0)));
    action(CONTAINER_START);
    assert_eq!(notice().as_deref(), Some("Starting web…"));
    settle(600);
    assert_eq!(notice().as_deref(), Some("web: Error response from daemon: No such container: a1"));
    // A stopped container: no terminal; c starts it
    rebuild(true);
    assert!(select(find_row("container", Some("b2"), 0)));
    calls_clear();
    call(machine_containers_terminal_selected);
    assert_eq!(calls(), "");
    assert_eq!(notice().as_deref(), Some("db is stopped: start it first (c)"));
    put("local", "docker.act.status", None);
    call(machine_containers_toggle_selected);
    settle(600);
    assert_eq!(notice().as_deref(), Some("db started"));
    // The remote container: its machine's name, a terminal through ssh
    rebuild(true);
    take_log("remote");
    assert!(select(find_row("container", Some("a1"), 1)));
    machine = null_mut();
    // SAFETY: the app, writable outputs; the container borrowed, the name handed over
    unsafe {
        let c = machine_containers_selected(app(), null_mut(), &mut machine);
        assert_eq!(borrowed((*c).name), Some("web"));
        assert_eq!(owned(machine).as_deref(), Some("Server"));
    }
    assert!(selected_machine_row() == find_row("remote", Some("rem_r"), 0));
    calls_clear();
    call(machine_containers_terminal_selected);
    #[cfg(have_vte)]
    {
        // (the terminal's ssh is the fake one, run there: the remote fake docker)
        settle(100);
        assert_eq!(take_log("remote"), "docker exec -it a1 sh -c command -v bash >/dev/null 2>&1 && exec bash || exec sh\n");
    }
    // Its action runs there
    action(CONTAINER_STOP);
    settle(800);
    assert!(take_log("remote").starts_with("docker stop a1\n"));
    assert_eq!(notice().as_deref(), Some("web stopped"));
    // Disconnected: nothing
    set_connected(false);
    calls_clear();
    // SAFETY: the app
    unsafe { app_notice(app(), null(), 0) };
    call(machine_containers_terminal_selected);
    action(CONTAINER_START);
    assert_eq!(calls(), "");
    assert_eq!(notice(), None);
    set_connected(true);
    spin(300);
}
