//! task_remote: the command line of a remote task and the paths it writes.

use crate::support::{cstr, setenv, tmp_dir, Suite};
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_shutdown, vfs_unmount};
use lookin::tasks::task_def::TaskDef;
use lookin::tasks::task_remote::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "task_remote",
    display: false,
    cases: &[
        ("run", run_case),
        ("stop", stop),
        ("dropped", dropped),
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
const HOST: &[u8] = b"task-remote-test-host";
const FAKE_SSH: &str = "#!/bin/sh\nfor last; do :; done\nexec /bin/sh -c \"$last\"\n";

fn target() -> SshTarget {
    SshTarget::new(HOST, None, 0, None)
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
    ssh_session_set_program(Some(program.to_bytes()));
    setenv("LOOKINFILES_SSH_LIBSSH", "0"); // the ssh program
    let runtime = tmp_dir("task-remote-run-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap()); // the sockets' folder
    let tmp = tmp_dir("task-remote-XXXXXX");
    // As pwd -P says it (links resolved)
    let remote = std::fs::canonicalize(&tmp).unwrap().to_str().unwrap().to_string();
    std::fs::create_dir(Path::new(&remote).join("sub")).unwrap();
    let t = target();
    let sock = ssh_session_control_path(&t).unwrap();
    std::fs::write(sock, "").unwrap();
    vfs_mount(b"/virtual/t", &t, Some(remote.as_bytes()));
    REMOTE.with(|x| *x.borrow_mut() = remote);
    DIRS.with(|d| *d.borrow_mut() = Some((tmp, runtime, tools)));
}

fn fini() {
    vfs_unmount(b"/virtual/t"); // the mount of init
    vfs_shutdown();
    if let Some((tmp, runtime, tools)) = DIRS.with(|d| d.borrow_mut().take()) {
        for d in [tmp, runtime, tools] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

fn new_def(label: &str, argv: &[&str], dir: &str) -> TaskDef {
    TaskDef::new(label.as_bytes(), argv, dir.as_bytes())
}

fn line_of(def: &TaskDef) -> String {
    String::from_utf8(task_remote_command_line(def)).unwrap()
}

fn command_line() {
    let mut def = new_def("make -j4", &["make", "-j4", "it's"], "/mnt/m");
    assert_eq!(line_of(&def), "exec 2>&1; echo \"@@lookinfiles-task $$\"; exec 'make' '-j4' 'it'\\''s'");

    def.env = vec![c"CC=clang".into()];
    def.shell = true;
    def.detail = Some(c"./run.sh && echo ok".into());
    assert_eq!(
        line_of(&def),
        "exec 2>&1; echo \"@@lookinfiles-task $$\"; exec env 'CC=clang' sh -c './run.sh && echo ok'"
    );
}

fn parse_pid(line: &str) -> c_int {
    task_remote_parse_pid(line.as_bytes())
}

fn pid() {
    assert_eq!(parse_pid("@@lookinfiles-task 4242"), 4242);
    assert_eq!(parse_pid("@@lookinfiles-task 0"), 0);
    assert_eq!(parse_pid("make: Entering directory"), 0);
    assert_eq!(parse_pid(""), 0);
}

fn map(root: &str, mount: &str, path: &str) -> Option<String> {
    task_remote_map_path(root.as_bytes(), mount.as_bytes(), path.as_bytes()).map(|p| String::from_utf8(p).unwrap())
}

fn build(a: &str, b: &str) -> String {
    Path::new(a).join(b).to_str().unwrap().to_string()
}

fn map_path() {
    assert_eq!(
        map("/home/u", "/run/l/remotes/m1", "/home/u/proj/src/a.c"),
        Some(build("/run/l/remotes/m1", "proj/src/a.c"))
    );
    // Not a prefix of a longer name, nor outside the folder
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "/home/user2/a.c"), None);
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "/usr/include/stdio.h"), None);
    assert_eq!(map("/home/u/", "/run/l/remotes/m1", "/home/u").as_deref(), Some("/run/l/remotes/m1"));
    // A machine seen from its root
    assert_eq!(map("/", "/run/l/remotes/m2", "/etc/hosts"), Some(build("/run/l/remotes/m2", "etc/hosts")));
    // Back slashes (the paths read on Windows)
    assert_eq!(map("/home/u", "/run/l/remotes/m1", "\\home\\u\\x.c"), Some(build("/run/l/remotes/m1", "x.c")));
}

