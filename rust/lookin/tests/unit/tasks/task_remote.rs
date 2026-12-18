//! task_remote: the command line of a remote task and the paths it writes.

use crate::support::{cstr, owned, setenv, tmp_dir, Suite};
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_shutdown, vfs_unmount};
use lookin::tasks::task_def::{task_def_free, task_def_new, TaskDef};
use lookin::tasks::task_remote::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "task_remote",
    display: false,
    cases: &[
        ("run", run_case),
        ("stop", stop),
        ("not_remote", not_remote),
        ("command_line", command_line),
        ("pid", pid),
        ("map_path", map_path),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// The "ssh" run is a script running the command line (its last argument)
// with the local shell, as the C test ran itself (the master connection's
// socket is a plain file, so ssh_session takes it as open)
const HOST: &std::ffi::CStr = c"task-remote-test-host";
const FAKE_SSH: &str = "#!/bin/sh\nfor last; do :; done\nexec /bin/sh -c \"$last\"\n";

fn target() -> SshTarget {
    SshTarget { host: HOST.as_ptr(), user: null(), port: 0, identity_file: null() }
}

thread_local! {
    /// The folders made by init: tmp (the remote's), runtime (the sockets')
    static DIRS: RefCell<Option<(PathBuf, PathBuf, PathBuf)>> = const { RefCell::new(None) };
    /// The remote folder, as pwd -P says it (links resolved)
    static REMOTE: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    let tools = tmp_dir("task-remote-ssh-XXXXXX");
    let ssh = tools.join("ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let program = cstr(ssh.to_str().unwrap());
    // SAFETY: a C string
    unsafe { ssh_session_set_program(program.as_ptr()) };
    setenv("LOOKINFILES_SSH_LIBSSH", "0"); // the ssh program
    let runtime = tmp_dir("task-remote-run-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap()); // the sockets' folder
    let tmp = tmp_dir("task-remote-XXXXXX");
    // As pwd -P says it (links resolved)
    let remote = std::fs::canonicalize(&tmp).unwrap().to_str().unwrap().to_string();
    std::fs::create_dir(Path::new(&remote).join("sub")).unwrap();
    let t = target();
    // SAFETY: a target; the path handed over
    let sock = unsafe { owned(ssh_session_control_path(&t)) }.unwrap();
    std::fs::write(sock, "").unwrap();
    let r = cstr(&remote);
    // SAFETY: C strings, a target (copied)
    unsafe { vfs_mount(c"/virtual/t".as_ptr(), &t, r.as_ptr()) };
    REMOTE.with(|x| *x.borrow_mut() = remote);
    DIRS.with(|d| *d.borrow_mut() = Some((tmp, runtime, tools)));
}

fn fini() {
    // SAFETY: the mount of init
    unsafe {
        vfs_unmount(c"/virtual/t".as_ptr());
        vfs_shutdown();
    }
    if let Some((tmp, runtime, tools)) = DIRS.with(|d| d.borrow_mut().take()) {
        for d in [tmp, runtime, tools] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

fn new_def(label: &str, argv: &[&str], dir: &str) -> *mut TaskDef {
    let (l, d) = (cstr(label), cstr(dir));
    let a: Vec<_> = argv.iter().map(|s| cstr(s)).collect();
    let mut v: Vec<*const c_char> = a.iter().map(|s| s.as_ptr()).collect();
    v.push(null());
    // SAFETY: C strings, a NULL-ended vector (copied)
    unsafe { task_def_new(l.as_ptr(), v.as_ptr(), d.as_ptr()) }
}

fn line_of(def: *const TaskDef) -> String {
    // SAFETY: a task; the line handed over
    unsafe { owned(task_remote_command_line(def)) }.unwrap()
}

fn command_line() {
    let def = new_def("make -j4", &["make", "-j4", "it's"], "/mnt/m");
    assert_eq!(line_of(def), "exec 2>&1; echo \"@@lookinfiles-task $$\"; exec 'make' '-j4' 'it'\\''s'");

    // SAFETY: the task of the case, freed here
    unsafe {
        let env = [c"CC=clang".as_ptr(), null()];
        (*def).env = glib::ffi::g_strdupv(env.as_ptr() as *mut *mut c_char);
        (*def).shell = 1;
        (*def).detail = glib::ffi::g_strdup(c"./run.sh && echo ok".as_ptr());
        assert_eq!(line_of(def), "exec 2>&1; echo \"@@lookinfiles-task $$\"; exec env 'CC=clang' sh -c './run.sh && echo ok'");
        task_def_free(def);
    }
}

fn parse_pid(line: Option<&str>) -> c_int {
    let l = line.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { task_remote_parse_pid(l.as_ref().map_or(null(), |l| l.as_ptr())) }
}

fn pid() {
    assert_eq!(parse_pid(Some("@@lookinfiles-task 4242")), 4242);
    assert_eq!(parse_pid(Some("@@lookinfiles-task 0")), 0);
    assert_eq!(parse_pid(Some("make: Entering directory")), 0);
    assert_eq!(parse_pid(None), 0);
}

fn map(root: &str, mount: &str, path: &str) -> Option<String> {
    let (r, m, p) = (cstr(root), cstr(mount), cstr(path));
    // SAFETY: C strings; the result handed over
    unsafe { owned(task_remote_map_path(r.as_ptr(), m.as_ptr(), p.as_ptr())) }
}

fn build(a: &str, b: &str) -> String {
    Path::new(a).join(b).to_str().unwrap().to_string()
}

fn map_path() {
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "/home/u/proj/src/a.c"), Some(build("/run/l/remotes/m1", "proj/src/a.c")));
    // Not a prefix of a longer name, nor outside the folder
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "/home/user2/a.c"), None);
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "/usr/include/stdio.h"), None);
    assert_eq!(map("/home/u/", "/run/l/remotes/m1", "/home/u").as_deref(), Some("/run/l/remotes/m1"));
    // A machine seen from its root
    assert_eq!(map("/", "/run/l/remotes/m2", "/etc/hosts"), Some(build("/run/l/remotes/m2", "etc/hosts")));
    // Back slashes (the paths read on Windows)
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "\\home\\u\\x.c"), Some(build("/run/l/remotes/m1", "x.c")));
}

