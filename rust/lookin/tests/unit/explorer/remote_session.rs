//! Unit tests of remote_session (rust/lookin/src/explorer/remote_session.rs):
//! connecting a machine through its master connection (ssh multiplexing),
//! refused, a password asked in a dialog (typed, wrong, cancelled), a host
//! key question (yes, no), a notice of ssh, the waiting connect asked again
//! or its machine deleted, a machine without an id, the master opened in
//! the background (its failure noticed) or for a command that found none,
//! no shared connection (the files' session is the connection), the files
//! and disks mounted, closing. This test program is the ssh it runs (and,
//! through SSH_ASKPASS, its askpass helper), through a small script that
//! adds the suite's -p: by the machine's host it opens the master (its
//! control socket made, then up until stopped), refuses, asks a password
//! ("secret" logs in), asks yes / no, sends a notice; without multiplexing
//! it serves SFTP from a folder (support/sftp_test_server.rs). libssh is
//! off (LOOKINFILES_SSH_LIBSSH=0). Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, wait_for, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_subscribe, app_notice, app_notice_get, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_paths::app_runtime_dir;
use lookin::core::app_types::AppData;
use lookin::core::ssh_askpass::{ssh_askpass_address, ssh_askpass_helper_main, ssh_askpass_is_helper};
use lookin::core::ssh_session::{ssh_session_argv, ssh_session_set_env, ssh_session_set_program};
use lookin::core::vfs::vfs_is_remote;
use lookin::explorer::remote_session::*;
use lookin::explorer::remote_store::{remote_machine_add, remote_machine_delete, remote_machine_disk_local, remote_machine_list,
                                     remote_machine_target, RemoteMachine};
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CString, OsStr};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "remote_session",
    display: true,
    cases: &[
        ("connect", connect),
        ("refused", refused),
        ("master_missing", master_missing),
        ("password", password),
        ("confirm", confirm),
        ("notice", notice),
        ("again_and_deleted", again_and_deleted),
        ("no_mux", no_mux),
    ],
    init: Some(init),
    fini: Some(fini),
};

const PREFIX: &str = "rstest-";
// APP_RESPONSE_* (widgets/dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
const APP_RESPONSE_YES: c_int = -8;
const APP_RESPONSE_NO: c_int = -9;

type W = *mut GtkWidget;

struct Dirs {
    /// This program again, for this suite (a script adding the -p)
    program: String,
    runtime: String,
    home: String,
    /// The runtime folder's "ssh" made a file: no multiplexing
    blocker: String,
}

static DIRS: OnceLock<Dirs> = OnceLock::new();

thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
    /// How the next dialog is answered: 0 OK / Yes, 1 Cancel / No, 2 dismissed
    static ANSWER: Cell<i32> = const { Cell::new(0) };
    /// Typed in a password dialog
    static PASSWORD: Cell<&'static str> = const { Cell::new("secret") };
    /// The dialogs seen: title, buttons, entry after
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
    /// 1: connect again while waiting, 2: the machine deleted
    static AGAIN: Cell<i32> = const { Cell::new(0) };
    static WAITING: Cell<*mut RemoteMachine> = const { Cell::new(null_mut()) };
    static AGAIN_RESULT: Cell<bool> = const { Cell::new(false) };
    static AGAIN_ERROR: Cell<*mut c_char> = const { Cell::new(null_mut()) };
    /// Every app_notice() since setup()
    static NOTICES: RefCell<String> = const { RefCell::new(String::new()) };
}

/// A sentinel error text (the C test's "unset")
const UNSET: &std::ffi::CStr = c"unset";

fn dirs() -> &'static Dirs {
    DIRS.get().unwrap()
}

fn app() -> *mut AppData {
    APP.get()
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a live C string
    unsafe { borrowed(p) }
}

// ---- the fake ssh ----------------------------------------------------------

fn ssh_host(args: &[String]) -> Option<&str> {
    args[1..].iter().find_map(|a| a.find(PREFIX).map(|i| &a[i..]))
}

