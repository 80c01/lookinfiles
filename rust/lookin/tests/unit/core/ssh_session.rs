//! ssh_session: ssh command lines, the master connection and remote
//! commands, run with a fake ssh (a shell script); and ssh_process on a
//! subprocess.

use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, unsetenv, Suite};
use gio::ffi as gio_ffi;
use glib::ffi::{g_bytes_get_data, g_bytes_unref, g_error_free, g_main_loop_new, g_main_loop_quit, g_main_loop_run, g_main_loop_unref, GError, GMainLoop, GPtrArray};
use lookin::core::ssh_process::*;
use lookin::core::ssh_session::*;
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Mutex;

pub const SUITE: Suite = Suite {
    name: "ssh_session",
    display: false,
    cases: &[
        ("argv", argv),
        ("transport", transport),
        ("control_path", control_path),
        ("master_missing", master_missing),
        ("exec", exec),
        ("master", master),
        ("process", process),
    ],
    init: Some(init),
    fini: Some(fini),
};

// SshArgvFlags and SshTransport of src/core/ssh_session.h
const SSH_ARGV_TTY: c_int = 1 << 0;
const SSH_ARGV_MASTER: c_int = 1 << 1;
const SSH_ARGV_NO_MUX: c_int = 1 << 2;
const SSH_TRANSPORT_OPENSSH_MUX: c_int = 1;
#[cfg(have_libssh)]
use lookin::core::ssh_session::SSH_TRANSPORT_LIBSSH;

static TMP_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn tmp() -> PathBuf {
    TMP_DIR.lock().unwrap().clone().expect("init()")
}

/// The fake ssh: "-N" creates the ControlPath socket and waits for
/// SIGTERM; otherwise prints "<destination>|<command>|$FOO|" then its input.
/// Host "fail" fails as ssh does.
const FAKE_SSH: &str = "#!/bin/sh\n\
    sock=''; master=0; dest=''; cmd=''\n\
    while [ $# -gt 0 ]; do\n\
    \x20 case \"$1\" in\n\
    \x20   -o) case \"$2\" in ControlPath=*) sock=\"${2#ControlPath=}\";; esac; shift 2; continue;;\n\
    \x20   -N) master=1;;\n\
    \x20   -M) echo 'ControlMaster=yes and -M make it ask' >&2; exit 255;;\n\
    \x20   -t) ;;\n\
    \x20   *) if [ -z \"$dest\" ]; then dest=\"$1\"; else cmd=\"$1\"; fi;;\n\
    \x20 esac\n\
    \x20 shift\n\
    done\n\
    case \"$dest\" in *fail) echo 'Permission denied (publickey).' >&2; exit 255;; esac\n\
    if [ $master = 1 ]; then\n\
    \x20 trap 'rm -f \"$sock\"; exit 0' TERM\n\
    \x20 : > \"$sock\"\n\
    \x20 sleep 30 & wait\n\
    \x20 exit 0\n\
    fi\n\
    printf '%s|%s|%s|' \"$dest\" \"$cmd\" \"$FOO\"\n\
    cat\n";

/// The old main(): a runtime folder of the test, the fake ssh
fn init() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_dir("ssh_session_test_XXXXXX");
    setenv("XDG_RUNTIME_DIR", dir.to_str().unwrap());
    let fake = dir.join("fake-ssh");
    std::fs::write(&fake, FAKE_SSH).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    let f = cstr(fake.to_str().unwrap());
    // SAFETY: a C string, copied
    unsafe { ssh_session_set_program(f.as_ptr()) };
    *TMP_DIR.lock().unwrap() = Some(dir);
}

