//! SSH sessions to remote machines through the OpenSSH client, or the libssh
//! link when it is in use (core/ssh_session.rs): the ssh command lines,
//! the OpenSSH master connection of a machine and the remote commands.

use crate::core::ssh_process::{Process, SshProcess, SshStreams};
pub use crate::core::ssh_target::SshTarget;
use crate::gettext::tr;
use crate::glib as g;
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CString};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

/// How a remote machine is reached
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Transport {
    Openssh,
    OpensshMux,
    Libssh,
}

/// SshArgvFlags
pub const SSH_ARGV_TTY: c_int = 1 << 0;
const SSH_ARGV_MASTER: c_int = 1 << 1;
pub const SSH_ARGV_NO_MUX: c_int = 1 << 2;

#[cfg(have_libssh)]
use super::ssh_link::{
    ssh_link_enabled, ssh_link_lookup, ssh_link_open_channel, ssh_link_open_channel_sync, ssh_link_set_enabled,
    ssh_link_unref, SshLink,
};
#[cfg(have_libssh)]
use super::ssh_link_exec::ssh_link_exec;
#[cfg(have_libssh)]
use super::ssh_relay::ssh_relay_argv;

#[cfg(windows)]
const SSH_DEFAULT_PROGRAM: &[u8] = b"ssh.exe";
#[cfg(not(windows))]
const SSH_DEFAULT_PROGRAM: &[u8] = b"ssh";

#[cfg(have_libssh)]
const CHANNEL_KIND_EXEC: c_int = 0;
#[cfg(have_libssh)]
const CHANNEL_KIND_SUBSYSTEM: c_int = 1;

/// Told, on the main thread, that a machine has no shared connection
pub type MasterMissingFunc = fn(&SshTarget);

struct Settings {
    program: Option<CString>,      // None: SSH_DEFAULT_PROGRAM
    envs: Vec<(Vec<u8>, CString)>, // set in every program started
    missing_func: Option<MasterMissingFunc>,
}

static SETTINGS: Mutex<Settings> = Mutex::new(Settings { program: None, envs: Vec::new(), missing_func: None });

fn settings() -> std::sync::MutexGuard<'static, Settings> {
    SETTINGS.lock().unwrap_or_else(|e| e.into_inner())
}

/// func is called when a command finds no shared connection to its machine
/// (None: nobody)
pub fn ssh_session_on_master_missing(func: Option<MasterMissingFunc>) {
    settings().missing_func = func;
}

/// The ssh program to run (None or "": "ssh" from the PATH)
pub fn ssh_session_set_program(prog: Option<&[u8]>) {
    settings().program = prog.map(g::until_nul).filter(|p| !p.is_empty()).map(g::cstring);
}

/// A variable set for the ssh programs started (None: unset)
pub fn ssh_session_set_env(name: &[u8], value: Option<&[u8]>) {
    let name = g::until_nul(name);
    let mut s = settings();
    s.envs.retain(|(n, _)| n.as_slice() != name);
    if let Some(v) = value {
        s.envs.push((name.to_vec(), g::cstring(v)));
    }
}

/// "user@host" of a target, or "host"
pub fn ssh_session_destination(t: &SshTarget) -> Vec<u8> {
    t.destination()
}

// ---------------------------------------------------------------------------
// Multiplexing: the sockets of the master connections
// ---------------------------------------------------------------------------

/// `<runtime>/ssh`, created 0700, or None
fn sockets_dir() -> Option<PathBuf> {
    let dir = crate::core::app_paths::app_runtime_path()?.join("ssh");
    (glib::mkdir_with_parents(&dir, 0o700) == 0).then_some(dir)
}

pub fn ssh_session_can_multiplex() -> bool {
    #[cfg(windows)]
    {
        false // the Windows OpenSSH client has no ControlMaster
    }
    #[cfg(not(windows))]
    {
        sockets_dir().is_some()
    }
}

