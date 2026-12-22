//! Unit tests of machine_disks (rust/lookin/src/explorer/machine_disks.rs):
//! the rows below a machine (not connected, Loading…, the disks with their
//! badges, an error), the listing (on the first expansion, once, again
//! after forget, dropped when the machine disconnects meanwhile, the view
//! redrawn when it is shown), the expanded state kept and restored (in a
//! remote folder too), set_expanded, the selection queries, find, and the
//! keys (a hint row left to the caller, the Disks row toggled, a disk
//! opened in the explorer or a terminal, the workspace made the machine's,
//! no private folder). The machines' folders are mounted with vfs_mount():
//! this test program is the ssh they run (through a small script that adds
//! the suite's -p; it answers with the output written for the host) and
//! serves SFTP (support/sftp_test_server.rs). The explorer's
//! reload_directory() is real, the file shown it forgets (preview_state)
//! logged with the folder shown; the disk's own mount
//! (remote_session_files_open()) is seen by vfs_is_remote(); the terminals
//! are real (support/terminal_spy.rs), their ssh this test logging the
//! command. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{borrowed, cstr, iterate, owned, setenv, terminal_spy, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_subscribe, app_notice, app_notice_get, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use lookin::core::app_types::AppData;
use lookin::core::disk_volumes::disk_volume_glyph;
use lookin::core::remote_disks::Disk;
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program};
use lookin::core::vfs::{vfs_is_remote, vfs_mount, vfs_shutdown};
use lookin::explorer::explorer_row::*;
use lookin::explorer::explorer_tree::*;
use lookin::explorer::file_list_nav::cancel_listing_scans;
use lookin::explorer::machine_disks::*;
use lookin::explorer::remote_store::{MachineRef, RemoteMachine};
use lookin::preview::preview_state::{preview_state_path, preview_state_set_file};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, CStr};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "machine_disks",
    display: true,
    cases: &[
        ("rows", rows),
        ("disconnected_meanwhile", disconnected_meanwhile),
        ("expanded", expanded),
        ("selection_and_keys", selection_and_keys),
    ],
    init: Some(init),
    fini: Some(fini),
};

const PREFIX: &str = "mdtest-";
// Row types (explorer/machine_disks.rs)
const MACHINE_DISKS_ROW: &str = "remote_disks";
const MACHINE_HINT_ROW: &str = "remote_hint";
// SidebarView (core/app_types.rs)
use lookin::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};

/// The rest of the right pane, not there. reload_directory() forgets the
/// file shown (the real preview_state): a marker file is put in the
/// preview, and the next event logs its loss with the folder shown then
const MARK: &CStr = c"/mdtest-mark";

type Row = *mut ExplorerRow;

struct Dirs {
    runtime: String,
    fake_dir: String,
    /// The machines' folder: a folder of the test (SFTP serves it)
    remote_root: String,
}

static DIRS: OnceLock<Dirs> = OnceLock::new();

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<Tree> = const { Cell::new(null_mut()) };
    static MA: RefCell<Option<MachineRef>> = const { RefCell::new(None) };
    static MB: RefCell<Option<MachineRef>> = const { RefCell::new(None) };
    static MOFF: RefCell<Option<MachineRef>> = const { RefCell::new(None) };
}

fn dirs() -> &'static Dirs {
    DIRS.get().unwrap()
}

/// remote_root then rest
#[allow(non_snake_case)]
fn U(rest: &str) -> String {
    format!("{}{}", dirs().remote_root, rest)
}

fn app() -> *mut AppData {
    APP.get()
}

fn tree() -> Tree {
    TREE.get()
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a live C string
    unsafe { borrowed(p) }
}

/// The fake ssh: logs the host, a terminal's command ("-t" in its
/// arguments), serves SFTP or prints the output written for the host
fn fake_ssh(args: &[String]) -> ! {
    let host = args[1..].iter().find_map(|a| a.find(PREFIX).map(|i| &a[i..])).unwrap_or("");
    let dir = std::env::var("FAKE_DIR").unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(format!("{dir}/ssh.log")) {
        let _ = write!(f, "[{host}]");
    }
    let n = args.len();
    if args[1..n - 1].iter().any(|a| a == "-t") {
        // a terminal: its command
        let t = format!("{dir}/term.log.new");
        let _ = std::fs::write(&t, &args[n - 1]);
        let _ = std::fs::rename(&t, format!("{dir}/term.log"));
        std::process::exit(0);
    }
    if n >= 4 && args[n - 1] == "sftp" && args[n - 3] == "-s" {
        server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
        std::process::exit(0);
    }
    if let Ok(text) = std::fs::read(format!("{dir}/{host}.out")) {
        let _ = std::io::stdout().write_all(&text);
    }
    std::process::exit(0);
}