fn log_path(home: &str) -> String {
    format!("{home}/ssh.log")
}

fn ssh_log(home: &str, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(log_path(home)) {
        let _ = writeln!(f, "{line}");
    }
}

/// The askpass program asked as ssh does: its answer, None when refused
fn ask(kind: Option<&str>, prompt: &[u8]) -> Option<Vec<u8>> {
    let askpass = std::env::var_os("SSH_ASKPASS")?;
    let mut cmd = std::process::Command::new("timeout");
    match kind {
        Some(k) => cmd.env("SSH_ASKPASS_PROMPT", k),
        None => cmd.env_remove("SSH_ASKPASS_PROMPT"),
    };
    // A question nobody answers (no window to ask in) is given up
    let out = cmd.arg("5").arg(askpass).arg(OsStr::from_bytes(prompt)).stderr(std::process::Stdio::inherit()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// args: as the C test's argv (this program, then ssh's arguments)
fn fake_ssh(args: &[String]) -> ! {
    let host = ssh_host(args).unwrap().to_string();
    let home = std::env::var("HOME").unwrap_or_default(); // the test's, for the log
    let n = args.len();
    let master = args[1..].iter().any(|a| a == "ControlMaster=yes");
    let control = args[1..].iter().find_map(|a| a.strip_prefix("ControlPath=")).map(str::to_string);
    let sftp = n >= 4 && args[n - 1] == "sftp" && args[n - 3] == "-s";
    ssh_log(&home, &format!("{} {}", if master { "master" } else if sftp { "sftp" } else { "command" }, host));
    if !master && !sftp {
        let e = std::process::Command::new("/bin/sh").arg("-c").arg(&args[n - 1]).exec();
        eprintln!("{e}");
        std::process::exit(127);
    }
    let what = &host[PREFIX.len()..];
    if what.starts_with("bad") {
        eprint!("ssh: connect to host {host} port 22: Connection refused\r\n");
        std::process::exit(255);
    }
    if what.starts_with("slow") {
        std::thread::sleep(Duration::from_millis(300));
    }
    if what.starts_with("ask") {
        let pw = ask(None, b"Password:");
        let ok = pw.as_deref() == Some(b"secret\n".as_slice());
        ssh_log(&home, if pw.is_some() { "answered" } else { "no answer" });
        if !ok {
            eprint!("Permission denied, please try again.\r\nPermission denied (publickey,password).\r\n");
            std::process::exit(255);
        }
    } else if what.starts_with("confirm") {
        let yes = ask(Some("confirm"), b"The authenticity of host can't be established.\nAre you sure you want to continue connecting (yes/no)? ");
        if yes.as_deref() != Some(b"yes\n".as_slice()) {
            eprint!("Host key verification failed.\r\n");
            std::process::exit(255);
        }
    } else if what.starts_with("notice") {
        ask(Some("none"), b"  Warning: Permanently added the host key \xff to the list of known hosts.  \n");
    }
    if sftp {
        server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
        std::process::exit(0);
    }
    if let Some(c) = &control {
        let _ = std::fs::write(c, "");
    }
    // As ssh -N: up until stopped (SIGTERM), or until the test is gone
    // SAFETY: plain libc calls
    let parent = unsafe { libc::getppid() };
    while unsafe { libc::getppid() } == parent {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(c) = &control {
        let _ = std::fs::remove_file(c);
    }
    std::process::exit(0);
}

fn init() {
    // The arguments as bytes: the askpass helper's prompt may be no UTF-8
    let all: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // Run through the script: this program, -p /remote_session, then the
    // arguments the C test's program had
    if all.len() >= 3 && all[1] == "-p" && all[2] == "/remote_session" {
        let raw: Vec<&std::ffi::OsString> = std::iter::once(&all[0]).chain(all[3..].iter()).collect();
        let args: Vec<String> = raw.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let cargs: Vec<CString> = raw.iter().map(|a| CString::new(a.as_bytes()).unwrap()).collect();
        let mut argv: Vec<*mut c_char> = cargs.iter().map(|c| c.as_ptr().cast_mut()).collect();
        argv.push(null_mut());
        // SAFETY: argc C strings and a NULL
        unsafe {
            if ssh_askpass_is_helper(args.len() as c_int, argv.as_mut_ptr()) != 0 {
                std::process::exit(ssh_askpass_helper_main(args.len() as c_int, argv.as_mut_ptr()));
            }
        }
        if ssh_host(&args).is_some() {
            fake_ssh(&args);
        }
    }
    setenv("LANGUAGE", "C");
    setenv("LOOKINFILES_SSH_LIBSSH", "0");
    let runtime = tmp_dir("remote-session-run-XXXXXX").to_str().unwrap().to_string();
    setenv("XDG_RUNTIME_DIR", &runtime);
    let home = tmp_dir("remote-session-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &home); // the ssh log, the machines' folders
    std::fs::create_dir_all(format!("{home}/rmt/sub")).unwrap();
    let program = format!("{runtime}-ssh");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /remote_session \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(&program);
    // SAFETY: a C string, copied; the folder is g_malloc'd
    let rdir = unsafe {
        ssh_session_set_program(p.as_ptr());
        owned(app_runtime_dir()).unwrap()
    };
    let _ = DIRS.set(Dirs { program, runtime, home, blocker: format!("{rdir}/ssh") });
}

fn fini() {
    if !app().is_null() {
        remote_session_shutdown();
        // SAFETY: a plain query
        assert!(unsafe { ssh_askpass_address() }.is_null());
    }
    if let Some(d) = DIRS.get() {
        let _ = std::process::Command::new("rm").args(["-rf", &d.home, &d.runtime, &d.program]).status();
    }
}

/// The runtime folder's "ssh" made a file (no multiplexing) or not: the
/// folder of the sockets emptied first
fn set_mux(mux: bool) {
    let blocker = &dirs().blocker;
    if let Ok(rd) = std::fs::read_dir(blocker) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        let _ = std::fs::remove_dir(blocker);
    }
    let _ = std::fs::remove_file(blocker);
    if !mux {
        std::fs::write(blocker, "").unwrap();
    }
}

unsafe extern "C" fn on_status(a: *mut AppData) {
    // SAFETY: the app of the event
    let n = s(unsafe { app_notice_get(a, null_mut(), null_mut()) });
    NOTICES.with_borrow_mut(|t| t.push_str(&format!("[{}]", n.unwrap_or("-"))));
}

fn notices() -> String {
    NOTICES.with_borrow(String::clone)
}

fn take_log() -> String {
    let p = log_path(&dirs().home);
    let text = std::fs::read_to_string(&p).unwrap_or_default();
    let _ = std::fs::remove_file(&p);
    text
}

/// The log once the fake ssh wrote a whole line to it (10 s at most: the
/// process may start late on a loaded machine), then taken
fn wait_log() -> String {
    let p = log_path(&dirs().home);
    wait_for(Duration::from_secs(10), || std::fs::read_to_string(&p).is_ok_and(|t| t.ends_with('\n')));
    take_log()
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn is_a(w: W, t: gffi::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find_in(w: W) -> W {
    if w.is_null() {
        return null_mut();
    }
    let mut found = if is_a(w, app_dialog_get_type()) { w } else { null_mut() };
    for c in crate::support::widget_tree::children(w) {
        let f = find_in(c);
        if !f.is_null() {
            found = f;
        }
    }
    found
}

fn find_dialog() -> W {
    // SAFETY: the test window
    find_in(unsafe { g::gtk_window_get_child(WIN.get().cast()) })
}

fn find_type(w: W, t: gffi::GType) -> W {
    if is_a(w, t) {
        return w;
    }
    for c in crate::support::widget_tree::children(w) {
        let f = find_type(c, t);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

/// The labels of the buttons and texts below w, in order
fn texts(w: W, out: &mut String) {
    // SAFETY: live widgets
    unsafe {
        if is_a(w, g::gtk_button_get_type()) && !g::gtk_button_get_label(w.cast()).is_null() {
            out.push_str(&format!("[{}]", s(g::gtk_button_get_label(w.cast())).unwrap()));
            return;
        }
        if is_a(w, g::gtk_label_get_type()) {
            out.push_str(&format!("'{}'", s(g::gtk_label_get_text(w.cast())).unwrap_or("")));
        }
    }
    for c in crate::support::widget_tree::children(w) {
        texts(c, out);
    }
}

fn mount_of(rm: *mut RemoteMachine) -> *const c_char {
    // SAFETY: a live machine
    unsafe { (*rm).mount_point }
}

/// Answers the dialogs; the connect asked again or the machine deleted
unsafe extern "C" fn drive(_data: *mut c_void) -> gffi::gboolean {
    let waiting = WAITING.get();
    if AGAIN.get() != 0 && !waiting.is_null() {
        // SAFETY: the suite's app, a machine of it
        unsafe {
            if AGAIN.get() == 1 {
                let mut e: *mut c_char = null_mut();
                AGAIN_RESULT.set(remote_session_connect(app(), waiting, c"/virtual/again".as_ptr(), &mut e) != 0);
                AGAIN_ERROR.set(e);
            } else {
                remote_machine_delete(app(), waiting);
            }
        }
        AGAIN.set(0);
        WAITING.set(null_mut());
    }
    let dialog = find_dialog();
    if dialog.is_null() {
        return gffi::GTRUE;
    }
    let mut out = String::new();
    texts(dialog, &mut out);
    // SAFETY: the dialog and its entry, the test window
    unsafe {
        let entry = find_type(dialog, g::gtk_password_entry_get_type());
        if !entry.is_null() {
            gobject::g_object_ref(entry.cast()); // read after the dialog is gone
            let pw = cstr(PASSWORD.get());
            g::gtk_editable_set_text(entry.cast(), pw.as_ptr());
        }
        match ANSWER.get() {
            0 => app_dialog_response(dialog.cast(), if entry.is_null() { APP_RESPONSE_YES } else { APP_RESPONSE_OK }),
            1 => app_dialog_response(dialog.cast(), if entry.is_null() { APP_RESPONSE_NO } else { APP_RESPONSE_CANCEL }),
            _ => app_dialog_dismiss_top(WIN.get().cast()),
        }
        if !entry.is_null() {
            out.push_str(&format!(" entry '{}'", s(g::gtk_editable_get_text(entry.cast())).unwrap_or("")));
            gobject::g_object_unref(entry.cast());
        }
    }
    out.push('\n');
    SEEN.with_borrow_mut(|t| t.push_str(&out));
    gffi::GTRUE
}

fn seen() -> String {
    SEEN.with_borrow(String::clone)
}

fn seen_clear() {
    SEEN.with_borrow_mut(String::clear);
}

fn gs(v: &str) -> *mut c_char {
    crate::support::app::gstr(v)
}

fn machine(id: &str, what: &str, name: &str) -> *mut RemoteMachine {
    // SAFETY: a zeroed RemoteMachine as g_new0(), given to the app
    unsafe {
        let rm = gffi::g_malloc0(std::mem::size_of::<RemoteMachine>()) as *mut RemoteMachine;
        (*rm).id = gs(id);
        (*rm).name = gs(name);
        (*rm).host = gs(&format!("{PREFIX}{what}"));
        (*rm).remote_path = gs(&format!("{}/rmt", dirs().home));
        (*rm).identity_file = gs("");
        (*rm).mount_point = gs(&format!("/virtual/{id}"));
        (*rm).is_connected = 1;
        remote_machine_add(app(), rm);
        rm
    }
}

fn setup(mux: bool) {
    if app().is_null() {
        let app = crate::support::app::app_new();
        APP.set(app);
        // SAFETY: GTK started; the suite's app; a handler of the event's
        // signature
        unsafe {
            app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
            let win = g::gtk_window_new();
            g::gtk_window_set_default_size(win.cast(), 600, 500);
            g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(g::gtk_label_new(c"x".as_ptr())));
            g::gtk_window_present(win.cast());
            WIN.set(win);
            (*app).window = win.cast();
            let p = cstr(&dirs().program);
            remote_session_init(app, p.as_ptr());
            assert!(!ssh_askpass_address().is_null());
            // The askpass helper: this program through the script (the C
            // test's program answered as the helper without arguments of
            // its own)
            ssh_session_set_env(c"SSH_ASKPASS".as_ptr(), p.as_ptr());
        }
    }
    let app = app();
    // SAFETY: the suite's app and its machines
    unsafe {
        while !remote_machine_list(app).is_null() {
            let rm = (*remote_machine_list(app)).data as *mut RemoteMachine;
            remote_session_close(rm);
            remote_machine_delete(app, rm);
        }
    }
    set_mux(mux);
    // SAFETY: the suite's app
    unsafe {
        (*app).window = WIN.get().cast();
        app_notice(app, null(), 0);
    }
    ANSWER.set(0);
    PASSWORD.set("secret");
    seen_clear();
    spin(50);
    take_log();
    NOTICES.with_borrow_mut(String::clear);
}

/// remote_session_connect() with the dialogs answered meanwhile: its
/// result and error text (None when NULL)
fn connect_rm(rm: *mut RemoteMachine) -> (bool, Option<String>) {
    let mount = if rm.is_null() { "/virtual/none".to_string() } else { s(mount_of(rm)).unwrap().to_string() };
    let m = cstr(&mount);
    let mut error: *mut c_char = UNSET.as_ptr().cast_mut();
    // SAFETY: a callback of a timeout's signature; the suite's app, NULL
    // or a machine of it; the error text g_malloc'd or NULL after the call
    unsafe {
        let t = gffi::g_timeout_add(10, Some(drive), null_mut());
        let ok = remote_session_connect(app(), rm, m.as_ptr(), &mut error) != 0;
        gffi::g_source_remove(t);
        assert!(error != UNSET.as_ptr().cast_mut());
        (ok, owned(error))
    }
}

fn wait_driven(ms: u64) {
    // SAFETY: a callback of a timeout's signature
    unsafe {
        let t = gffi::g_timeout_add(10, Some(drive), null_mut());
        spin(ms);
        gffi::g_source_remove(t);
    }
}

fn notice_now() -> Option<&'static str> {
    // SAFETY: the suite's app
    s(unsafe { app_notice_get(app(), null_mut(), null_mut()) })
}

fn remote(p: *const c_char) -> bool {
    // SAFETY: a C string
    unsafe { vfs_is_remote(p) != 0 }
}

fn open_master(rm: *mut RemoteMachine) {
    // SAFETY: NULL or a machine of the app
    unsafe { remote_session_open_master(rm) };
}

fn close(rm: *mut RemoteMachine) {
    // SAFETY: NULL or a machine of the app
    unsafe { remote_session_close(rm) };
}

/// A command for the machine (ssh_session_argv()), dropped
fn command_for(rm: *mut RemoteMachine) {
    // SAFETY: a machine of the app; the array is ours
    unsafe {
        let t = remote_machine_target(rm);
        gffi::g_ptr_array_unref(ssh_session_argv(&t, 0).cast());
    }
}

fn connect() {
    if no_display() {
        return;
    }
    setup(true);
    let rm = machine("rem_ok", "ok", "Server");
    let (ok, error) = connect_rm(rm);
    assert!(ok);
    assert_eq!(error, None);
    assert_eq!(notice_now(), None); // "Connecting to Server…" cleared
    assert_eq!(notices(), "[Connecting to Server…][-]");
    assert_eq!(take_log(), format!("master {PREFIX}ok\n"));
    // Up: not opened again
    assert!(connect_rm(rm).0);
    open_master(rm);
    spin(200);
    assert_eq!(take_log(), "");
    // The files and a disk of its own mounted, then closed
    // SAFETY: a machine of the app; the path is g_malloc'd
    let disk = unsafe { owned(remote_machine_disk_local(rm, c"/srv".as_ptr())) }.expect("disk folder");
    let dc = cstr(&disk);
    // SAFETY: a machine of the app
    unsafe { remote_session_files_open(rm) };
    assert!(remote(mount_of(rm)));
    assert!(remote(dc.as_ptr()));
    close(rm);
    assert!(!remote(mount_of(rm)));
    assert!(!remote(dc.as_ptr()));
    // Closed: its master opened again
    open_master(rm);
    assert_eq!(wait_log(), format!("master {PREFIX}ok\n"));
    // NULL machine, no id, NULL mount: nothing
    // SAFETY: NULL: nothing
    unsafe { remote_session_files_open(null_mut()) };
    open_master(null_mut());
    close(null_mut());
    let (ok, error) = connect_rm(null_mut());
    assert!(!ok);
    assert_eq!(error, None);
    // SAFETY: a machine of the app, its id put back
    let id = unsafe { std::mem::replace(&mut (*rm).id, null_mut()) };
    let (ok, error) = connect_rm(rm);
    assert!(!ok);
    assert_eq!(error, None);
    open_master(rm);
    // SAFETY: as above
    unsafe { (*rm).id = id };
    spin(100);
    assert_eq!(take_log(), "");
    assert_eq!(seen(), "");
}

fn refused() {
    if no_display() {
        return;
    }
    setup(true);
    let rm = machine("rem_bad", "bad", "");
    let (ok, error) = connect_rm(rm);
    assert!(!ok);
    let error = error.expect("an error");
    assert!(error.contains("Connection refused"), "{error}");
    take_log();
    // The failure is the connect's: not noticed; the machine named by its host
    assert_eq!(notices(), format!("[Connecting to {PREFIX}bad…][-]"));
    // Failed: a command finding no master does not open it again
    command_for(rm);
    spin(300);
    assert_eq!(take_log(), "");
    // Opened in the background (asked): its failure noticed, by the host
    // (the machine has no name)
    open_master(rm);
    assert_eq!(wait_log(), format!("master {PREFIX}bad\n"));
    wait_for(Duration::from_secs(10), || notice_now().is_some());
    let notice = notice_now().expect("a notice");
    assert!(notice.starts_with(&format!("Cannot open the SSH connection to {PREFIX}bad: ")), "{notice}");
    assert!(notice.contains("Connection refused"), "{notice}");
}

fn master_missing() {
    if no_display() {
        return;
    }
    setup(true);
    let off = machine("rem_off", "ok", "Off");
    // SAFETY: a machine of the app
    unsafe {
        (*off).is_connected = 0;
        (*off).port = 2222;
    }
    machine("rem_other", "ok-x", "Other");
    let rm = machine("rem_ok2", "ok", "Server");
    // A command for a machine not connected: nothing
    command_for(off);
    spin(300);
    assert_eq!(take_log(), "");
    // For a connected one: its master opened
    command_for(rm);
    assert_eq!(wait_log(), format!("master {PREFIX}ok\n"));
    close(rm);
}

fn password() {
    if no_display() {
        return;
    }
    setup(true);
    let rm = machine("rem_ask", "ask", "Asking");
    // Typed: logged in, the secret not kept in the dialog
    assert!(connect_rm(rm).0);
    assert_eq!(seen(), "'SSH Authentication''Password:'[_Cancel][_OK] entry ''\n");
    assert_eq!(take_log(), format!("master {PREFIX}ask\nanswered\n"));
    close(rm);
    // Wrong
    seen_clear();
    PASSWORD.set("wrong");
    let (ok, error) = connect_rm(rm);
    assert!(!ok);
    let error = error.unwrap_or_default();
    assert!(error.contains("Permission denied"), "{error}");
    close(rm);
    // Cancelled, dismissed: no answer
    for a in 1..=2 {
        seen_clear();
        take_log();
        PASSWORD.set("secret");
        ANSWER.set(a);
        assert!(!connect_rm(rm).0);
        assert_eq!(take_log(), format!("master {PREFIX}ask\nno answer\n"));
        close(rm);
    }
    // No window: refused without a dialog
    seen_clear();
    // SAFETY: the suite's app
    unsafe { (*app()).window = null_mut() };
    ANSWER.set(0);
    assert!(!connect_rm(rm).0);
    assert_eq!(seen(), "");
    // SAFETY: the suite's app
    unsafe { (*app()).window = WIN.get().cast() };
    close(rm);
}

fn confirm() {
    if no_display() {
        return;
    }
    setup(true);
    let rm = machine("rem_confirm", "confirm", "Host");
    assert!(connect_rm(rm).0);
    let seen = seen();
    assert!(seen.starts_with("'SSH Confirmation''The authenticity of host can't be established."), "{seen}");
    assert!(seen.ends_with("(yes/no)?'[_No][_Yes]\n"), "{seen}");
    close(rm);
    for a in 1..=2 {
        // No, dismissed
        ANSWER.set(a);
        let (ok, error) = connect_rm(rm);
        assert!(!ok);
        let error = error.unwrap_or_default();
        assert!(error.contains("Host key verification failed"), "{error}");
        close(rm);
    }
}

fn notice() {
    if no_display() {
        return;
    }
    setup(true);
    let rm = machine("rem_notice", "notice", "N");
    // In the background: ssh's notice shown, trimmed and made valid UTF-8
    open_master(rm);
    wait_driven(400);
    assert_eq!(notice_now(), Some("Warning: Permanently added the host key \u{fffd} to the list of known hosts."));
    assert_eq!(seen(), "");
    close(rm);
}

fn again_and_deleted() {
    if no_display() {
        return;
    }
    setup(true);
    let rm = machine("rem_slow", "slow", "Slow");
    // Asked again while it waits: refused at once, without an error
    AGAIN.set(1);
    WAITING.set(rm);
    AGAIN_ERROR.set(UNSET.as_ptr().cast_mut());
    assert!(connect_rm(rm).0);
    assert!(!AGAIN_RESULT.get());
    assert!(AGAIN_ERROR.get().is_null());
    close(rm);
    // Deleted while it waits: not connected
    AGAIN.set(2);
    WAITING.set(rm);
    assert!(!connect_rm(rm).0);
}

fn no_mux() {
    if no_display() {
        return;
    }
    setup(false);
    let rm = machine("rem_files", "ok", "Files");
    // No master to open: the files' session is the connection
    open_master(rm);
    spin(200);
    assert_eq!(take_log(), "");
    let (ok, error) = connect_rm(rm);
    assert!(ok);
    assert_eq!(error, None);
    assert!(remote(mount_of(rm)));
    assert_eq!(take_log(), format!("sftp {PREFIX}ok\n"));
    close(rm);
    assert!(!remote(mount_of(rm)));
    // Refused: unmounted, the error kept
    let bad = machine("rem_files_bad", "bad", "Bad");
    let (ok, error) = connect_rm(bad);
    assert!(!ok);
    assert!(error.is_some());
    assert!(!remote(mount_of(bad)));
    // Its folder missing still says it is connected
    let gone = machine("rem_files_gone", "ok", "Gone");
    // SAFETY: a machine of the app
    unsafe {
        gffi::g_free((*gone).remote_path.cast());
        (*gone).remote_path = gs(&format!("{}/rmt/missing", dirs().home));
    }
    let (ok, error) = connect_rm(gone);
    assert!(ok);
    assert_eq!(error, None);
    close(gone);
    set_mux(true);
}