pub fn ssh_session_shares_connection() -> bool {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        return true;
    }
    ssh_session_can_multiplex()
}

pub fn ssh_session_has_libssh() -> bool {
    cfg!(have_libssh)
}

pub fn ssh_session_choose_libssh(choice: c_int) {
    #[cfg(have_libssh)]
    ssh_link_set_enabled(choice);
    #[cfg(not(have_libssh))]
    let _ = choice;
}

/// How the commands reach a machine
pub fn ssh_session_transport() -> Transport {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        return Transport::Libssh;
    }
    if ssh_session_can_multiplex() {
        Transport::OpensshMux
    } else {
        Transport::Openssh
    }
}

/// The socket of the machine's master connection, None without multiplexing
pub fn ssh_session_control_path(t: &SshTarget) -> Option<PathBuf> {
    if t.host().is_empty() || !ssh_session_can_multiplex() {
        return None;
    }
    let mut key = t.destination();
    key.extend_from_slice(format!(":{}", t.real_port()).as_bytes());
    let sum = glib::compute_checksum_for_data(glib::ChecksumType::Sha1, &key)?;
    let sum = &sum[..16]; // short: a socket path has ~100 bytes at most
                          // One per process: an instance never uses (nor removes) another's
    #[cfg(unix)]
    let name = format!("{}-{sum}", std::process::id());
    #[cfg(not(unix))]
    let name = sum;
    Some(sockets_dir()?.join(name))
}