/// What a task told
#[derive(Default)]
struct Told {
    ready: Option<String>,
    out: Vec<u8>,
    status: c_int,
    error: Option<String>,
    done: bool,
}

struct Seen {
    told: Rc<RefCell<Told>>,
    t: TaskRemote,
}

/// Start def; the Seen it reports to
fn start(def: TaskDef) -> Seen {
    let told = Rc::new(RefCell::new(Told::default()));
    let to = told.clone();
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).unwrap();
    let t = TaskRemote::start(&def, move |event| {
        let mut told = to.borrow_mut();
        assert!(!told.done); // Done is the last call
        match event {
            TaskRemoteEvent::Ready(dir) => told.ready = Some(text(dir)),
            TaskRemoteEvent::Output(bytes) => told.out.extend_from_slice(bytes),
            TaskRemoteEvent::Done(status, error) => {
                told.status = status;
                told.error = error.map(text);
                told.done = true;
            }
        }
    });
    Seen { told, t }
}

/// Run the main loop until end, 20 s at most
fn wait_for(mut end: impl FnMut() -> bool) {
    let limit = glib::timeout_add_seconds_local(20, || panic!("the remote task did not end"));
    while !end() {
        crate::support::iterate(true);
    }
    limit.remove();
}

/// Run argv in /virtual/t/sub (the folder sub of remote), until done; when
/// stop, stopped once it printed something
fn run(argv: &[&str], stop: bool) -> Seen {
    let s = start(new_def("t", argv, "/virtual/t/sub"));
    let mut stopped = false;
    wait_for(|| {
        if stop && !stopped && !s.told.borrow().out.is_empty() {
            s.t.stop(false);
            stopped = true;
        }
        s.told.borrow().done
    });
    s
}

fn out(s: &Seen) -> String {
    String::from_utf8(s.told.borrow().out.clone()).unwrap()
}

fn run_case() {
    let s = run(&["sh", "-c", "echo building; printf 'src/a.c:3:4: error: boom\\n' >&2; exit 3"], false);
    assert!(s.told.borrow().error.is_none());
    let remote = REMOTE.with(|r| r.borrow().clone());
    let sub = build(&remote, "sub");
    assert_eq!(s.told.borrow().ready.as_deref(), Some(sub.as_str()));
    // Errors merged, the process number not shown
    assert_eq!(out(&s), "building\nsrc/a.c:3:4: error: boom\n");
    assert_eq!(s.told.borrow().status, 3);
    let here = s.t.local_path(build(&sub, "src/a.c").as_bytes());
    assert_eq!(here.as_deref(), Some(&b"/virtual/t/sub/src/a.c"[..]));
}

fn stop() {
    let start = Instant::now();
    let s = run(&["sh", "-c", "echo started; exec sleep 30"], true);
    assert_eq!(out(&s), "started\n");
    assert!(s.told.borrow().status != 0);
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// Dropped while it runs: killed, its handler dropped, no call after
fn dropped() {
    let s = start(new_def("t", &["sh", "-c", "echo $$; exec sleep 30"], "/virtual/t/sub"));
    wait_for(|| out(&s).ends_with('\n'));
    let pid = out(&s).trim().to_string();
    let Seen { told, t } = s;
    drop(t);
    assert_eq!(Rc::strong_count(&told), 1);
    wait_for(|| {
        std::thread::sleep(Duration::from_millis(5));
        glib::idle_add_local_once(|| ()); // iterate() returns
                                          // Gone, or a zombie nobody waited for yet
        std::fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |s| s.contains(") Z "))
    });
    assert!(!told.borrow().done);
}

fn not_remote() {
    let s = start(new_def("t", &["true"], "/not/a/mount"));
    wait_for(|| s.told.borrow().done);
    assert!(s.told.borrow().error.is_some());
    assert!(s.told.borrow().ready.is_none());
}