fn fini() {
    if let Some(dir) = TMP_DIR.lock().unwrap().take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// An SshTarget and the strings it points to
struct Target {
    _strs: Vec<CString>,
    t: SshTarget,
}

fn target(host: &str, user: Option<&str>, port: c_int, identity: Option<&str>) -> Target {
    let h = cstr(host);
    let u = user.map(cstr);
    let i = identity.map(cstr);
    let t = SshTarget { host: h.as_ptr(), user: u.as_ref().map_or(null(), |c| c.as_ptr()), port, identity_file: i.as_ref().map_or(null(), |c| c.as_ptr()) };
    let mut strs = vec![h];
    strs.extend(u);
    strs.extend(i);
    Target { _strs: strs, t }
}

fn argv_of(t: &Target, flags: c_int) -> Vec<Option<String>> {
    // SAFETY: a live target; the array handed over, unreffed
    unsafe {
        let a = ssh_session_argv(&t.t, flags).cast::<GPtrArray>();
        let v = (0..(*a).len as usize).map(|i| borrowed(*(*a).pdata.add(i) as *const c_char).map(String::from)).collect();
        glib::ffi::g_ptr_array_unref(a);
        v
    }
}

fn has_arg(argv: &[Option<String>], arg: &str) -> bool {
    argv.iter().any(|a| a.as_deref() == Some(arg))
}

fn has_prefix_arg(argv: &[Option<String>], prefix: &str) -> bool {
    argv.iter().any(|a| a.as_deref().is_some_and(|a| a.starts_with(prefix)))
}

fn destination(t: &Target) -> Option<String> {
    // SAFETY: a live target; the text handed over
    unsafe { owned(ssh_session_destination(&t.t)) }
}

fn control_path_of(t: &Target) -> String {
    // SAFETY: a live target; the path handed over
    unsafe { owned(ssh_session_control_path(&t.t)) }.unwrap()
}

fn argv() {
    let t = target("srv", Some("me"), 2222, Some("/keys/id rsa"));
    assert_eq!(destination(&t).as_deref(), Some("me@srv"));
    let bare = target("srv", Some(""), 0, None);
    assert_eq!(destination(&bare).as_deref(), Some("srv"));

    let argv = argv_of(&t, 0);
    assert_eq!(argv.last().unwrap().as_deref(), Some("me@srv"));
    assert!(has_arg(&argv, "Port=2222"));
    assert!(has_arg(&argv, "IdentityFile=\"/keys/id rsa\""));
    assert!(has_arg(&argv, "StrictHostKeyChecking=accept-new"));
    assert!(has_prefix_arg(&argv, "ControlPath="));
    assert!(has_arg(&argv, "ControlMaster=no"));
    assert!(has_arg(&argv, "BatchMode=yes"));
    assert!(!has_arg(&argv, "-t"));

    let argv = argv_of(&bare, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
    assert!(has_arg(&argv, "-t"));
    assert!(!has_prefix_arg(&argv, "Port="));
    assert!(!has_prefix_arg(&argv, "IdentityFile="));
    assert!(!has_prefix_arg(&argv, "ControlPath="));

    let argv = argv_of(&t, SSH_ARGV_MASTER);
    assert!(!has_arg(&argv, "BatchMode=yes")); // the master may ask
    assert!(!has_arg(&argv, "-M")); // -M after ControlMaster=yes means "ask"
    assert!(has_arg(&argv, "-N"));
    assert!(has_arg(&argv, "ControlMaster=yes"));

    // SAFETY: a C string; the text handed over
    let q = unsafe { owned(ssh_session_quote(c"it's".as_ptr())) };
    assert_eq!(q.as_deref(), Some("'it'\\''s'"));
}

static MISSING: Mutex<(u32, Option<String>)> = Mutex::new((0, None));

unsafe extern "C" fn on_missing(t: *const SshTarget, _data: *mut c_void) {
    let mut m = MISSING.lock().unwrap();
    m.0 += 1;
    // SAFETY: the target of the call
    m.1 = unsafe { borrowed((*t).host) }.map(String::from);
}

fn missing_calls() -> u32 {
    MISSING.lock().unwrap().0
}

/// A command through a master that is not open asks the application for it;
/// the master itself, sshfs and terminals (NO_MUX) do not
fn master_missing() {
    // SAFETY: a callback of ours, removed at the end
    unsafe { ssh_session_on_master_missing(Some(on_missing), null_mut()) };
    let t = target("lonely", None, 0, None);
    MISSING.lock().unwrap().0 = 0;
    argv_of(&t, 0);
    assert_eq!(missing_calls(), 1);
    assert_eq!(MISSING.lock().unwrap().1.as_deref(), Some("lonely"));
    argv_of(&t, SSH_ARGV_MASTER);
    argv_of(&t, SSH_ARGV_NO_MUX | SSH_ARGV_TTY);
    assert_eq!(missing_calls(), 1);
    let sock = control_path_of(&t);
    std::fs::write(&sock, "").unwrap(); // open now
    argv_of(&t, 0);
    assert_eq!(missing_calls(), 1);
    let _ = std::fs::remove_file(&sock);
    // SAFETY: no callback
    unsafe { ssh_session_on_master_missing(None, null_mut()) };
    MISSING.lock().unwrap().1 = None;
}

fn control_path() {
    assert!(ssh_session_can_multiplex() != 0);
    let a = target("srv", Some("me"), 0, None);
    let b = target("srv", Some("me"), 22, None);
    let c = target("srv", Some("me"), 2222, None);
    let pa = control_path_of(&a);
    let pb = control_path_of(&b);
    let pc = control_path_of(&c);
    assert_eq!(pa, pb); // 0 is port 22
    assert_ne!(pa, pc);
    assert!(pa.starts_with(tmp().to_str().unwrap()));
    let base = Path::new(&pa).file_name().unwrap().to_str().unwrap().to_string();
    assert!(base.starts_with(&format!("{}-", std::process::id())));
    assert!(pa.len() < 100);

    // A socket of a process gone is removed, ours stays
    let dir = Path::new(&pa).parent().unwrap();
    let stale = dir.join("2147483600-0123456789abcdef");
    std::fs::write(&stale, "").unwrap();
    std::fs::write(&pa, "").unwrap();
    assert_eq!(ssh_session_cleanup_stale(), 1);
    assert!(!stale.exists());
    assert!(Path::new(&pa).exists());
    let _ = std::fs::remove_file(&pa);
}

struct Result {
    looper: *mut GMainLoop,
    status: c_int,
    out: Option<String>,
    err: Option<String>,
    ok: bool,
    text: Option<String>,
    calls: u32,
}

/// A Result of the case, read through the pointer its callbacks get
fn new_result() -> *mut Result {
    // SAFETY: a new main loop, unreffed with the Result
    let looper = unsafe { g_main_loop_new(null_mut(), 0) };
    Box::into_raw(Box::new(Result { looper, status: 0, out: None, err: None, ok: false, text: None, calls: 0 }))
}

fn res<'a>(r: *mut Result) -> &'a mut Result {
    // SAFETY: a Result of new_result(), not freed yet; used for one statement
    unsafe { &mut *r }
}

fn free_result(r: *mut Result) {
    // SAFETY: a Result of new_result(), no call pending
    let r = unsafe { Box::from_raw(r) };
    // SAFETY: our main loop
    unsafe { g_main_loop_unref(r.looper) };
}

fn run_loop(r: *mut Result) {
    let l = res(r).looper;
    // SAFETY: our main loop
    unsafe { g_main_loop_run(l) };
}

unsafe extern "C" fn on_exec(status: c_int, out: *const c_char, err: *const c_char, _error: *const c_void, data: *mut c_void) {
    let r = res(data.cast());
    r.status = status;
    // SAFETY: NULL or strings of the call
    unsafe {
        r.out = borrowed(out).map(String::from);
        r.err = borrowed(err).map(String::from);
        g_main_loop_quit(r.looper);
    }
}

fn exec_async(t: &Target, cmd: &str, input: Option<&str>, r: *mut Result) {
    let (c, i) = (cstr(cmd), input.map(cstr));
    // SAFETY: a live target; C strings (copied); the Result outlives the call
    unsafe { ssh_exec_async(&t.t, c.as_ptr(), i.as_ref().map_or(null(), |i| i.as_ptr()), null_mut(), Some(on_exec), r.cast()) };
}

fn set_env(name: &str, value: Option<&str>) {
    let (n, v) = (cstr(name), value.map(cstr));
    // SAFETY: C strings or NULL
    unsafe { ssh_session_set_env(n.as_ptr(), v.as_ref().map_or(null(), |v| v.as_ptr())) };
}

fn exec_sync(t: &Target, cmd: &str, status: &mut c_int, out: &mut *mut c_void, error: &mut *mut GError) -> bool {
    let c = cstr(cmd);
    // SAFETY: a live target; a C string; out slots of ours
    unsafe { ssh_exec_sync(&t.t, c.as_ptr(), null_mut(), null_mut(), status, out, (error as *mut *mut GError).cast()) != 0 }
}

fn exec() {
    set_env("FOO", Some("bar"));
    let t = target("srv", Some("me"), 0, None);
    let r = new_result();
    // No master open: fails at once, ssh not run
    exec_async(&t, "true", None, r);
    run_loop(r);
    assert_eq!(res(r).status, -1);
    assert_eq!(res(r).out.as_deref(), Some(""));

    let sock = control_path_of(&t); // the master is open
    std::fs::write(&sock, "").unwrap();
    exec_async(&t, "cat /proc/stat", Some("input"), r);
    run_loop(r);
    assert_eq!(res(r).status, 0);
    assert_eq!(res(r).out.as_deref(), Some("me@srv|cat /proc/stat|bar|input"));
    set_env("FOO", None);

    let bad = target("fail", None, 0, None);
    let bad_sock = control_path_of(&bad);
    std::fs::write(&bad_sock, "").unwrap();
    exec_async(&bad, "true", None, r);
    run_loop(r);
    assert_eq!(res(r).status, 255);
    assert!(res(r).err.as_deref().unwrap().contains("Permission denied"));

    // The same, waiting (worker threads): stdin closed at once
    let mut status: c_int = -2;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut GError = null_mut();
    assert!(exec_sync(&t, "ls", &mut status, &mut out, &mut error));
    assert!(error.is_null());
    assert_eq!(status, 0);
    // SAFETY: the bytes handed over, unreffed
    unsafe {
        let mut n = 0usize;
        let data = g_bytes_get_data(out.cast(), &mut n) as *const u8;
        assert_eq!(std::slice::from_raw_parts(data, n), b"me@srv|ls||"); // no input
        g_bytes_unref(out.cast());
    }
    out = null_mut();
    assert!(!exec_sync(&bad, "true", &mut status, &mut out, &mut error));
    // SAFETY: the error of ours
    unsafe {
        assert!(borrowed((*error).message).unwrap().contains("Permission denied"));
        g_error_free(error);
    }
    assert!(out.is_null());

    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_file(&bad_sock);
    free_result(r);
}

unsafe extern "C" fn on_ready(_m: *mut SshMaster, ok: c_int, text: *const c_char, data: *mut c_void) {
    let r = res(data.cast());
    r.ok = ok != 0;
    // SAFETY: NULL or the text of the call; our main loop
    unsafe {
        r.text = borrowed(text).map(String::from);
        g_main_loop_quit(r.looper);
    }
    r.calls += 1;
}

fn master_start(t: &Target, r: *mut Result) -> *mut SshMaster {
    // SAFETY: a live target; the Result outlives the master
    unsafe { ssh_master_start(&t.t, Some(on_ready), r.cast()) }
}

fn master() {
    let t = target("srv", Some("me"), 0, None);
    let r = new_result();
    let m = master_start(&t, r);
    run_loop(r);
    assert!(res(r).ok);
    assert_eq!(res(r).calls, 1);
    // SAFETY: the master of ours, stopped below
    unsafe {
        assert!(ssh_master_is_up(m) != 0);
        let sock = control_path_of(&t);
        assert!(Path::new(&sock).exists());
        ssh_master_stop(m);
        assert!(!Path::new(&sock).exists());
    }
    // The process wait ends after the stop: no call
    for _ in 0..50 {
        crate::support::iterate(false);
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    while crate::support::iterate(false) {}
    assert_eq!(res(r).calls, 1);

    let bad = target("fail", None, 0, None);
    res(r).calls = 0;
    res(r).text = None;
    let m = master_start(&bad, r);
    run_loop(r);
    assert!(!res(r).ok);
    assert!(res(r).text.as_deref().unwrap().contains("Permission denied"));
    // SAFETY: the master of ours
    unsafe {
        assert!(ssh_master_is_up(m) == 0);
        ssh_master_stop(m);
    }

    // ssh missing
    // SAFETY: a C string, copied
    unsafe { ssh_session_set_program(c"/nonexistent/ssh".as_ptr()) };
    res(r).calls = 0;
    res(r).text = None;
    let m = master_start(&t, r);
    run_loop(r);
    assert!(!res(r).ok);
    assert!(res(r).text.is_some());
    // SAFETY: the master of ours
    unsafe { ssh_master_stop(m) };
    free_result(r);
}

fn transport() {
    let t = target("srv", Some("me"), 22, None);
    let saved = std::env::var("LOOKINFILES_SSH_LIBSSH").ok();
    unsetenv("LOOKINFILES_SSH_LIBSSH");
    assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_OPENSSH_MUX);
    assert_eq!(ssh_session_transport(null()), SSH_TRANSPORT_OPENSSH_MUX);
    #[cfg(have_libssh)]
    {
        setenv("LOOKINFILES_SSH_LIBSSH", "1");
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_LIBSSH);
        setenv("LOOKINFILES_SSH_LIBSSH", "0");
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_OPENSSH_MUX);
        // The Preferences choice: used when the variable is not set
        ssh_session_choose_libssh(1);
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_OPENSSH_MUX); // the variable wins
        unsetenv("LOOKINFILES_SSH_LIBSSH");
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_LIBSSH);
        ssh_session_choose_libssh(0);
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_OPENSSH_MUX);
        ssh_session_choose_libssh(-1); // the default: the ssh program here
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_OPENSSH_MUX);
    }
    #[cfg(not(have_libssh))]
    {
        ssh_session_choose_libssh(1); // no libssh: no effect
        assert_eq!(ssh_session_transport(&t.t), SSH_TRANSPORT_OPENSSH_MUX);
        ssh_session_choose_libssh(-1);
    }
    match saved {
        Some(v) => setenv("LOOKINFILES_SSH_LIBSSH", &v),
        None => unsetenv("LOOKINFILES_SSH_LIBSSH"),
    }
}