fn init() {
    let args: Vec<String> = std::env::args().collect();
    if args[1..].iter().any(|a| a.contains(PREFIX)) {
        fake_ssh(&args);
    }
    setenv("LANGUAGE", "C");
    setenv("LOOKINFILES_SSH_LIBSSH", "0");
    let runtime = tmp_dir("machine-disks-XXXXXX").to_str().unwrap().to_string();
    setenv("XDG_RUNTIME_DIR", &runtime); // the sockets' and private folders
    let fake_dir = format!("{runtime}/fake");
    let remote_root = format!("{runtime}/u");
    std::fs::create_dir_all(format!("{remote_root}/data")).unwrap(); // the disk's folder
    std::fs::create_dir_all(&fake_dir).unwrap();
    setenv("FAKE_DIR", &fake_dir);
    // ssh is this test (its init then answers), for this suite
    let program = format!("{runtime}/ssh-as-test");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /machine_disks \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(&program);
        ssh_session_set_program(Some(p.to_bytes()));
    let _ = DIRS.set(Dirs { runtime, fake_dir, remote_root });
}

fn fini() {
    // SAFETY: no mount used after this
    vfs_shutdown();
    if let Some(d) = DIRS.get() {
        let _ = std::process::Command::new("rm").args(["-rf", &d.runtime]).status();
    }
}

fn note_reload(app: *mut AppData) {
    // SAFETY: the suite's app
    unsafe {
        if preview_state_path(app).is_null() {
            calls_push(&format!("[reload {}]", crate::support::text(&(*app).base_dir).as_deref().unwrap_or("(null)")));
            preview_state_set_file(app, MARK.as_ptr(), c"mark".as_ptr());
        }
    }
}

/// What the terminal opened last ran there (fake_ssh() logs a terminal's
/// remote command), waited for up to 10 s
#[cfg(have_vte)]
fn took_terminal() -> Option<String> {
    let p = format!("{}/term.log", dirs().fake_dir);
    let end = Instant::now() + Duration::from_secs(10);
    let mut text = std::fs::read_to_string(&p).ok();
    while text.is_none() && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
        text = std::fs::read_to_string(&p).ok();
    }
    let _ = std::fs::remove_file(&p);
    text
}

unsafe extern "C" fn on_chrome(app: *mut AppData) {
    note_reload(app);
    calls_push("[chrome]");
}

unsafe extern "C" fn on_files(app: *mut AppData) {
    note_reload(app);
    calls_push("[files]");
}

/// findmnt's answer: the root disk, a disk in the machine's folder, /proc
fn findmnt() -> String {
    format!(
        "TARGET=\"/\" SOURCE=\"/dev/sda2\" FSTYPE=\"ext4\" SIZE=\"500000000000\" AVAIL=\"120000000000\"\n\
         TARGET=\"{}/data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"xfs\" SIZE=\"0\" AVAIL=\"0\"\n\
         TARGET=\"/proc\" SOURCE=\"proc\" FSTYPE=\"proc\" SIZE=\"\" AVAIL=\"\"\n",
        dirs().remote_root
    )
}

fn answer(host: &str, text: &str) {
    std::fs::write(format!("{}/{host}.out", dirs().fake_dir), text).unwrap();
}