/// Remove the sockets of instances that ended; how many
pub fn ssh_session_cleanup_stale() -> c_uint {
    #[allow(unused_mut)]
    let mut removed = 0;
    #[cfg(unix)]
    {
        let Some(dir) = sockets_dir() else { return 0 };
        let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
        let me = std::process::id() as i64;
        for e in rd.flatten() {
            let name = g::path_bytes(e.file_name().as_ref()).into_owned();
            let (pid, used) = g::ascii_strtoll(&name);
            if pid <= 0 || name.get(used) != Some(&b'-') || pid == me {
                continue;
            }
            if nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as libc::pid_t), None)
                != Err(nix::errno::Errno::ESRCH)
            {
                continue; // still running
            }
            if std::fs::remove_file(e.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Command lines
// ---------------------------------------------------------------------------

/// "Name=value", the value in double quotes when it holds a space
fn option(name: &str, value: &[u8]) -> Vec<u8> {
    if value.iter().any(|&b| b == b' ' || b == b'\t') {
        [name.as_bytes(), b"=\"", value, b"\""].concat()
    } else {
        [name.as_bytes(), b"=", value].concat()
    }
}

fn options(t: &SshTarget, flags: c_int) -> Vec<Vec<u8>> {
    let mut opts: Vec<Vec<u8>> = Vec::new();
    if t.port() > 0 && t.port() != 22 {
        opts.push(format!("Port={}", t.port()).into_bytes());
    }
    if let Some(id) = t.identity_file() {
        opts.push(option("IdentityFile", id.to_bytes()));
    }
    for o in
        ["ServerAliveInterval=15", "ServerAliveCountMax=3", "ConnectTimeout=20", "StrictHostKeyChecking=accept-new"]
    {
        opts.push(o.as_bytes().to_vec());
    }
    let sock = if flags & SSH_ARGV_NO_MUX != 0 { None } else { ssh_session_control_path(t) };
    if let Some(sock) = sock {
        opts.push(option("ControlPath", &g::path_bytes(&sock)));
        if flags & SSH_ARGV_MASTER != 0 {
            opts.push(b"ControlMaster=yes".to_vec());
            opts.push(b"ControlPersist=no".to_vec());
        } else {
            opts.push(b"ControlMaster=no".to_vec()); // the master, or a connection of its own
            opts.push(b"BatchMode=yes".to_vec()); // never a prompt: the master logs in
        }
    }
    opts
}

/// Tell the application, on the main thread, that t has no shared
/// connection: it opens the master
fn report_missing(t: &SshTarget) {
    if settings().missing_func.is_none() {
        return;
    }
    let t = t.clone();
    // At once on the main thread, else queued there
    glib::MainContext::default().invoke(move || {
        let func = settings().missing_func;
        if let Some(f) = func {
            f(&t);
        }
    });
}

/// The words of the ssh command reaching t (SSH_ARGV_*); a command for the
/// machine may be added at the end
pub fn ssh_session_argv(t: &SshTarget, flags: c_int) -> Vec<Vec<u8>> {
    #[allow(unused_mut)]
    let mut force_batch = false;
    #[allow(unused_mut, unused_assignments)]
    let mut via_link = false;
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 && flags & SSH_ARGV_MASTER == 0 {
        via_link = true;
        // With a libssh link, SSH_ARGV_NO_MUX only skips the OpenSSH master:
        // interactive terminals also go through the relay (its per-channel
        // flow control keeps one slow terminal from stalling the link).
        if let Some(link) = Link::lookup(t) {
            // SAFETY: a live link
            if let Some(relay) = unsafe { ssh_relay_argv(link.0, flags & SSH_ARGV_TTY != 0) } {
                return relay;
            }
            // No relay (no runtime directory, missing console helper): ssh
            // then, never asking in background restart loops.
            if flags & SSH_ARGV_TTY == 0 {
                force_batch = true;
            }
        } else {
            report_missing(t);
            force_batch = true;
        }
    }
    if !via_link && flags & (SSH_ARGV_MASTER | SSH_ARGV_NO_MUX) == 0 && master_missing(t) {
        report_missing(t);
    }
    let mut argv: Vec<Vec<u8>> = Vec::new();
    argv.push(settings().program.as_ref().map_or(SSH_DEFAULT_PROGRAM.to_vec(), |p| p.as_bytes().to_vec()));
    let mut has_batch = false;
    for o in options(t, flags) {
        if o == b"BatchMode=yes" {
            has_batch = true;
        }
        argv.push(b"-o".to_vec());
        argv.push(o);
    }
    if force_batch && !has_batch {
        argv.push(b"-o".to_vec());
        argv.push(b"BatchMode=yes".to_vec());
    }
    if flags & SSH_ARGV_MASTER != 0 {
        // No -M: after "-o ControlMaster=yes" it turns it into "ask", a
        // confirmation for every command sent through the master
        argv.push(b"-N".to_vec());
    } else if flags & SSH_ARGV_TTY != 0 {
        argv.push(b"-t".to_vec());
    }
    argv.push(t.destination());
    argv
}

/// arg quoted for the remote shell (g_shell_quote())
pub fn ssh_session_quote(arg: &[u8]) -> Vec<u8> {
    let arg = g::until_nul(arg);
    let mut out = Vec::with_capacity(arg.len() + 2);
    out.push(b'\'');
    for &c in arg {
        if c == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(c);
        }
    }
    out.push(b'\'');
    out
}

/// A launcher of ssh programs. In the child: no controlling terminal (ssh
/// asks through SSH_ASKPASS, never on the terminal the application was
/// started from) and, on Linux, killed when the application ends (even by a
/// crash)
fn launcher(flags: gio::SubprocessFlags) -> gio::SubprocessLauncher {
    let l = gio::SubprocessLauncher::new(flags);
    for (name, value) in settings().envs.iter() {
        l.setenv(&*g::path_from_bytes(name), &*g::path_from_bytes(value.as_bytes()), true);
    }
    #[cfg(unix)]
    l.set_child_setup(|| {
        let _ = nix::unistd::setsid();
        #[cfg(target_os = "linux")]
        let _ = nix::sys::prctl::set_pdeathsig(nix::sys::signal::Signal::SIGTERM);
    });
    l
}

/// The ssh program of argv started with flags
pub fn ssh_session_run(argv: &[Vec<u8>], flags: gio::SubprocessFlags) -> Result<gio::Subprocess, glib::Error> {
    let words: Vec<_> = argv.iter().map(|w| g::path_from_bytes(w)).collect();
    let words: Vec<&std::ffi::OsStr> = words.iter().map(|w| w.as_os_str()).collect();
    launcher(flags).spawn(&words)
}

fn argv_with_command(t: &SshTarget, command: &[u8]) -> Vec<Vec<u8>> {
    let mut argv = ssh_session_argv(t, 0);
    argv.push(g::until_nul(command).to_vec());
    argv
}

/// What a process that failed wrote on its standard error, else a sentence
fn failure_text(err: &[u8], status: c_int) -> String {
    let said = String::from_utf8_lossy(err);
    let said = said.trim_matches(|c: char| u8::try_from(c).is_ok_and(g::is_space));
    if !said.is_empty() {
        said.to_owned()
    } else if status >= 0 {
        format!("ssh exited with status {status}")
    } else {
        "ssh could not run".to_owned()
    }
}

fn exit_status(p: &gio::Subprocess) -> c_int {
    if p.has_exited() {
        p.exit_status()
    } else {
        -1
    }
}

/// The error of a machine without an open connection
pub(crate) fn not_connected() -> glib::Error {
    glib::Error::new(
        gio::IOErrorEnum::NotConnected,
        &tr("the SSH connection to the machine is not open").to_string_lossy(),
    )
}

// ---------------------------------------------------------------------------
// Master connection
// ---------------------------------------------------------------------------

type MasterReady = Box<dyn FnOnce(bool, &[u8])>;

struct Master {
    process: Option<gio::Subprocess>,
    cancel: gio::Cancellable,
    socket: Option<PathBuf>, // None without multiplexing
    poll: Option<glib::SourceId>,
    up: bool,
    stopped: bool,
    ready: Option<MasterReady>, // None once called
}

/// The master connection of a machine, stopped when dropped
pub struct SshMaster(Rc<RefCell<Master>>);

fn master_report(m: &RefCell<Master>, ok: bool, text: &[u8]) {
    let ready = {
        let mut m = m.borrow_mut();
        m.up = ok;
        if m.stopped {
            None
        } else {
            m.ready.take()
        }
    };
    if let Some(f) = ready {
        f(ok, text);
    }
}

/// The socket appears once ssh is connected and authenticated
fn on_master_poll(m: &RefCell<Master>) -> glib::ControlFlow {
    if !m.borrow().socket.as_ref().is_some_and(|s| s.exists()) {
        return glib::ControlFlow::Continue;
    }
    m.borrow_mut().poll = None;
    master_report(m, true, b"");
    glib::ControlFlow::Break
}

fn on_master_exit(m: &RefCell<Master>, err: Result<Option<glib::Bytes>, glib::Error>) {
    let (status, no_socket) = {
        let mut m = m.borrow_mut();
        if m.stopped {
            return;
        }
        if let Some(id) = m.poll.take() {
            id.remove();
        }
        (if err.is_ok() { m.process.as_ref().map_or(-1, exit_status) } else { -1 }, m.socket.is_none())
    };
    if no_socket && status == 0 {
        master_report(m, true, b""); // the check without multiplexing
    } else {
        // failed, or the connection dropped
        let err = err.ok().flatten();
        master_report(m, false, failure_text(err.as_deref().unwrap_or_default(), status).as_bytes());
    }
}

impl SshMaster {
    /// Open the master connection of t; ready is called once from the main
    /// loop, with why when it failed, never after the master is dropped
    pub fn start(t: &SshTarget, ready: impl FnOnce(bool, &[u8]) + 'static) -> SshMaster {
        let socket = ssh_session_control_path(t);
        let argv = if let Some(s) = &socket {
            let _ = std::fs::remove_file(s); // left by an earlier master of this process
            ssh_session_argv(t, SSH_ARGV_MASTER)
        } else {
            let mut a = ssh_session_argv(t, SSH_ARGV_NO_MUX);
            a.push(b"exit 0".to_vec());
            a
        };
        let polled = socket.is_some();
        let cancel = gio::Cancellable::new();
        let m = Rc::new(RefCell::new(Master {
            process: None,
            cancel: cancel.clone(),
            socket,
            poll: None,
            up: false,
            stopped: false,
            ready: Some(Box::new(ready)),
        }));
        let flags =
            gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_PIPE;
        let m2 = Rc::clone(&m);
        match ssh_session_run(&argv, flags) {
            Err(e) => {
                // Reported from the main loop, as when ssh fails later
                glib::idle_add_local_once(move || master_report(&m2, false, e.message().as_bytes()));
            }
            Ok(p) => {
                // stdin closed at once (ssh -N reads none)
                let none = glib::Bytes::from_static(b"");
                p.communicate_async(Some(&none), Some(&cancel), move |res| {
                    on_master_exit(&m2, res.map(|(_, err)| err))
                });
                let mut st = m.borrow_mut();
                st.process = Some(p);
                if polled {
                    let m2 = Rc::clone(&m);
                    st.poll = Some(glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                        on_master_poll(&m2)
                    }));
                }
            }
        }
        SshMaster(m)
    }

    pub fn is_up(&self) -> bool {
        self.0.borrow().up
    }
}

