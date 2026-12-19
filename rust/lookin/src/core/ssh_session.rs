//! SSH sessions to remote machines through the OpenSSH client, or the libssh
//! link when it is in use (core/ssh_session.rs): the ssh command lines,
//! the OpenSSH master connection of a machine and the remote commands.

use crate::gettext::tr;
use crate::glib::{self, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::Mutex;

/// SshArgvFlags
pub const SSH_ARGV_TTY: c_int = 1;
pub const SSH_ARGV_NO_MUX: c_int = 4;

/// SshTransport
pub const SSH_TRANSPORT_LIBSSH: c_int = 2;

#[cfg(have_libssh)]
use super::ssh_link::{ssh_link_enabled, ssh_link_lookup, ssh_link_open_channel_sync, ssh_link_set_enabled, ssh_link_unref, SshLink};
#[cfg(have_libssh)]
use super::ssh_relay::ssh_relay_argv;
use crate::core::ssh_process::ssh_process_new_subprocess;
#[cfg(have_libssh)]
use crate::core::ssh_link_exec::ssh_link_exec;
#[cfg(have_libssh)]
use crate::core::ssh_process::ssh_process_new_channel;

#[cfg(windows)]
const SSH_DEFAULT_PROGRAM: &[u8] = b"ssh.exe";
#[cfg(not(windows))]
const SSH_DEFAULT_PROGRAM: &[u8] = b"ssh";

// SshArgvFlags
const ARGV_TTY: c_int = 1 << 0;
const ARGV_MASTER: c_int = 1 << 1;
const ARGV_NO_MUX: c_int = 1 << 2;

// SshTransport
const TRANSPORT_OPENSSH: c_int = 0;
const TRANSPORT_OPENSSH_MUX: c_int = 1;
#[cfg(have_libssh)]
const TRANSPORT_LIBSSH: c_int = 2;

// GSubprocessFlags
const STDIN_PIPE: c_int = 1;
const STDOUT_PIPE: c_int = 4;
const STDOUT_SILENCE: c_int = 8;
const STDERR_PIPE: c_int = 16;
const STDERR_SILENCE: c_int = 32;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_CONNECTED as IO_ERROR_NOT_CONNECTED;
#[cfg(have_libssh)]
use gtk4::gio::ffi::G_IO_ERROR_WOULD_BLOCK as IO_ERROR_WOULD_BLOCK;

use gtk4::glib::ffi::G_CHECKSUM_SHA1 as CHECKSUM_SHA1;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
#[cfg(have_libssh)]
const CHANNEL_KIND_EXEC: c_int = 0;

/// SshTarget (ssh_target.h)
#[repr(C)]
pub struct SshTarget {
    pub host: *const c_char,
    pub user: *const c_char,
    pub port: c_int,
    pub identity_file: *const c_char,
}

type GError = c_void;
type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;
#[cfg(have_libssh)]
type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
/// As the other modules declare g_subprocess_communicate_async()
type Ready = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
type SshMasterMissingFunc = Option<unsafe extern "C" fn(*const SshTarget, *mut c_void)>;
type SshMasterFunc = Option<unsafe extern "C" fn(*mut SshMaster, Gboolean, *const c_char, *mut c_void)>;
type SshExecFunc = Option<unsafe extern "C" fn(c_int, *const c_char, *const c_char, *const GError, *mut c_void)>;
#[cfg(have_libssh)]
type TaskThreadFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_remove(filename: *const c_char) -> c_int;
    fn g_compute_checksum_for_string(kind: c_int, s: *const c_char, length: isize) -> *mut c_char;
    fn g_main_context_invoke(context: *mut c_void, function: SourceFunc, data: *mut c_void);
    fn g_idle_add(function: SourceFunc, data: *mut c_void) -> c_uint;
    fn g_timeout_add(interval: c_uint, function: SourceFunc, data: *mut c_void) -> c_uint;
    fn g_source_remove(tag: c_uint) -> Gboolean;
    fn g_cancellable_new() -> *mut c_void;
    fn g_cancellable_cancel(cancellable: *mut c_void);
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(err: *mut *mut GError, domain: u32, code: c_int, message: *const c_char);
    fn g_clear_error(err: *mut *mut GError);
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_ptr_array_unref(array: *mut GPtrArray);
    fn g_subprocess_launcher_new(flags: c_int) -> *mut c_void;
    fn g_subprocess_launcher_setenv(launcher: *mut c_void, variable: *const c_char, value: *const c_char, overwrite: Gboolean);
    #[cfg(unix)]
    fn g_subprocess_launcher_set_child_setup(launcher: *mut c_void, func: unsafe extern "C" fn(*mut c_void), data: *mut c_void, destroy: *mut c_void);
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut GError) -> *mut c_void;
    fn g_subprocess_communicate(p: *mut c_void, stdin_buf: *mut c_void, cancellable: *mut c_void, stdout_buf: *mut *mut c_void, stderr_buf: *mut *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_subprocess_communicate_async(p: *mut c_void, stdin_buf: *mut c_void, cancellable: *mut c_void, callback: Ready, data: *mut c_void);
    fn g_subprocess_communicate_finish(p: *mut c_void, result: *mut c_void, stdout_buf: *mut *mut c_void, stderr_buf: *mut *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_subprocess_get_if_exited(p: *mut c_void) -> Gboolean;
    fn g_subprocess_get_exit_status(p: *mut c_void) -> c_int;
    #[cfg(unix)]
    fn g_subprocess_send_signal(p: *mut c_void, signal_num: c_int);
    fn g_subprocess_force_exit(p: *mut c_void);
    #[cfg(have_libssh)]
    fn g_main_context_is_owner(context: *mut c_void) -> Gboolean;
    #[cfg(have_libssh)]
    fn g_main_context_default() -> *mut c_void;
    #[cfg(have_libssh)]
    fn g_task_new(source: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void) -> *mut c_void;
    #[cfg(have_libssh)]
    fn g_task_set_task_data(task: *mut c_void, data: *mut c_void, destroy: Option<unsafe extern "C" fn(*mut c_void)>);
    #[cfg(have_libssh)]
    fn g_task_get_task_data(task: *mut c_void) -> *mut c_void;
    #[cfg(have_libssh)]
    fn g_task_run_in_thread(task: *mut c_void, func: TaskThreadFunc);
    #[cfg(have_libssh)]
    fn g_task_return_boolean(task: *mut c_void, result: Gboolean);
    #[cfg(have_libssh)]
    fn g_task_return_error(task: *mut c_void, error: *mut GError);
    #[cfg(have_libssh)]
    fn g_task_propagate_boolean(task: *mut c_void, error: *mut *mut GError) -> Gboolean;
}

struct Settings {
    program: Option<CString>,       // None: SSH_DEFAULT_PROGRAM
    envs: Vec<(Vec<u8>, CString)>, // set in every program started
    missing_func: SshMasterMissingFunc,
    missing_data: usize,
}

static SETTINGS: Mutex<Settings> = Mutex::new(Settings { program: None, envs: Vec::new(), missing_func: None, missing_data: 0 });

fn settings() -> std::sync::MutexGuard<'static, Settings> {
    SETTINGS.lock().unwrap_or_else(|e| e.into_inner())
}