/// The hosts ssh was run for since the last call
fn take_log() -> String {
    let p = format!("{}/ssh.log", dirs().fake_dir);
    let text = std::fs::read_to_string(&p).unwrap_or_default();
    let _ = std::fs::remove_file(&p);
    text
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The listings run in the background: up to 10 s for cond (no fixed wait,
/// the machine may be loaded)
fn wait_until(cond: fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond() && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    spin(20);
}

fn files_redrawn() -> bool {
    calls().contains("[files]")
}

fn find(id: Option<&str>, target: Option<&str>) -> Option<Disk> {
    machine_disks_find(id?.as_bytes(), target?.as_bytes())
}

fn a_listed() -> bool {
    find(Some("rem_a"), Some("/")).is_some()
}

fn b_listed() -> bool {
    find(Some("rem_b"), Some("/")).is_some()
}

fn both_listed() -> bool {
    a_listed() && b_listed()
}

fn nas_listed() -> bool {
    find(Some("rem_a"), Some("/mnt/nas")).is_some()
}

fn add_machine(id: &str, host: &str, mount: &str, connected: bool) -> MachineRef {
    let mut m = RemoteMachine::new();
    m.set_id(Some(id.as_bytes()));
    m.set_name(Some(id.as_bytes()));
    m.set_host(Some(host.as_bytes()));
    m.set_remote_path(Some(dirs().remote_root.as_bytes()));
    m.set_mount_point(Some(mount.as_bytes()));
    m.is_connected = connected;
    if connected {
        let t = m.target();
        // SAFETY: the machine's target (its strings alive); a new string back
        let sock = unsafe { owned(ssh_session_control_path(&t)) }.expect("control path");
        std::fs::write(&sock, "").unwrap(); // the master is "up"
        let (mc, root) = (cstr(mount), cstr(&dirs().remote_root));
        // SAFETY: C strings, the target copied by vfs_mount()
        unsafe { vfs_mount(mc.as_ptr(), &t, root.as_ptr()) };
    }
    lookin::explorer::remote_store::add_machine(app(), m)
}

fn set_connected(rm: &MachineRef, yes: bool) {
    rm.borrow_mut().is_connected = yes;
}

fn ma() -> MachineRef {
    MA.with_borrow(|m| m.clone()).expect("machine a")
}

fn mb() -> MachineRef {
    MB.with_borrow(|m| m.clone()).expect("machine b")
}

fn moff() -> MachineRef {
    MOFF.with_borrow(|m| m.clone()).expect("machine off")
}

fn setup() {
    if app().is_null() {
        let app = crate::support::app::app_new();
        APP.set(app);
        // SAFETY: GTK started; the suite's app, handlers of the events'
        // signature
        unsafe {
            app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
            app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
            terminal_spy::setup(app);
        }
        MA.set(Some(add_machine("rem_a", &format!("{PREFIX}a"), "/virtual/a", true)));
        MB.set(Some(add_machine("rem_b", &format!("{PREFIX}b"), "/virtual/b", true)));
        MOFF.set(Some(add_machine("rem_off", &format!("{PREFIX}off"), "/virtual/off", false)));
        // SAFETY: as above
        unsafe {
            let tree = explorer_tree_new();
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_scrolled_window_set_child(scroll.cast(), explorer_tree_get_widget(tree).cast());
            let win = g::gtk_window_new();
            g::gtk_window_set_child(win.cast(), scroll);
            g::gtk_window_present(win.cast());
            (*app).tree.set_ptr(tree.cast());
            TREE.set(tree);
            (*app).text_view.set_ptr(gobject::g_object_ref_sink(g::gtk_text_view_new().cast()).cast());
            (*app).buffer.set_ptr(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()));
            (*app).expanded_paths =
                gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
        }
    }
    answer(&format!("{PREFIX}a"), &findmnt());
    answer(&format!("{PREFIX}b"), &findmnt());
    set_connected(&ma(), true);
    set_connected(&mb(), true);
    let app = app();
    // SAFETY: the suite's app and tree
    unsafe {
        machine_disks_set_expanded(app, false);
        machine_disks_forget(None);
        spin(300); // no listing left running
        explorer_row_remove_children(explorer_tree_get_root(tree()));
        (*app).sidebar_view.set(SIDEBAR_VIEW_REMOTE);
        (*app).num_workspaces.set(1);
        (*app).current_ws.set(0);
        (*app).current_remote_id.clear();
        (*app).current_remote_id.clear();
        (*app).workspaces[0].remote_id.clear();
        (*app).workspaces[0].remote_id.clear();
        app_notice(app, std::ptr::null(), 0);
        preview_state_set_file(app, MARK.as_ptr(), c"mark".as_ptr());
    }
    calls_clear();
    take_log();
}

/// The rows of the view: "type name [badge] {" children "}"
fn rows_text(out: &mut String, row: Row) {
    // SAFETY: live rows of the suite's tree
    unsafe {
        for i in 0..explorer_row_n_children(row) {
            let c = explorer_row_child(row, i);
            out.push_str(&format!(" {} {}", s((*c).type_).unwrap_or(""), s((*c).name).unwrap_or("")));
            if !(*c).badge.is_null() && *(*c).badge != 0 {
                let mut plain: *mut c_char = null_mut();
                gtk4::pango::ffi::pango_parse_markup((*c).badge, -1, 0, null_mut(), &mut plain, null_mut(), null_mut());
                let text = owned(plain).unwrap_or_default();
                out.push_str(&format!(" [{}]", text.replace(&dirs().remote_root, "<u>")));
            }
            if explorer_row_n_children(c) > 0 {
                out.push_str(&format!(" {}{{", if explorer_tree_is_expanded(tree(), c) != 0 { "+" } else { "-" }));
                rows_text(out, c);
                out.push_str(" }");
            }
        }
    }
}

fn container(parent: Row, ty: &str, name: &str, path: &str) -> Row {
    let (t, n, p) = (cstr(ty), cstr(name), cstr(path));
    // SAFETY: a live row, C strings
    unsafe { explorer_row_append_container(parent, t.as_ptr(), n.as_ptr(), n.as_ptr(), p.as_ptr()) }
}

/// The Machines view made again: machines a and off at the top, b in a
/// folder (expanded or not)
fn rebuild(folder_open: bool) -> String {
    let app = app();
    // SAFETY: the suite's app and tree
    unsafe {
        let root = explorer_tree_get_root(tree());
        explorer_row_remove_children(root);
        let a = container(root, "remote", "a", "rem_a");
        machine_disks_append(&RowObj::from_raw(a).unwrap(), app, &ma().borrow().clone());
        let off = container(root, "remote", "off", "rem_off");
        machine_disks_append(&RowObj::from_raw(off).unwrap(), app, &moff().borrow().clone());
        let folder = container(root, "remote_folder", "F", "rfold_1");
        let b = container(folder, "remote", "b", "rem_b");
        machine_disks_append(&RowObj::from_raw(b).unwrap(), app, &mb().borrow().clone());
        if folder_open {
            explorer_tree_set_expanded(tree(), folder, 1);
        }
        machine_disks_restore_expanded(app, &RowObj::from_raw(root).unwrap());
        let mut out = String::new();
        rows_text(&mut out, root);
        out
    }
}

fn find_row(ty: &str, path: Option<&str>) -> Row {
    let t = cstr(ty);
    // SAFETY: live rows of the suite's tree
    unsafe {
        let mut stack = vec![explorer_tree_get_root(tree())];
        let mut found: Row = null_mut();
        while let Some(r) = stack.pop() {
            if !found.is_null() {
                break;
            }
            for i in 0..explorer_row_n_children(r) {
                let c = explorer_row_child(r, i);
                if explorer_row_is(c, t.as_ptr()) != 0 && path.is_none_or(|p| s((*c).path) == Some(p)) {
                    found = c;
                }
                stack.push(c);
            }
        }
        assert!(!found.is_null());
        found
    }
}

/// The disk row at target of the machine id
fn find_disk(id: &str, target: &str) -> Row {
    let group = find_row(MACHINE_DISKS_ROW, Some(id));
    // SAFETY: live rows
    unsafe {
        for i in 0..explorer_row_n_children(group) {
            let c = explorer_row_child(group, i);
            if s((*c).path) == Some(target) {
                return c;
            }
        }
    }
    unreachable!("no disk {target} of {id}");
}

fn toggled(row: Row, expanded: bool) -> bool {
    // SAFETY: the suite's app, NULL or a live row
    unsafe { RowObj::from_raw(row) }.is_some_and(|r| machine_disks_row_toggled(app(), &r, expanded))
}

fn is_expanded(id: Option<&str>) -> bool {
    id.is_some_and(|id| machine_disks_is_expanded(id.as_bytes()))
}

fn any_expanded() -> bool {
    machine_disks_any_expanded()
}

fn glyph(row: Row) -> Option<&'static str> {
    // SAFETY: a live row
    s(unsafe { (*row).glyph })
}