impl Drop for SshMaster {
    fn drop(&mut self) {
        let cancel = {
            let mut m = self.0.borrow_mut();
            m.stopped = true;
            m.up = false;
            if let Some(id) = m.poll.take() {
                id.remove();
            }
            if let Some(p) = &m.process {
                #[cfg(unix)]
                p.send_signal(libc::SIGTERM); // ssh removes its socket
                #[cfg(not(unix))]
                p.force_exit();
            }
            if let Some(s) = &m.socket {
                let _ = std::fs::remove_file(s);
            }
            m.cancel.clone()
        };
        cancel.cancel();
    }
}

// ---------------------------------------------------------------------------
// Remote commands
// ---------------------------------------------------------------------------

/// A reference of a machine's link
#[cfg(have_libssh)]
struct Link(*mut SshLink);

// SAFETY: a link is reference-counted atomically and its calls take it from
// any thread
#[cfg(have_libssh)]
unsafe impl Send for Link {}

#[cfg(have_libssh)]
impl Link {
    /// The open link of a machine
    fn lookup(t: &SshTarget) -> Option<Link> {
        let link = ssh_link_lookup(t);
        (!link.is_null()).then_some(Link(link))
    }

    /// The machine's link, or the error (the application told) when it is
    /// not open: never an ssh program logging in by itself, once per command
    fn for_command(t: &SshTarget) -> Result<Link, glib::Error> {
        Link::lookup(t).ok_or_else(|| {
            report_missing(t);
            not_connected()
        })
    }