fn missing() -> (SshMasterMissingFunc, *mut c_void) {
    let s = settings();
    (s.missing_func, s.missing_data as *mut c_void)
}

/// # Safety
/// `func` NULL or a function, called on the main thread with `data`.
pub unsafe extern "C" fn ssh_session_on_master_missing(func: SshMasterMissingFunc, data: *mut c_void) {
    let mut s = settings();
    s.missing_func = func;
    s.missing_data = data as usize;
}

/// The ssh program to run (None or "": "ssh" from the PATH)
pub fn ssh_session_set_program(prog: Option<&[u8]>) {
    settings().program = prog.map(glib::until_nul).filter(|p| !p.is_empty()).map(glib::cstring);
}

/// A variable set for the ssh programs started (None: unset)
pub fn ssh_session_set_env(name: &[u8], value: Option<&[u8]>) {
    let name = glib::until_nul(name);
    let mut s = settings();
    s.envs.retain(|(n, _)| n.as_slice() != name);
    if let Some(v) = value {
        s.envs.push((name.to_vec(), glib::cstring(v)));
    }
}

unsafe fn text<'a>(p: *const c_char) -> Option<&'a [u8]> {
    glib::cstr(p).filter(|s| !s.is_empty())
}

unsafe fn destination(t: *const SshTarget) -> Vec<u8> {
    if t.is_null() || (*t).host.is_null() {
        return Vec::new();
    }
    let host = glib::cstr((*t).host).unwrap_or_default();
    match text((*t).user) {
        Some(u) => [u, b"@", host].concat(),
        None => host.to_vec(),
    }
}

/// # Safety
/// `t` NULL or a target.
pub unsafe extern "C" fn ssh_session_destination(t: *const SshTarget) -> *mut c_char {
    glib::strdup(&destination(t))
}

// ---------------------------------------------------------------------------
// Multiplexing: the sockets of the master connections
// ---------------------------------------------------------------------------

unsafe fn take(p: *mut c_char) -> Vec<u8> {
    glib::take(p).unwrap_or_default()
}