fn rows() {
    if no_display() {
        return;
    }
    setup();
    let pa = format!("[{PREFIX}a]");
    // Collapsed: nothing listed yet
    assert_eq!(
        rebuild(true),
        " remote a -{ remote_disks Disks -{ remote_hint Loading… } } \
         remote off -{ remote_hint Not connected — Enter to connect } \
         remote_folder F +{ remote b -{ remote_disks Disks -{ remote_hint Loading… } } }"
    );
    assert_eq!(take_log(), "");
    // Expanded: listed once, the view redrawn
    assert!(toggled(find_row("remote", Some("rem_a")), true));
    assert!(toggled(find_row("remote", Some("rem_a")), true)); // already running
    assert!(any_expanded()); // one machine
    wait_until(files_redrawn);
    assert_eq!(take_log(), pa);
    assert_eq!(calls(), "[files]");
    assert_eq!(
        rebuild(true),
        " remote a +{ remote_disks Disks [2] +{ remote_disk File System [/, 120.0\u{a0}GB free] \
         remote_disk data [<u>/data] } } \
         remote off -{ remote_hint Not connected — Enter to connect } \
         remote_folder F +{ remote b -{ remote_disks Disks -{ remote_hint Loading… } } }"
    );
    // Their glyphs: of their kind
    for i in 0..2 {
        let target = if i == 0 { "/".to_string() } else { U("/data") };
        let d = find(Some("rem_a"), Some(&target));
        let d = d.expect("disk");
        assert_eq!(glyph(find_disk("rem_a", &target)), s(disk_volume_glyph(d.kind).as_ptr()));
    }
    // Found by their whole folder only
    assert!(find(Some("rem_a"), Some(&U(""))).is_none());
    assert!(find(Some("rem_a"), Some(&U("/data/x"))).is_none());
    assert!(find(Some("rem_a"), None).is_none());
    assert!(find(None, Some("/")).is_none());
    spin(200);
    assert_eq!(take_log(), ""); // kept
    // find
    let d = find(Some("rem_a"), Some(&U("/data")));
    assert_eq!(&d.expect("disk").source, b"/dev/sdb1");
    assert!(find(Some("rem_a"), Some("/proc")).is_none());
    assert!(find(Some("rem_b"), Some("/")).is_none());
    assert!(find(None, Some("/")).is_none());
    assert!(find(Some("rem_a"), None).is_none());
    // Forgotten: listed again at the next redraw
    machine_disks_forget(Some(b"rem_a"));
    assert!(find(Some("rem_a"), Some("/")).is_none());
    answer(&format!("{PREFIX}a"), "garbage\n");
    calls_clear();
    let text = rebuild(true);
    assert!(text.starts_with(" remote a +{ remote_disks Disks +{ remote_hint Loading… } }"), "{text}");
    wait_until(files_redrawn);
    assert_eq!(calls(), "[files]");
    let text = rebuild(true);
    assert!(
        text.starts_with(
            " remote a +{ remote_disks Disks +{ remote_hint Could not list the disks: neither findmnt nor df answered on the machine } }"
        ),
        "{text}"
    );
    // The error kept too, until forget(NULL)
    spin(200);
    assert_eq!(take_log(), pa);
    rebuild(true);
    spin(200);
    assert_eq!(take_log(), "");
    machine_disks_forget(None);
    answer(&format!("{PREFIX}a"), &findmnt());
    rebuild(true);
    wait_until(a_listed);
    assert_eq!(take_log(), pa);
    assert!(find(Some("rem_a"), Some("/")).is_some());
    // A network disk: its own glyph
    machine_disks_forget(Some(b"rem_a"));
    answer(&format!("{PREFIX}a"), "TARGET=\"/mnt/nas\" SOURCE=\"nas:/export\" FSTYPE=\"nfs4\" SIZE=\"\" AVAIL=\"\"\n");
    rebuild(true);
    wait_until(nas_listed);
    rebuild(true);
    take_log();
    let d = find(Some("rem_a"), Some("/mnt/nas"));
    let kind = d.expect("disk").kind;
    assert_ne!(kind, 0);
    assert_eq!(glyph(find_disk("rem_a", "/mnt/nas")), s(disk_volume_glyph(kind).as_ptr()));
}