    /// Run command, input on its standard input: its exit status, output
    /// and error output
    fn exec(
        &self,
        command: &[u8],
        input: &[u8],
        cancel: Option<&gio::Cancellable>,
    ) -> Result<(c_int, Vec<u8>, Vec<u8>), glib::Error> {
        // SAFETY: a live link
        unsafe { ssh_link_exec(self.0, &g::cstring(command), input, cancel) }
    }

    /// A process of command on a channel of its own (not the main thread)
    fn spawn(&self, command: &[u8]) -> Result<Process, glib::Error> {
        use gtk4::glib::translate::from_glib_full;
        let command = g::cstring(command);
        let mut error: *mut glib::ffi::GError = std::ptr::null_mut();
        // SAFETY: a live link, a C string, a location; the channel (a
        // GIOStream) and the error are ours
        unsafe {
            let ch = ssh_link_open_channel_sync(
                self.0,
                CHANNEL_KIND_EXEC,
                command.as_ptr(),
                0,
                0,
                std::ptr::null_mut(),
                (&mut error as *mut *mut glib::ffi::GError).cast(),
            );
            if ch.is_null() {
                let e: Option<glib::Error> = from_glib_full(error);
                return Err(e.unwrap_or_else(|| glib::Error::new(gio::IOErrorEnum::Failed, "")));
            }
            Ok(SshProcess::of_channel(from_glib_full(ch.cast::<gio::ffi::GIOStream>())).into())
        }
    }