/// `<runtime>/ssh`, created 0700, or None
unsafe fn sockets_dir() -> Option<CString> {
    let runtime = crate::core::app_paths::app_runtime_path().map_or(std::ptr::null_mut(), |p| crate::glib::strdup(&crate::glib::path_bytes(&p)));
    if runtime.is_null() {
        return None;
    }
    let dir = glib::cstring(&take(g_build_filename(runtime, c"ssh".as_ptr(), std::ptr::null::<c_char>())));
    glib::g_free(runtime.cast());
    if g_mkdir_with_parents(dir.as_ptr(), 0o700) != 0 {
        return None;
    }
    Some(dir)
}

pub fn ssh_session_can_multiplex() -> bool {
    #[cfg(windows)]
    {
        false // the Windows OpenSSH client has no ControlMaster
    }
    #[cfg(not(windows))]
    {
        // SAFETY: no arguments
        unsafe { sockets_dir() }.is_some()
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

/// How the commands reach a machine: SSH_TRANSPORT_*
pub fn ssh_session_transport() -> c_int {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        return TRANSPORT_LIBSSH;
    }
    if ssh_session_can_multiplex() {
        TRANSPORT_OPENSSH_MUX
    } else {
        TRANSPORT_OPENSSH
    }
}

unsafe fn control_path(t: *const SshTarget) -> Option<CString> {
    if t.is_null() || (*t).host.is_null() || !ssh_session_can_multiplex() {
        return None;
    }
    let dir = sockets_dir()?;
    let mut key = destination(t);
    key.extend_from_slice(format!(":{}", if (*t).port > 0 { (*t).port } else { 22 }).as_bytes());
    let keyc = glib::cstring(&key);
    let mut sum = take(g_compute_checksum_for_string(CHECKSUM_SHA1, keyc.as_ptr(), -1));
    sum.truncate(16); // short: a socket path has ~100 bytes at most
    // One per process: an instance never uses (nor removes) another's
    #[cfg(unix)]
    let name = [format!("{}-", std::process::id()).as_bytes(), &sum].concat();
    #[cfg(not(unix))]
    let name = sum;
    let namec = glib::cstring(&name);
    Some(glib::cstring(&take(g_build_filename(dir.as_ptr(), namec.as_ptr(), std::ptr::null::<c_char>()))))
}

/// # Safety
/// `t` NULL or a target.
pub unsafe extern "C" fn ssh_session_control_path(t: *const SshTarget) -> *mut c_char {
    control_path(t).map_or(null_mut(), |p| glib::strdup(p.as_bytes()))
}

/// Remove the sockets of instances that ended; how many
pub fn ssh_session_cleanup_stale() -> c_uint {
    #[allow(unused_mut)]
    let mut removed = 0;
    #[cfg(unix)]
    // SAFETY: plain calls on our own folder
    unsafe {
        let Some(dir) = sockets_dir() else { return 0 };
        let Ok(rd) = std::fs::read_dir(glib::path_from_bytes(dir.as_bytes())) else { return 0 };
        let me = std::process::id() as i64;
        for e in rd.flatten() {
            let name = glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned();
            let (pid, used) = glib::ascii_strtoll(&name);
            if pid <= 0 || name.get(used) != Some(&b'-') || pid == me {
                continue;
            }
            if nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid as libc::pid_t), None) != Err(nix::errno::Errno::ESRCH) {
                continue; // still running
            }
            let namec = glib::cstring(&name);
            let path = take(g_build_filename(dir.as_ptr(), namec.as_ptr(), std::ptr::null::<c_char>()));
            if g_remove(glib::cstring(&path).as_ptr()) == 0 {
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

unsafe fn options(t: *const SshTarget, flags: c_int) -> Vec<Vec<u8>> {
    let mut opts: Vec<Vec<u8>> = Vec::new();
    if !t.is_null() && (*t).port > 0 && (*t).port != 22 {
        opts.push(format!("Port={}", (*t).port).into_bytes());
    }
    if !t.is_null() {
        if let Some(id) = text((*t).identity_file) {
            opts.push(option("IdentityFile", id));
        }
    }
    for o in ["ServerAliveInterval=15", "ServerAliveCountMax=3", "ConnectTimeout=20", "StrictHostKeyChecking=accept-new"] {
        opts.push(o.as_bytes().to_vec());
    }
    let sock = if flags & ARGV_NO_MUX != 0 { None } else { control_path(t) };
    if let Some(sock) = sock {
        opts.push(option("ControlPath", sock.as_bytes()));
        if flags & ARGV_MASTER != 0 {
            opts.push(b"ControlMaster=yes".to_vec());
            opts.push(b"ControlPersist=no".to_vec());
        } else {
            opts.push(b"ControlMaster=no".to_vec()); // the master, or a connection of its own
            opts.push(b"BatchMode=yes".to_vec()); // never a prompt: the master logs in
        }
    }
    opts
}

fn ptr_array(items: &[Vec<u8>]) -> *mut GPtrArray {
    // SAFETY: a new array that frees its strings
    unsafe {
        let a = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
        for i in items {
            glib::g_ptr_array_add(a, glib::strdup(i).cast());
        }
        a
    }
}

/// # Safety
/// `t` NULL or a target.
pub unsafe extern "C" fn ssh_session_options(t: *const SshTarget, flags: c_int) -> *mut GPtrArray {
    ptr_array(&options(t, flags))
}

struct MissingCall {
    host: Option<CString>,
    user: Option<CString>,
    port: c_int,
    identity: Option<CString>,
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

/// On the main thread: the application opens the master
unsafe extern "C" fn call_missing(data: *mut c_void) -> Gboolean {
    let m = Box::from_raw(data.cast::<MissingCall>());
    let t = SshTarget { host: opt_ptr(&m.host), user: opt_ptr(&m.user), port: m.port, identity_file: opt_ptr(&m.identity) };
    let (func, fdata) = missing();
    if let Some(f) = func {
        f(&t, fdata);
    }
    0
}

/// Tell the application that t has no shared connection
unsafe fn report_missing(t: *const SshTarget) {
    if missing().0.is_none() {
        return;
    }
    let own = |p: *const c_char| glib::cstr(p).map(glib::cstring);
    let m = Box::new(MissingCall { host: own((*t).host), user: own((*t).user), port: (*t).port, identity: own((*t).identity_file) });
    g_main_context_invoke(null_mut(), call_missing, Box::into_raw(m).cast()); // at once on the main thread, else queued there
}

fn file_exists(p: &CStr) -> bool {
    // SAFETY: a C string
    unsafe { g_file_test(p.as_ptr(), FILE_TEST_EXISTS) != 0 }
}

/// # Safety
/// `t` a target.
pub unsafe extern "C" fn ssh_session_argv(t: *const SshTarget, flags: c_int) -> *mut GPtrArray {
    #[allow(unused_mut)]
    let mut force_batch = false;
    #[allow(unused_mut, unused_assignments)]
    let mut via_link = false;
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 && flags & ARGV_MASTER == 0 {
        via_link = true;
        // With a libssh link, SSH_ARGV_NO_MUX only skips the OpenSSH master:
        // interactive terminals also go through the relay (its per-channel
        // flow control keeps one slow terminal from stalling the link).
        let link = ssh_link_lookup(t.cast());
        if !link.is_null() {
            let relay = ssh_relay_argv(link, (flags & ARGV_TTY != 0) as Gboolean);
            ssh_link_unref(link);
            if !relay.is_null() {
                return relay.cast();
            }
            // No relay (no runtime directory, missing console helper): ssh
            // then, never asking in background restart loops.
            if flags & ARGV_TTY == 0 {
                force_batch = true;
            }
        } else {
            if missing().0.is_some() {
                report_missing(t);
            }
            force_batch = true;
        }
    }
    if !via_link && flags & (ARGV_MASTER | ARGV_NO_MUX) == 0 && missing().0.is_some() {
        if control_path(t).is_some_and(|s| !file_exists(&s)) {
            report_missing(t);
        }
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
    if flags & ARGV_MASTER != 0 {
        // No -M: after "-o ControlMaster=yes" it turns it into "ask", a
        // confirmation for every command sent through the master
        argv.push(b"-N".to_vec());
    } else if flags & ARGV_TTY != 0 {
        argv.push(b"-t".to_vec());
    }
    argv.push(destination(t));
    ptr_array(&argv)
}

/// arg quoted for the remote shell (g_shell_quote())
pub fn ssh_session_quote(arg: &[u8]) -> Vec<u8> {
    let arg = glib::until_nul(arg);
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

/// In the child: no controlling terminal (ssh asks through SSH_ASKPASS,
/// never on the terminal the application was started from) and, on Linux,
/// killed when the application ends (even by a crash)
#[cfg(unix)]
unsafe extern "C" fn child_setup(_data: *mut c_void) {
    let _ = nix::unistd::setsid();
    #[cfg(target_os = "linux")]
    let _ = nix::sys::prctl::set_pdeathsig(nix::sys::signal::Signal::SIGTERM);
}

pub extern "C" fn ssh_session_launcher(flags: c_int) -> *mut c_void {
    // SAFETY: a new launcher
    unsafe {
        let l = g_subprocess_launcher_new(flags);
        for (name, value) in settings().envs.iter() {
            g_subprocess_launcher_setenv(l, glib::cstring(name).as_ptr(), value.as_ptr(), 1);
        }
        #[cfg(unix)]
        g_subprocess_launcher_set_child_setup(l, child_setup, null_mut(), null_mut());
        l
    }
}

/// argv (frees it) started with flags
unsafe fn spawn(argv: *mut GPtrArray, flags: c_int, error: *mut *mut GError) -> *mut c_void {
    glib::g_ptr_array_add(argv, null_mut());
    let l = ssh_session_launcher(flags);
    let p = g_subprocess_launcher_spawnv(l, (*argv).pdata as *const *const c_char, error);
    glib::g_object_unref(l);
    g_ptr_array_unref(argv);
    p
}

unsafe fn argv_with_command(t: *const SshTarget, command: *const c_char) -> *mut GPtrArray {
    let argv = ssh_session_argv(t, 0);
    glib::g_ptr_array_add(argv, glib::strdup(glib::cstr(command).unwrap_or(b"true")).cast());
    argv
}

unsafe fn bytes_slice<'a>(b: *mut c_void) -> &'a [u8] {
    if b.is_null() {
        return &[];
    }
    let mut n = 0usize;
    let d = g_bytes_get_data(b, &mut n);
    if n == 0 || d.is_null() {
        &[]
    } else {
        std::slice::from_raw_parts(d.cast(), n)
    }
}

/// g_ascii_isspace() (g_strstrip()): not \v
fn ascii_space(b: u8) -> bool {
    glib::is_space(b)
}

/// What a process that failed wrote on its standard error, else a sentence
unsafe fn failure_text(err: *mut c_void, status: c_int) -> CString {
    let data = bytes_slice(err);
    if !data.is_empty() {
        let valid = take(glib::g_utf8_make_valid(data.as_ptr().cast(), data.len() as isize));
        let start = valid.iter().position(|&b| !ascii_space(b)).unwrap_or(valid.len());
        let end = valid.iter().rposition(|&b| !ascii_space(b)).map_or(start, |e| e + 1);
        if start < end {
            return glib::cstring(&valid[start..end]);
        }
    }
    if status >= 0 {
        glib::cstring(format!("ssh exited with status {status}").as_bytes())
    } else {
        c"ssh could not run".to_owned()
    }
}

unsafe fn exit_status(p: *mut c_void) -> c_int {
    if g_subprocess_get_if_exited(p) != 0 {
        g_subprocess_get_exit_status(p)
    } else {
        -1
    }
}

unsafe fn not_connected(error: *mut *mut GError) {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_NOT_CONNECTED, tr("the SSH connection to the machine is not open").as_ptr());
}

// ---------------------------------------------------------------------------
// Master connection
// ---------------------------------------------------------------------------

pub struct SshMaster {
    refs: u32, // this handle + the running process wait
    host: Option<CString>,
    user: Option<CString>,
    port: c_int,
    identity_file: Option<CString>,
    proc_: *mut c_void,
    cancel: *mut c_void,
    socket: Option<CString>, // None without multiplexing
    poll_id: c_uint,
    up: bool,
    reported: bool, // ready() called
    stopped: bool,
    spawn_error: Option<CString>, // ssh could not start: reported from an idle
    ready: SshMasterFunc,
    data: *mut c_void,
}

unsafe fn master_target(m: *const SshMaster) -> SshTarget {
    SshTarget { host: opt_ptr(&(*m).host), user: opt_ptr(&(*m).user), port: (*m).port, identity_file: opt_ptr(&(*m).identity_file) }
}

unsafe fn master_unref(m: *mut SshMaster) {
    (*m).refs -= 1;
    if (*m).refs > 0 {
        return;
    }
    let m = Box::from_raw(m);
    if !m.proc_.is_null() {
        glib::g_object_unref(m.proc_);
    }
    if !m.cancel.is_null() {
        glib::g_object_unref(m.cancel);
    }
}

unsafe fn master_report(m: *mut SshMaster, ok: bool, text: *const c_char) {
    if (*m).reported || (*m).stopped {
        return;
    }
    (*m).reported = true;
    if let Some(f) = (*m).ready {
        f(m, ok as Gboolean, text, (*m).data);
    }
}

/// The socket appears once ssh is connected and authenticated
unsafe extern "C" fn on_master_poll(data: *mut c_void) -> Gboolean {
    let m = data.cast::<SshMaster>();
    match &(*m).socket {
        Some(s) if file_exists(s) => {}
        _ => return 1,
    }
    (*m).poll_id = 0;
    (*m).up = true;
    master_report(m, true, std::ptr::null());
    0
}

unsafe extern "C" fn on_master_exit(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let m = data.cast::<SshMaster>();
    let mut err: *mut c_void = null_mut();
    let mut error: *mut GError = null_mut();
    g_subprocess_communicate_finish(source, res, null_mut(), &mut err, &mut error);
    if !(*m).stopped {
        let status = if error.is_null() { exit_status(source) } else { -1 };
        if (*m).poll_id != 0 {
            g_source_remove((*m).poll_id);
            (*m).poll_id = 0;
        }
        if (*m).socket.is_none() && status == 0 {
            // the check without multiplexing
            (*m).up = true;
            master_report(m, true, std::ptr::null());
        } else {
            (*m).up = false; // failed, or the connection dropped
            let text = failure_text(err, status);
            master_report(m, false, text.as_ptr());
        }
    }
    if !err.is_null() {
        g_bytes_unref(err);
    }
    g_clear_error(&mut error);
    master_unref(m);
}

unsafe extern "C" fn on_spawn_failed(data: *mut c_void) -> Gboolean {
    let m = data.cast::<SshMaster>();
    let text = (*m).spawn_error.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
    master_report(m, false, text);
    master_unref(m);
    0
}

unsafe fn error_message(e: *const GError) -> CString {
    let m = (*e.cast::<glib::GErrorHead>()).message;
    if m.is_null() {
        CString::default()
    } else {
        CStr::from_ptr(m).to_owned()
    }
}

/// # Safety
/// `t` NULL or a target; `ready` NULL or a function.
pub unsafe extern "C" fn ssh_master_start(t: *const SshTarget, ready: SshMasterFunc, data: *mut c_void) -> *mut SshMaster {
    let own = |p: *const c_char| glib::cstr(p).map(glib::cstring);
    let m = Box::into_raw(Box::new(SshMaster {
        refs: 1,
        host: if t.is_null() { None } else { own((*t).host) },
        user: if t.is_null() { None } else { own((*t).user) },
        port: if t.is_null() { 0 } else { (*t).port },
        identity_file: if t.is_null() { None } else { own((*t).identity_file) },
        proc_: null_mut(),
        cancel: g_cancellable_new(),
        socket: None,
        poll_id: 0,
        up: false,
        reported: false,
        stopped: false,
        spawn_error: None,
        ready,
        data,
    }));
    let target = master_target(m);
    (*m).socket = control_path(&target);

    let argv = if let Some(s) = &(*m).socket {
        g_remove(s.as_ptr()); // left by an earlier master of this process
        ssh_session_argv(&target, ARGV_MASTER)
    } else {
        let a = ssh_session_argv(&target, ARGV_NO_MUX);
        glib::g_ptr_array_add(a, glib::strdup(b"exit 0").cast());
        a
    };
    let mut error: *mut GError = null_mut();
    (*m).proc_ = spawn(argv, STDIN_PIPE | STDOUT_SILENCE | STDERR_PIPE, &mut error);
    if (*m).proc_.is_null() {
        // Reported from the main loop, as when ssh fails later
        (*m).spawn_error = Some(error_message(error));
        glib::g_error_free(error);
        (*m).refs += 1;
        g_idle_add(on_spawn_failed, m.cast());
        return m;
    }
    (*m).refs += 1; // held by the wait
    let none = g_bytes_new(std::ptr::null(), 0); // stdin closed at once (ssh -N reads none)
    g_subprocess_communicate_async((*m).proc_, none, (*m).cancel, on_master_exit, m.cast());
    g_bytes_unref(none);
    if (*m).socket.is_some() {
        (*m).poll_id = g_timeout_add(100, on_master_poll, m.cast());
    }
    m
}

/// # Safety
/// `m` NULL or a master.
pub unsafe extern "C" fn ssh_master_is_up(m: *const SshMaster) -> Gboolean {
    (!m.is_null() && (*m).up) as Gboolean
}

/// # Safety
/// `m` NULL or a master, not used after.
pub unsafe extern "C" fn ssh_master_stop(m: *mut SshMaster) {
    if m.is_null() {
        return;
    }
    (*m).stopped = true;
    (*m).up = false;
    if (*m).poll_id != 0 {
        g_source_remove((*m).poll_id);
        (*m).poll_id = 0;
    }
    if !(*m).proc_.is_null() {
        #[cfg(unix)]
        g_subprocess_send_signal((*m).proc_, libc::SIGTERM); // ssh removes its socket
        #[cfg(not(unix))]
        g_subprocess_force_exit((*m).proc_);
    }
    g_cancellable_cancel((*m).cancel);
    if let Some(s) = &(*m).socket {
        g_remove(s.as_ptr());
    }
    master_unref(m);
}

// ---------------------------------------------------------------------------
// Remote commands
// ---------------------------------------------------------------------------

struct ExecRun {
    done: SshExecFunc,
    data: *mut c_void,
    error: *mut GError, // ssh could not start
}

unsafe extern "C" fn on_exec_spawn_failed(data: *mut c_void) -> Gboolean {
    let run = Box::from_raw(data.cast::<ExecRun>());
    if let Some(f) = run.done {
        f(-1, c"".as_ptr(), c"".as_ptr(), run.error, run.data);
    }
    glib::g_error_free(run.error);
    0
}

/// NUL-terminated copy of the bytes (cut at a NUL, as C reads it)
unsafe fn bytes_text(b: *mut c_void) -> Vec<u8> {
    let mut v = bytes_slice(b).to_vec();
    v.push(0);
    v
}

unsafe extern "C" fn on_exec_done(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let run = Box::from_raw(data.cast::<ExecRun>());
    let mut out: *mut c_void = null_mut();
    let mut err: *mut c_void = null_mut();
    let mut error: *mut GError = null_mut();
    g_subprocess_communicate_finish(source, res, &mut out, &mut err, &mut error);
    let status = if error.is_null() { exit_status(source) } else { -1 };
    let out_text = bytes_text(out);
    let err_text = bytes_text(err);
    if let Some(f) = run.done {
        f(status, out_text.as_ptr().cast(), err_text.as_ptr().cast(), error, run.data);
    }
    if !out.is_null() {
        g_bytes_unref(out);
    }
    if !err.is_null() {
        g_bytes_unref(err);
    }
    g_clear_error(&mut error);
    glib::g_object_unref(source);
}

/// Whether t goes through a master that is not open
unsafe fn master_missing(t: *const SshTarget) -> bool {
    control_path(t).is_some_and(|s| !file_exists(&s))
}

/// command on t through its master (none: NOT_CONNECTED, no login of its
/// own, as ssh_exec_async())
unsafe fn spawn_command(t: *const SshTarget, command: *const c_char, flags: c_int, error: *mut *mut GError) -> *mut c_void {
    if master_missing(t) {
        not_connected(error);
        return null_mut();
    }
    spawn(argv_with_command(t, command), flags, error)
}

/// The machine's libssh link, or NULL (error set, the application told)
/// when libssh is in use but the link is not open: never an ssh program
/// logging in by itself, once per command
#[cfg(have_libssh)]
unsafe fn command_link(t: *const SshTarget, error: *mut *mut GError) -> *mut SshLink {
    let link = ssh_link_lookup(t.cast());
    if link.is_null() {
        report_missing(t);
        not_connected(error);
    }
    link
}

/// # Safety
/// `t` a target, `command` NULL or a C string, `error` NULL or a location.
pub unsafe extern "C" fn ssh_spawn(t: *const SshTarget, command: *const c_char, error: *mut *mut GError) -> *mut c_void {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        if g_main_context_is_owner(g_main_context_default()) != 0 {
            g_set_error_literal(error, g_io_error_quark(), IO_ERROR_WOULD_BLOCK, c"ssh_spawn() on the main thread".as_ptr());
            return null_mut();
        }
        let link = command_link(t, error);
        if link.is_null() {
            return null_mut();
        }
        let cmd = if command.is_null() { c"true".as_ptr() } else { command };
        let ch = ssh_link_open_channel_sync(link, CHANNEL_KIND_EXEC, cmd, 0, 0, null_mut(), error.cast());
        ssh_link_unref(link);
        if ch.is_null() {
            return null_mut();
        }
        let p = ssh_process_new_channel(ch.cast());
        glib::g_object_unref(ch.cast());
        return p.cast();
    }
    let sp = spawn_command(t, command, STDIN_PIPE | STDOUT_PIPE | STDERR_SILENCE, error);
    if sp.is_null() {
        return null_mut();
    }
    let p = ssh_process_new_subprocess(sp);
    glib::g_object_unref(sp);
    p.cast()
}

/// # Safety
/// `t` a target, `command` NULL or a C string, `input` NULL or bytes,
/// `cancel` NULL or a cancellable, `status` and `out` locations, `error`
/// NULL or a location.
pub unsafe extern "C" fn ssh_exec_sync(t: *const SshTarget, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut GError) -> Gboolean {
    *out = null_mut();
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        let link = command_link(t, error);
        if link.is_null() {
            return 0;
        }
        let cmd = if command.is_null() { c"true".as_ptr() } else { command };
        let ok = ssh_link_exec(link.cast(), cmd, input, cancel, status, out, null_mut(), error);
        ssh_link_unref(link);
        return ok;
    }
    let p = spawn_command(t, command, STDIN_PIPE | STDOUT_PIPE | STDERR_PIPE, error);
    if p.is_null() {
        return 0;
    }
    let mut err: *mut c_void = null_mut();
    // A pipe needs its bytes, even none: stdin then closed at once
    let input_b = if input.is_null() { g_bytes_new(std::ptr::null(), 0) } else { g_bytes_ref(input) };
    let mut ok = g_subprocess_communicate(p, input_b, cancel, out, &mut err, error) != 0;
    g_bytes_unref(input_b);
    if ok {
        *status = exit_status(p);
        if *status == 255 || *status < 0 {
            // ssh itself failed
            let why = failure_text(err, *status);
            g_set_error_literal(error, g_io_error_quark(), IO_ERROR_FAILED, why.as_ptr());
            if !(*out).is_null() {
                g_bytes_unref(*out);
                *out = null_mut();
            }
            ok = false;
        }
    } else {
        g_subprocess_force_exit(p);
        if !(*out).is_null() {
            g_bytes_unref(*out);
            *out = null_mut();
        }
    }
    if !err.is_null() {
        g_bytes_unref(err);
    }
    glib::g_object_unref(p);
    ok as Gboolean
}

#[cfg(have_libssh)]
struct LinkExec {
    link: *mut SshLink,
    command: CString,
    input: *mut c_void,
    status: c_int,
    out: *mut c_void,
    err: *mut c_void,
    done: SshExecFunc,
    data: *mut c_void,
}

#[cfg(have_libssh)]
unsafe extern "C" fn link_exec_free(data: *mut c_void) {
    let x = Box::from_raw(data.cast::<LinkExec>());
    ssh_link_unref(x.link);
    g_bytes_unref(x.input);
    if !x.out.is_null() {
        g_bytes_unref(x.out);
    }
    if !x.err.is_null() {
        g_bytes_unref(x.err);
    }
}

#[cfg(have_libssh)]
unsafe extern "C" fn link_exec_thread(task: *mut c_void, _source: *mut c_void, data: *mut c_void, cancel: *mut c_void) {
    let x = data.cast::<LinkExec>();
    let mut error: *mut GError = null_mut();
    if ssh_link_exec((*x).link.cast(), (*x).command.as_ptr(), (*x).input, cancel, &mut (*x).status, &mut (*x).out, &mut (*x).err, &mut error) != 0 {
        g_task_return_boolean(task, 1);
    } else {
        g_task_return_error(task, error);
    }
}

#[cfg(have_libssh)]
unsafe extern "C" fn on_link_exec_done(_source: *mut c_void, res: *mut c_void, _data: *mut c_void) {
    let x = g_task_get_task_data(res).cast::<LinkExec>();
    let mut error: *mut GError = null_mut();
    let ok = g_task_propagate_boolean(res, &mut error) != 0;
    let out_text = bytes_text(if ok { (*x).out } else { null_mut() });
    let err_text = bytes_text(if ok { (*x).err } else { null_mut() });
    if let Some(f) = (*x).done {
        f(if ok { (*x).status } else { -1 }, out_text.as_ptr().cast(), err_text.as_ptr().cast(), error, (*x).data);
    }
    g_clear_error(&mut error);
}

/// ssh_exec_async() on the link's exec channel, run by a worker thread
#[cfg(have_libssh)]
unsafe fn link_exec_async(t: *const SshTarget, command: *const c_char, input: *const c_char, cancel: *mut c_void, done: SshExecFunc, data: *mut c_void) {
    let mut error: *mut GError = null_mut();
    let link = command_link(t, &mut error);
    if link.is_null() {
        let run = Box::new(ExecRun { done, data, error });
        g_idle_add(on_exec_spawn_failed, Box::into_raw(run).cast());
        return;
    }
    let inp = glib::cstr(input).unwrap_or_default();
    let x = Box::new(LinkExec {
        link,
        command: glib::cstring(glib::cstr(command).unwrap_or(b"true")),
        input: g_bytes_new(inp.as_ptr().cast(), inp.len()),
        status: 0,
        out: null_mut(),
        err: null_mut(),
        done,
        data,
    });
    let task = g_task_new(null_mut(), cancel, Some(on_link_exec_done), null_mut());
    g_task_set_task_data(task, Box::into_raw(x).cast(), Some(link_exec_free));
    g_task_run_in_thread(task, link_exec_thread);
    glib::g_object_unref(task);
}

/// # Safety
/// `t` a target, `command` and `input` NULL or C strings, `cancel` NULL or a
/// cancellable, `done` NULL or a function.
pub unsafe extern "C" fn ssh_exec_async(t: *const SshTarget, command: *const c_char, input: *const c_char, cancel: *mut c_void, done: SshExecFunc, data: *mut c_void) {
    #[cfg(have_libssh)]
    if ssh_link_enabled() != 0 {
        link_exec_async(t, command, input, cancel, done, data);
        return;
    }
    let argv = argv_with_command(t, command); // asks for the master when it is not open
    let mut error: *mut GError = null_mut();
    let mut p: *mut c_void = null_mut();
    if master_missing(t) {
        // Not a connection of its own: one failed login a second (a command
        // read every second) would get the address banned (fail2ban)
        not_connected(&mut error);
        g_ptr_array_unref(argv);
    } else {
        p = spawn(argv, STDIN_PIPE | STDOUT_PIPE | STDERR_PIPE, &mut error);
    }
    let run = Box::into_raw(Box::new(ExecRun { done, data, error: null_mut() }));
    if p.is_null() {
        (*run).error = error;
        g_idle_add(on_exec_spawn_failed, run.cast());
        return;
    }
    let inp = glib::cstr(input).unwrap_or_default();
    let inb = g_bytes_new(inp.as_ptr().cast(), inp.len());
    g_subprocess_communicate_async(p, inb, cancel, on_exec_done, run.cast());
    g_bytes_unref(inb);
}