/// A GSubprocess of sh -c script, unreffed with it
struct Sub(*mut gio_ffi::GSubprocess);

impl Drop for Sub {
    fn drop(&mut self) {
        // SAFETY: our reference
        unsafe { glib::gobject_ffi::g_object_unref(self.0.cast()) };
    }
}

fn sh(script: &str) -> Sub {
    let argv = crate::support::CStrv::new(&["sh", "-c", script]);
    // SAFETY: a NULL-ended argv; the subprocess handed over
    let sp = unsafe {
        gio_ffi::g_subprocess_newv(argv.as_ptr(), gio_ffi::G_SUBPROCESS_FLAGS_STDIN_PIPE | gio_ffi::G_SUBPROCESS_FLAGS_STDOUT_PIPE | gio_ffi::G_SUBPROCESS_FLAGS_STDERR_SILENCE, null_mut())
    };
    assert!(!sp.is_null());
    Sub(sp)
}

/// An SshProcess over a subprocess: its pipes, its status, a stop
fn process() {
    // SAFETY: subprocesses of ours; the processes freed once
    unsafe {
        let sp = sh("cat; exit 3");
        let p = ssh_process_new_subprocess(sp.0.cast());
        assert!(ssh_process_get_stdin(p) == gio_ffi::g_subprocess_get_stdin_pipe(sp.0).cast());
        assert!(ssh_process_get_stdout(p) == gio_ffi::g_subprocess_get_stdout_pipe(sp.0).cast());
        let stdin: *mut gio_ffi::GOutputStream = ssh_process_get_stdin(p).cast();
        assert!(gio_ffi::g_output_stream_write_all(stdin, c"ping".as_ptr().cast_mut().cast(), 4, null_mut(), null_mut(), null_mut()) != 0);
        gio_ffi::g_output_stream_close(stdin, null_mut(), null_mut());
        let mut buf = [0u8; 16];
        let mut got = 0usize;
        let stdout: *mut gio_ffi::GInputStream = ssh_process_get_stdout(p).cast();
        assert!(gio_ffi::g_input_stream_read_all(stdout, buf.as_mut_ptr().cast(), buf.len() - 1, &mut got, null_mut(), null_mut()) != 0);
        assert_eq!(&buf[..got], b"ping");
        assert_eq!(ssh_process_wait(p), 3);
        ssh_process_free(p);

        // Killed: no exit status
        let hang = sh("exec sleep 30");
        let p = ssh_process_new_subprocess(hang.0.cast());
        ssh_process_force_exit(p);
        assert_eq!(ssh_process_wait(p), -1);
        ssh_process_free(p);

        // Freed while running: stopped
        let left = sh("exec sleep 30");
        ssh_process_free(ssh_process_new_subprocess(left.0.cast()));
        assert!(gio_ffi::g_subprocess_wait(left.0, null_mut(), null_mut()) != 0);
        assert!(gio_ffi::g_subprocess_get_if_signaled(left.0) != 0);
        ssh_process_free(null_mut());
    }
}