    /// The sftp subsystem on a channel of its own, at once: its streams wait
    /// for the channel to open (any thread)
    fn open_sftp(&self) -> Result<SshStreams, glib::Error> {
        use gtk4::glib::translate::from_glib_full;
        let mut error: *mut glib::ffi::GError = std::ptr::null_mut();
        // SAFETY: as spawn()
        unsafe {
            let ch = ssh_link_open_channel(
                self.0,
                CHANNEL_KIND_SUBSYSTEM,
                c"sftp".as_ptr(),
                0,
                0,
                (&mut error as *mut *mut glib::ffi::GError).cast(),
            );
            if ch.is_null() {
                let e: Option<glib::Error> = from_glib_full(error);
                return Err(e.unwrap_or_else(not_connected));
            }
            Ok(SshStreams::of_channel(from_glib_full(ch.cast::<gio::ffi::GIOStream>())))
        }
    }
}

#[cfg(have_libssh)]
impl Drop for Link {
    fn drop(&mut self) {
        // SAFETY: our reference
        unsafe { ssh_link_unref(self.0) };
    }
}

/// Whether t goes through a master that is not open
fn master_missing(t: &SshTarget) -> bool {
    ssh_session_control_path(t).is_some_and(|s| !s.exists())
}

/// command on t through its master (none: NOT_CONNECTED, no login of its
/// own, as ssh_exec_async())
fn spawn_command(t: &SshTarget, command: &[u8], flags: gio::SubprocessFlags) -> Result<gio::Subprocess, glib::Error> {
    if master_missing(t) {
        return Err(not_connected());
    }
    ssh_session_run(&argv_with_command(t, command), flags)
}

/// command started on t, its standard input and output as pipes (not on
/// the main thread with libssh)
pub fn ssh_spawn(t: &SshTarget, command: &[u8]) -> Result<Process, glib::Error> {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        if glib::MainContext::default().is_owner() {
            return Err(glib::Error::new(gio::IOErrorEnum::WouldBlock, "ssh_spawn() on the main thread"));
        }
        return Link::for_command(t)?.spawn(command);
    }
    let flags =
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
    Ok(SshProcess::of_subprocess(spawn_command(t, command, flags)?).into())
}

/// An sftp server on t, over its link or its master connection; an error
/// (the application told) when neither is open
pub(crate) fn ssh_open_sftp(t: &SshTarget) -> Result<SshStreams, glib::Error> {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        return Link::for_command(t)?.open_sftp();
    }
    let mut argv = ssh_session_argv(t, 0); // asks for the master when it is not open
    if master_missing(t) {
        return Err(not_connected());
    }
    argv.insert(argv.len() - 1, b"-s".to_vec()); // before the destination
    argv.push(b"sftp".to_vec());
    Ok(SshStreams::of_subprocess(ssh_session_run(&argv, all_pipes())?))
}

fn all_pipes() -> gio::SubprocessFlags {
    gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE
}

