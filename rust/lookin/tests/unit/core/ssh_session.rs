//! ssh_session: ssh command lines, the master connection and remote
//! commands, run with a fake ssh (a shell script); and ssh_process on a
//! subprocess.

use crate::support::{setenv, tmp_dir, unsetenv, Suite};
use gtk4::prelude::*;
use lookin::core::ssh_process::{Process, SshProcess};
use lookin::core::ssh_session::SshArgv;
use lookin::core::ssh_session::Transport;
use lookin::core::ssh_session::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::rc::Rc;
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

// SshArgvFlags and SshTransport of core/ssh_session.rs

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
    ssh_session_set_program(fake.to_str().map(str::as_bytes));
    *TMP_DIR.lock().unwrap() = Some(dir);
}

fn fini() {
    if let Some(dir) = TMP_DIR.lock().unwrap().take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn target(host: &str, user: Option<&str>, port: c_int, identity: Option<&str>) -> SshTarget {
    SshTarget::new(host.as_bytes(), user.map(str::as_bytes), port, identity.map(str::as_bytes))
}

fn argv_of(t: &SshTarget, flags: SshArgv) -> Vec<String> {
    t.argv(flags).into_iter().map(|a| String::from_utf8(a).unwrap()).collect()
}

fn has_arg(argv: &[String], arg: &str) -> bool {
    argv.iter().any(|a| a == arg)
}

fn has_prefix_arg(argv: &[String], prefix: &str) -> bool {
    argv.iter().any(|a| a.starts_with(prefix))
}

fn control_path_of(t: &SshTarget) -> PathBuf {
    t.control_path().unwrap()
}

fn argv() {
    let t = target("srv", Some("me"), 2222, Some("/keys/id rsa"));
    assert_eq!(t.destination(), b"me@srv");
    let bare = target("srv", Some(""), 0, None);
    assert_eq!(bare.destination(), b"srv");

    let argv = argv_of(&t, SshArgv::empty());
    assert_eq!(argv.last().unwrap(), "me@srv");
    assert!(has_arg(&argv, "Port=2222"));
    assert!(has_arg(&argv, "IdentityFile=\"/keys/id rsa\""));
    assert!(!has_prefix_arg(&argv, "StrictHostKeyChecking")); // ssh asks, or the user's configuration
    assert!(has_prefix_arg(&argv, "ControlPath="));
    assert!(has_arg(&argv, "ControlMaster=no"));
    assert!(has_arg(&argv, "BatchMode=yes"));
    assert!(!has_arg(&argv, "-t"));

    let argv = argv_of(&bare, SshArgv::TTY | SshArgv::NO_MUX);
    assert!(has_arg(&argv, "-t"));
    assert!(!has_prefix_arg(&argv, "Port="));
    assert!(!has_prefix_arg(&argv, "IdentityFile="));
    assert!(!has_prefix_arg(&argv, "ControlPath="));

    let argv = argv_of(&t, SshArgv::MASTER);
    assert!(!has_arg(&argv, "BatchMode=yes")); // the master may ask
    assert!(!has_arg(&argv, "-M")); // -M after ControlMaster=yes means "ask"
    assert!(has_arg(&argv, "-N"));
    assert!(has_arg(&argv, "ControlMaster=yes"));

    let q = ssh_session_quote(b"it's");
    assert_eq!(q, b"'it'\\''s'");
    // No backslash inside the quotes, where fish reads \\' as a quote
    assert_eq!(ssh_session_quote(b"x\\';id;#"), b"'x'\\\\''\\'';id;#'");
}

static MISSING: Mutex<(u32, Option<String>)> = Mutex::new((0, None));

fn on_missing(t: &SshTarget) {
    let mut m = MISSING.lock().unwrap();
    m.0 += 1;
    m.1 = Some(String::from_utf8(t.host().to_vec()).unwrap());
}

fn missing_calls() -> u32 {
    MISSING.lock().unwrap().0
}

/// A command through a master that is not open asks the application for it;
/// the master itself, sshfs and terminals (NO_MUX) do not
fn master_missing() {
    ssh_session_on_master_missing(Some(on_missing));
    let t = target("lonely", None, 0, None);
    MISSING.lock().unwrap().0 = 0;
    argv_of(&t, SshArgv::empty());
    assert_eq!(missing_calls(), 1);
    assert_eq!(MISSING.lock().unwrap().1.as_deref(), Some("lonely"));
    argv_of(&t, SshArgv::MASTER);
    argv_of(&t, SshArgv::NO_MUX | SshArgv::TTY);
    assert_eq!(missing_calls(), 1);
    let sock = control_path_of(&t);
    std::fs::write(&sock, "").unwrap(); // open now
    argv_of(&t, SshArgv::empty());
    assert_eq!(missing_calls(), 1);
    let _ = std::fs::remove_file(&sock);
    ssh_session_on_master_missing(None);
    MISSING.lock().unwrap().1 = None;
}

fn control_path() {
    assert!(ssh_session_can_multiplex());
    let a = target("srv", Some("me"), 0, None);
    let b = target("srv", Some("me"), 22, None);
    let c = target("srv", Some("me"), 2222, None);
    let pa = control_path_of(&a);
    let pb = control_path_of(&b);
    let pc = control_path_of(&c);
    assert_eq!(pa, pb); // 0 is port 22
    assert_ne!(pa, pc);
    assert!(pa.starts_with(tmp()));
    let base = pa.file_name().unwrap().to_str().unwrap();
    assert!(base.starts_with(&format!("{}-", std::process::id())));
    assert!(pa.as_os_str().len() < 100);

    // A socket of a process gone is removed, ours stays
    let dir = pa.parent().unwrap();
    let stale = dir.join("2147483600-0123456789abcdef");
    std::fs::write(&stale, "").unwrap();
    std::fs::write(&pa, "").unwrap();
    assert_eq!(ssh_session_cleanup_stale(), 1);
    assert!(!stale.exists());
    assert!(pa.exists());
    let _ = std::fs::remove_file(&pa);
}

/// Run the main loop until slot is filled: its value
fn wait_for<T>(slot: &Rc<RefCell<Option<T>>>) -> T {
    while slot.borrow().is_none() {
        crate::support::iterate(true);
    }
    slot.take().unwrap()
}

fn exec_async(t: &SshTarget, cmd: &str, input: &str) -> SshReply {
    let slot = Rc::new(RefCell::new(None));
    let s = slot.clone();
    t.exec_async(cmd.as_bytes(), input.as_bytes(), None, move |r| {
        s.replace(Some(r));
    });
    assert!(slot.borrow().is_none()); // never before it returns
    wait_for(&slot)
}

fn set_env(name: &str, value: Option<&str>) {
    ssh_session_set_env(name.as_bytes(), value.map(str::as_bytes));
}

fn exec() {
    set_env("FOO", Some("bar"));
    let t = target("srv", Some("me"), 0, None);
    // No master open: fails at once, ssh not run
    let r = exec_async(&t, "true", "");
    assert_eq!(r.status, -1);
    assert_eq!(r.out, b"");
    assert!(r.error.unwrap().matches(gio::IOErrorEnum::NotConnected));

    let sock = control_path_of(&t); // the master is open
    std::fs::write(&sock, "").unwrap();
    let r = exec_async(&t, "cat /proc/stat", "input");
    assert_eq!(r.status, 0);
    assert_eq!(r.out, b"me@srv|cat /proc/stat|bar|input");
    set_env("FOO", None);

    let bad = target("fail", None, 0, None);
    let bad_sock = control_path_of(&bad);
    std::fs::write(&bad_sock, "").unwrap();
    let r = exec_async(&bad, "true", "");
    assert_eq!(r.status, 255);
    assert!(String::from_utf8(r.err).unwrap().contains("Permission denied"));

    // The same, waiting (worker threads): stdin closed at once
    let (out, status) = t.exec_sync(b"ls", None, None).unwrap();
    assert_eq!(status, 0);
    assert_eq!(&out[..], b"me@srv|ls||"); // no input
    let error = bad.exec_sync(b"true", None, None).unwrap_err();
    assert_eq!(error.message(), "Permission denied (publickey)."); // stripped

    let _ = std::fs::remove_file(&sock);
    let _ = std::fs::remove_file(&bad_sock);
}

/// The calls of a master's ready(): ok and the text
type Calls = Rc<RefCell<Vec<(bool, String)>>>;

fn master_start(t: &SshTarget) -> (SshMaster, Calls) {
    let calls = Calls::default();
    let c = calls.clone();
    let m = SshMaster::start(t, move |ok, text| c.borrow_mut().push((ok, String::from_utf8(text.to_vec()).unwrap())));
    assert!(calls.borrow().is_empty()); // from the main loop
    while calls.borrow().is_empty() {
        crate::support::iterate(true);
    }
    (m, calls)
}

fn master() {
    let t = target("srv", Some("me"), 0, None);
    let (m, calls) = master_start(&t);
    assert_eq!(*calls.borrow(), [(true, String::new())]);
    assert!(m.is_up());
    let sock = control_path_of(&t);
    assert!(sock.exists());
    drop(m);
    assert!(!sock.exists());
    // The process wait ends after the stop: no call
    for _ in 0..50 {
        crate::support::iterate(false);
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    while crate::support::iterate(false) {}
    assert_eq!(calls.borrow().len(), 1);

    let (m, calls) = master_start(&target("fail", None, 0, None));
    assert_eq!(*calls.borrow(), [(false, "Permission denied (publickey).".to_owned())]);
    assert!(!m.is_up());
    drop(m);

    // Dropped before it is ready: no call
    let called = Rc::new(RefCell::new(false));
    let c = called.clone();
    drop(SshMaster::start(&t, move |_, _| *c.borrow_mut() = true));
    std::thread::sleep(std::time::Duration::from_millis(100));
    while crate::support::iterate(false) {}
    assert!(!*called.borrow());

    // ssh missing
    ssh_session_set_program(Some(b"/nonexistent/ssh"));
    let (_m, calls) = master_start(&t);
    assert!(!calls.borrow()[0].0);
    assert!(!calls.borrow()[0].1.is_empty());
}

fn transport() {
    let saved = std::env::var("LOOKINFILES_SSH_LIBSSH").ok();
    unsetenv("LOOKINFILES_SSH_LIBSSH");
    assert_eq!(ssh_session_transport(), Transport::OpensshMux);
    #[cfg(have_libssh)]
    {
        setenv("LOOKINFILES_SSH_LIBSSH", "1");
        assert_eq!(ssh_session_transport(), Transport::Libssh);
        setenv("LOOKINFILES_SSH_LIBSSH", "0");
        assert_eq!(ssh_session_transport(), Transport::OpensshMux);
        // The Preferences choice: used when the variable is not set
        ssh_session_choose_libssh(1);
        assert_eq!(ssh_session_transport(), Transport::OpensshMux); // the variable wins
        unsetenv("LOOKINFILES_SSH_LIBSSH");
        assert_eq!(ssh_session_transport(), Transport::Libssh);
        ssh_session_choose_libssh(0);
        assert_eq!(ssh_session_transport(), Transport::OpensshMux);
        ssh_session_choose_libssh(-1); // the default: the ssh program here
        assert_eq!(ssh_session_transport(), Transport::OpensshMux);
    }
    #[cfg(not(have_libssh))]
    {
        ssh_session_choose_libssh(1); // no libssh: no effect
        assert_eq!(ssh_session_transport(), Transport::OpensshMux);
        ssh_session_choose_libssh(-1);
    }
    match saved {
        Some(v) => setenv("LOOKINFILES_SSH_LIBSSH", &v),
        None => unsetenv("LOOKINFILES_SSH_LIBSSH"),
    }
}

const NO: Option<&gio::Cancellable> = None;

fn sh(script: &str) -> gio::Subprocess {
    let flags =
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
    gio::Subprocess::newv(&["sh".as_ref(), "-c".as_ref(), script.as_ref()], flags).unwrap()
}

fn process_of(p: &gio::Subprocess) -> Process {
    SshProcess::of_subprocess(p.clone()).into()
}

/// An SshProcess over a subprocess: its pipes, its status, a stop
fn process() {
    let sp = sh("cat; exit 3");
    let mut p = process_of(&sp);
    assert_eq!(p.try_stdin(), sp.stdin_pipe());
    assert_eq!(p.try_stdout(), sp.stdout_pipe());
    p.stdin().write_all(b"ping", NO).unwrap();
    p.stdin().close(NO).unwrap();
    let mut buf = [0u8; 16];
    let (n, _) = p.stdout().read_all(&mut buf[..], NO).unwrap();
    assert_eq!(&buf[..n], b"ping");
    assert_eq!(p.wait(), 3);

    // Killed: no exit status
    let mut p = process_of(&sh("exec sleep 30"));
    p.force_exit();
    assert_eq!(p.wait(), -1);

    // Stopped by another thread while waited for
    let mut p = process_of(&sh("exec sleep 30"));
    let stopper = p.stopper();
    let t = std::thread::spawn(move || stopper.stop());
    assert_eq!(p.wait(), -1);
    t.join().unwrap();

    // Dropped while running: stopped
    let left = sh("exec sleep 30");
    drop(process_of(&left));
    left.wait(NO).unwrap();
    assert!(left.has_signaled());
}