fn disconnected_meanwhile() {
    if no_display() {
        return;
    }
    setup();
    rebuild(true);
    toggled(find_row("remote", Some("rem_b")), true);
    set_connected(&mb(), false); // before the answer
    spin(400);
    assert_eq!(calls(), "");
    assert!(find(Some("rem_b"), Some("/")).is_none());
    // Not shown: no redraw
    set_connected(&mb(), true);
    // SAFETY: the suite's app
    unsafe { (*app()).sidebar_view.set(SIDEBAR_VIEW_FILES) };
    rebuild(true);
    wait_until(b_listed);
    assert_eq!(calls(), "");
    assert!(find(Some("rem_b"), Some("/")).is_some());
    // Not connected or without a mount point: never listed
    toggled(find_row("remote", Some("rem_off")), true);
    spin(300);
    // Connected without a folder: never listed
    let mut m = RemoteMachine::new();
    m.set_id(Some(b"rem_nomp"));
    m.set_host(Some(format!("{PREFIX}nomp").as_bytes()));
    m.is_connected = true;
    let nomp = lookin::explorer::remote_store::add_machine(app(), m);
    // SAFETY: the suite's tree
    let row = container(unsafe { explorer_tree_get_root(tree()) }, "remote", "n", "rem_nomp");
    toggled(row, true);
    // SAFETY: a live row
    unsafe { machine_disks_append(&RowObj::from_raw(row).unwrap(), app(), &nomp.borrow().clone()) };
    spin(300);
    set_connected(&nomp, false); // left out of the next tests
    toggled(row, false);
    assert_eq!(take_log(), format!("[{PREFIX}b][{PREFIX}b]")); // b twice: its first answer dropped
}