/// Run command on t and wait for it, input on its standard input (closed
/// at once without any): its output and exit status, or why ssh failed
pub fn ssh_exec_sync(
    t: &SshTarget,
    command: &[u8],
    input: Option<&glib::Bytes>,
    cancel: Option<&gio::Cancellable>,
) -> Result<(glib::Bytes, c_int), glib::Error> {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        let (status, out, _) = Link::for_command(t)?.exec(command, input.map_or(&[], |b| &b[..]), cancel)?;
        return Ok((glib::Bytes::from_owned(out), status));
    }
    let p = spawn_command(t, command, all_pipes())?;
    // A pipe needs its bytes, even none: stdin then closed at once
    let none = glib::Bytes::from_static(b"");
    match p.communicate(Some(input.unwrap_or(&none)), cancel) {
        Err(e) => {
            p.force_exit();
            Err(e)
        }
        Ok((out, err)) => {
            let status = exit_status(&p);
            if status == 255 || status < 0 {
                // ssh itself failed
                let why = failure_text(err.as_deref().unwrap_or_default(), status);
                return Err(glib::Error::new(gio::IOErrorEnum::Failed, &why));
            }
            Ok((out.unwrap_or(none), status))
        }
    }
}

/// What a command of ssh_exec_async() answered; out and err are cut at
/// their first NUL
#[derive(Debug, Default)]
pub struct SshReply {
    /// its exit status, -1 when it did not run
    pub status: c_int,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
    /// why it did not run
    pub error: Option<glib::Error>,
}

impl SshReply {
    fn new(res: Result<(c_int, &[u8], &[u8]), glib::Error>) -> SshReply {
        match res {
            Ok((status, out, err)) => {
                SshReply { status, out: g::until_nul(out).to_vec(), err: g::until_nul(err).to_vec(), error: None }
            }
            Err(e) => SshReply { status: -1, error: Some(e), ..SshReply::default() },
        }
    }
}

/// ssh_exec_async() on the link's exec channel, run by a worker thread
#[cfg(have_libssh)]
fn link_exec_async(
    link: Link,
    command: &[u8],
    input: &[u8],
    cancel: Option<&gio::Cancellable>,
    done: impl FnOnce(SshReply) + 'static,
) {
    let (command, input, cancel) = (command.to_vec(), input.to_vec(), cancel.cloned());
    let cancel2 = cancel.clone();
    let worker = gio::spawn_blocking(move || link.exec(&command, &input, cancel2.as_ref()));
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let mut res = worker.await.unwrap_or_else(|_| Err(glib::Error::new(gio::IOErrorEnum::Failed, "")));
        if let Some(Err(e)) = cancel.map(|c| c.set_error_if_cancelled()) {
            res = Err(e);
        }
        done(SshReply::new(match &res {
            Ok((status, out, err)) => Ok((*status, out, err)),
            Err(e) => Err(e.clone()),
        }));
    });
}

/// Run command on t, input on its standard input; done gets the reply from
/// the main loop, never before this returns
pub fn ssh_exec_async(
    t: &SshTarget,
    command: &[u8],
    input: &[u8],
    cancel: Option<&gio::Cancellable>,
    done: impl FnOnce(SshReply) + 'static,
) {
    let fail = |e: glib::Error, done: Box<dyn FnOnce(SshReply)>| {
        glib::idle_add_local_once(move || done(SshReply::new(Err(e))));
    };
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        match Link::for_command(t) {
            Ok(link) => link_exec_async(link, command, input, cancel, done),
            Err(e) => fail(e, Box::new(done)),
        }
        return;
    }
    let argv = argv_with_command(t, command); // asks for the master when it is not open
                                              // Not a connection of its own: one failed login a second (a command
                                              // read every second) would get the address banned (fail2ban)
    let started = if master_missing(t) { Err(not_connected()) } else { ssh_session_run(&argv, all_pipes()) };
    match started {
        Err(e) => fail(e, Box::new(done)),
        Ok(p) => {
            let p2 = p.clone();
            p.communicate_async(Some(&glib::Bytes::from(input)), cancel, move |res| {
                done(SshReply::new(match &res {
                    Ok((out, err)) => {
                        Ok((exit_status(&p2), out.as_deref().unwrap_or_default(), err.as_deref().unwrap_or_default()))
                    }
                    Err(e) => Err(e.clone()),
                }));
            });
        }
    }
}