struct Seen {
    ready: Option<String>,
    out: Vec<u8>,
    status: c_int,
    error: Option<String>,
    done: bool,
    t: *const TaskRemote,
}

unsafe extern "C" fn on_ready(data: *mut c_void, dir: *const c_char) {
    // SAFETY: data is the Seen of run(); dir a C string
    unsafe { (*(data as *mut Seen)).ready = crate::support::borrowed(dir).map(str::to_string) };
}

unsafe extern "C" fn on_output(data: *mut c_void, bytes: *const c_char, len: usize) {
    // SAFETY: data is the Seen of run(); len bytes
    unsafe { (*(data as *mut Seen)).out.extend_from_slice(std::slice::from_raw_parts(bytes.cast(), len)) };
}

unsafe extern "C" fn on_done(data: *mut c_void, status: c_int, error: *const c_char) {
    // SAFETY: data is the Seen of run(); error NULL or a C string
    unsafe {
        let s = &mut *(data as *mut Seen);
        s.status = status;
        s.error = crate::support::borrowed(error).map(str::to_string);
        s.done = true;
    }
}

const FUNCS: TaskRemoteFuncs = TaskRemoteFuncs { ready: Some(on_ready), output: Some(on_output), done: Some(on_done) };

/// Start def; the Seen it reports to
fn start(def: *mut TaskDef) -> Box<Seen> {
    let mut s = Box::new(Seen { ready: None, out: Vec::new(), status: 0, error: None, done: false, t: null() });
    // SAFETY: a task (copied), the callbacks, the boxed Seen (kept until
    // seen_free())
    unsafe {
        s.t = task_remote_start(def, &FUNCS, (&mut *s as *mut Seen).cast());
        task_def_free(def);
    }
    s
}

fn done(s: &Seen) -> bool {
    // SAFETY: done is written by on_done on this thread
    unsafe { std::ptr::read_volatile(&s.done) }
}

/// Run argv in /virtual/t/sub (the folder sub of remote), until done; when
/// stop, stopped once it printed something
fn run(argv: &[&str], stop: bool) -> Box<Seen> {
    let s = start(new_def("t", argv, "/virtual/t/sub"));
    // SAFETY: the default context
    let timeout = unsafe { glib::ffi::g_timeout_add_seconds(20, Some(on_timeout), null_mut()) };
    let mut stopped = false;
    while !done(&s) {
        crate::support::iterate(true);
        if stop && !stopped && !s.out.is_empty() {
            // SAFETY: the running task
            unsafe { task_remote_stop(s.t, 0) };
            stopped = true;
        }
    }
    // SAFETY: the source added above, still there
    unsafe { glib::ffi::g_source_remove(timeout) };
    s
}

unsafe extern "C" fn on_timeout(_data: *mut c_void) -> glib::ffi::gboolean {
    panic!("the remote task did not end");
}

fn seen_free(s: Box<Seen>) {
    // SAFETY: the task of the Seen, not used after
    unsafe { task_remote_free(s.t) };
}

fn out(s: &Seen) -> String {
    String::from_utf8(s.out.clone()).unwrap()
}

fn run_case() {
    let s = run(&["sh", "-c", "echo building; printf 'src/a.c:3:4: error: boom\\n' >&2; exit 3"], false);
    assert!(s.error.is_none());
    let remote = REMOTE.with(|r| r.borrow().clone());
    let sub = build(&remote, "sub");
    assert_eq!(s.ready.as_deref(), Some(sub.as_str()));
    // Errors merged, the process number not shown
    assert_eq!(out(&s), "building\nsrc/a.c:3:4: error: boom\n");
    assert_eq!(s.status, 3);
    let file = cstr(&build(&sub, "src/a.c"));
    // SAFETY: the finished task, a C string; the path handed over
    let here = unsafe { owned(task_remote_local_path(s.t, file.as_ptr())) };
    assert_eq!(here.as_deref(), Some("/virtual/t/sub/src/a.c"));
    seen_free(s);
}

fn stop() {
    let start = Instant::now();
    let s = run(&["sh", "-c", "echo started; exec sleep 30"], true);
    assert_eq!(out(&s), "started\n");
    assert!(s.status != 0);
    assert!(start.elapsed() < Duration::from_secs(10));
    seen_free(s);
}

fn not_remote() {
    let s = start(new_def("t", &["true"], "/not/a/mount"));
    while !done(&s) {
        crate::support::iterate(true);
    }
    assert!(s.error.is_some());
    assert!(s.ready.is_none());
    seen_free(s);
}