fn expanded() {
    if no_display() {
        return;
    }
    setup();
    assert!(!any_expanded());
    rebuild(false);
    toggled(find_row("remote", Some("rem_a")), true);
    toggled(find_row("remote", Some("rem_b")), true);
    assert!(any_expanded());
    assert!(is_expanded(Some("rem_a")));
    assert!(!is_expanded(Some("rem_off")));
    assert!(!is_expanded(None));
    wait_until(both_listed);
    // b in a closed folder: not expanded there
    let text = rebuild(false);
    assert!(text.contains(" remote a +{ remote_disks Disks [2] +{"), "{text}");
    assert!(text.contains(" remote_folder F -{ remote b -{ remote_disks Disks [2] -{"), "{text}");
    let text = rebuild(true);
    assert!(text.contains(" remote_folder F +{ remote b +{ remote_disks Disks [2] +{"), "{text}");
    // The Disks row collapsed, then expanded again
    assert!(toggled(find_row(MACHINE_DISKS_ROW, Some("rem_a")), false));
    let text = rebuild(true);
    assert!(text.starts_with(" remote a +{ remote_disks Disks [2] -{"), "{text}");
    toggled(find_row(MACHINE_DISKS_ROW, Some("rem_a")), true);
    let text = rebuild(true);
    assert!(text.starts_with(" remote a +{ remote_disks Disks [2] +{"), "{text}");
    // The machine collapsed
    toggled(find_row("remote", Some("rem_a")), false);
    assert!(!is_expanded(Some("rem_a")));
    let text = rebuild(true);
    assert!(text.starts_with(" remote a -{"), "{text}");
    // Other rows
    assert!(!toggled(find_row("remote_folder", None), true));
    assert!(!toggled(null_mut(), true));
    // Everything: the connected machines, their Disks rows reset
    toggled(find_row(MACHINE_DISKS_ROW, Some("rem_b")), false);
    machine_disks_set_expanded(app(), true);
    assert!(is_expanded(Some("rem_a")));
    assert!(is_expanded(Some("rem_b")));
    assert!(!is_expanded(Some("rem_off")));
    let text = rebuild(true);
    assert!(text.contains(" remote b +{ remote_disks Disks [2] +{"), "{text}");
    machine_disks_set_expanded(app(), false);
    assert!(!any_expanded());
    // restore_expanded with nothing to do
    // SAFETY: the suite's tree
    let root = unsafe { RowObj::from_raw(explorer_tree_get_root(tree())) }.unwrap();
    machine_disks_restore_expanded(null_mut(), &root);
}

fn select(row: Row) -> bool {
    // SAFETY: the suite's tree, a live row
    unsafe { explorer_tree_select(tree(), row) != 0 }
}

fn owns(app: *mut AppData) -> bool {
    machine_disks_owns_selected(app)
}

fn selected_machine() -> Option<String> {
    machine_disks_selected_machine(app()).map(|m| String::from_utf8(m).unwrap())
}

fn activate() -> bool {
    machine_disks_activate_selected(app())
}

fn selection_and_keys() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    machine_disks_set_expanded(app, true);
    wait_until(both_listed);
    rebuild(true);
    calls_clear();
    // Nothing selected
    // SAFETY: the suite's tree
    unsafe { explorer_tree_unselect_all(tree()) };
    assert!(!owns(app));
    assert_eq!(selected_machine(), None);
    assert!(!owns(null_mut()));
    assert!(activate());
    // A machine row: not ours
    assert!(select(find_row("remote", Some("rem_a"))));
    assert!(!owns(app));
    assert_eq!(selected_machine(), None);
    // The hint of a machine not connected: left to the caller
    let _ = select(find_row(MACHINE_HINT_ROW, Some("rem_off")));
    // The Disks row: toggled by Enter
    let disks = find_row(MACHINE_DISKS_ROW, Some("rem_a"));
    assert!(select(disks));
    assert!(owns(app));
    assert_eq!(selected_machine().as_deref(), Some("rem_a"));
    // SAFETY: the suite's tree, a live row
    unsafe {
        assert!(explorer_tree_is_expanded(tree(), disks) != 0);
        assert!(activate());
        assert!(explorer_tree_is_expanded(tree(), disks) == 0);
        explorer_tree_set_expanded(tree(), disks, 1);
    }
    // A disk inside the machine's folder: below its mount
    assert!(select(find_disk("rem_a", &U("/data"))));
    assert!(owns(app));
    assert_eq!(selected_machine().as_deref(), Some("rem_a"));
    assert!(activate());
    // SAFETY: the suite's app
    unsafe { cancel_listing_scans(app) };
    assert_eq!(calls(), "[chrome][reload /virtual/a/data][chrome]");
    // SAFETY: the suite's app
    unsafe {
        assert_eq!(crate::support::text(&(*app).base_dir).as_deref(), Some("/virtual/a/data"));
        assert_eq!(crate::support::text(&(*app).current_remote_id).as_deref(), Some("rem_a"));
        assert_eq!(crate::support::text(&(*app).workspaces[0].remote_id).as_deref(), Some("rem_a"));
        assert_eq!((*app).sidebar_view.get(), SIDEBAR_VIEW_FILES);
    }
    // Its terminal: through the machine's ssh, in the disk's folder
    calls_clear();
    machine_disks_terminal_selected(app);
    assert!(calls().starts_with("[chrome][chrome]"), "{}", calls()); // the module's, the terminal's
    #[cfg(have_vte)]
    {
        let want = format!("cd '{}/data' 2>/dev/null; exec $SHELL -l", dirs().remote_root);
        assert_eq!(took_terminal().as_deref(), Some(want.as_str()));
    }
    // The root disk: a mount of its own
    calls_clear();
    assert!(select(find_disk("rem_a", "/")));
    // SAFETY: the suite's app
    unsafe {
        (*app).current_ws.set(5); // out of range: no workspace changed
        (*app).workspaces[0].remote_id.clear();
        (*app).workspaces[0].remote_id.clear();
    }
    assert!(activate());
    // SAFETY: the suite's app
    unsafe {
        cancel_listing_scans(app);
        // its private folder mounted (remote_session_files_open())
        assert!(vfs_is_remote((*app).base_dir.get().as_deref().unwrap_or_default()));
        assert!(!crate::support::text(&(*app).base_dir).as_deref().unwrap_or("").starts_with("/virtual/a"));
        assert!(!(*app).workspaces[0].remote_id.is_set());
        (*app).current_ws.set(0);
    }
    #[cfg(have_vte)]
    {
        // Its terminal: at the machine's root
        machine_disks_terminal_selected(app);
        assert_eq!(took_terminal().as_deref(), Some("cd '/' 2>/dev/null; exec $SHELL -l"));
    }
    // Disconnected: nothing
    calls_clear();
    set_connected(&ma(), false);
    assert!(activate());
    machine_disks_terminal_selected(app);
    assert_eq!(calls(), "");
    set_connected(&ma(), true);
    // No private folder for it (no mount point)
    let mount = ma().borrow().mount_point_bytes();
    ma().borrow_mut().set_mount_point(None);
    assert!(activate());
    assert_eq!(calls(), "");
    // SAFETY: the suite's app
    assert_eq!(s(unsafe { app_notice_get(app, null_mut(), null_mut()) }), Some("Could not create a private folder for the disk"));
    ma().borrow_mut().set_mount_point(mount.as_deref());
    // A hint row
    machine_disks_forget(Some(b"rem_b"));
    answer(&format!("{PREFIX}b"), "");
    rebuild(true);
    let hint = find_row(MACHINE_HINT_ROW, Some("rem_b"));
    assert!(select(hint));
    assert!(owns(app));
    assert_eq!(selected_machine().as_deref(), Some("rem_b"));
    assert!(!activate());
    spin(400);
}
