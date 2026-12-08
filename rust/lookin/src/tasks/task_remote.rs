//! A build or test task run on a remote machine (src/tasks/task_remote.h)

use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, Gboolean};
use crate::tasks::task_def::{task_def_copy, task_def_free, TaskDef};
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const PID_MARK: &[u8] = b"@@lookinfiles-task ";
/// Output read at a time
const READ_BYTES: usize = 65536;
/// The first line is the process number: never longer than this
const MAX_FIRST_LINE: usize = 256;

type SshProcess = c_void;

/// TaskRemoteFuncs: called on the main thread, in this order
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TaskRemoteFuncs {
    pub ready: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub output: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize)>,
    pub done: Option<unsafe extern "C" fn(*mut c_void, c_int, *const c_char)>,
}

extern "C" {
    fn ssh_session_quote(arg: *const c_char) -> *mut c_char;
    fn vfs_mount_of(path: *const c_char) -> *mut c_char;
    fn vfs_remote_absolute(path: *const c_char, cancel: *mut c_void, error: *mut *mut c_void) -> *mut c_char;
    fn vfs_spawn(path: *const c_char, command: *const c_char, error: *mut *mut c_void) -> *mut SshProcess;
    fn vfs_exec(path: *const c_char, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn ssh_process_get_stdin(p: *mut SshProcess) -> *mut c_void;
    fn ssh_process_get_stdout(p: *mut SshProcess) -> *mut c_void;
    fn ssh_process_force_exit(p: *mut SshProcess);
    fn ssh_process_wait(p: *mut SshProcess) -> c_int;
    fn ssh_process_free(p: *mut SshProcess);
    fn g_output_stream_close(stream: *mut c_void, cancel: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_input_stream_read(stream: *mut c_void, buffer: *mut c_void, count: usize, cancel: *mut c_void, error: *mut *mut c_void) -> isize;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_main_context_invoke_full(context: *mut c_void, priority: c_int, function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void, notify: Option<unsafe extern "C" fn(*mut c_void)>);
}

/// The head of a GError
#[repr(C)]
struct GErrorHead {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

/// The process and its number on the machine (0: not known yet)
struct Running {
    proc: *mut SshProcess,
    pid: c_int,
}

/// A task run on a machine: shared by the owner, its thread and the events
/// posted to the main thread
pub struct TaskRemote {
    /// task_remote_free() was called
    cancelled: AtomicBool,
    def: *mut TaskDef,
    funcs: TaskRemoteFuncs,
    data: *mut c_void,
    running: Mutex<Running>,
    /// The folder the machine is seen at and its absolute folder there (set
    /// before ready)
    places: Mutex<Option<(CString, CString)>>,
}

// SAFETY: def is read only and freed last; data and funcs are used on the
// main thread only; proc is behind the mutex
unsafe impl Send for TaskRemote {}
unsafe impl Sync for TaskRemote {}

impl Drop for TaskRemote {
    fn drop(&mut self) {
        // SAFETY: def is the copy made at the start
        unsafe { task_def_free(self.def) };
    }
}

/// A g_malloc'd quoted argument for the shell
unsafe fn quote(arg: *const c_char) -> Vec<u8> {
    glib::take(ssh_session_quote(arg)).unwrap_or_default()
}

/// The items of a NULL-ended array of C strings
unsafe fn strv<'a>(v: *mut *mut c_char) -> impl Iterator<Item = *mut c_char> + 'a {
    let mut i = 0;
    std::iter::from_fn(move || {
        if v.is_null() || (*v.add(i)).is_null() {
            return None;
        }
        i += 1;
        Some(*v.add(i - 1))
    })
}

/// # Safety
/// `def` points to a TaskDef.
#[no_mangle]
pub unsafe extern "C" fn task_remote_command_line(def: *const TaskDef) -> *mut c_char {
    let def = &*def;
    let mut s = [&b"exec 2>&1; echo \""[..], PID_MARK, b"$$\"; exec"].concat();
    if !def.env.is_null() && !(*def.env).is_null() {
        s.extend_from_slice(b" env");
        for e in strv(def.env) {
            s.push(b' ');
            s.extend(quote(e));
        }
    }
    if def.shell != 0 && !def.detail.is_null() {
        s.extend_from_slice(b" sh -c ");
        s.extend(quote(def.detail));
    } else {
        for a in strv(def.argv) {
            s.push(b' ');
            s.extend(quote(a));
        }
    }
    strdup(&s)
}

fn parse_pid(line: &[u8]) -> c_int {
    let Some(rest) = line.strip_prefix(PID_MARK) else { return 0 };
    let pid = glib::ascii_strtoll(rest).0;
    if pid > 0 && pid < c_int::MAX as i64 {
        pid as c_int
    } else {
        0
    }
}

/// # Safety
/// `line` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_remote_parse_pid(line: *const c_char) -> c_int {
    cstr(line).map_or(0, parse_pid)
}

/// path with "/" separators (the paths of the machine read through the
/// parser have the local ones on Windows)
fn slashes(path: &[u8]) -> Vec<u8> {
    path.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect()
}

unsafe fn map_path(remote_root: &[u8], mount: *const c_char, path: &[u8]) -> *mut c_char {
    let p = slashes(path);
    let mut root = slashes(remote_root);
    while root.len() > 1 && root.last() == Some(&b'/') {
        root.pop();
    }
    let n = root.len();
    let below = |rest: &[u8]| g_build_filename(mount, cstring(rest).as_ptr(), std::ptr::null::<c_char>());
    if root == b"/" && p.first() == Some(&b'/') {
        if p.len() > 1 {
            below(&p[1..])
        } else {
            glib::g_strdup(mount)
        }
    } else if p.starts_with(&root) && matches!(p.get(n), None | Some(b'/')) {
        if p.get(n) == Some(&b'/') && p.len() > n + 1 {
            below(&p[n + 1..])
        } else {
            glib::g_strdup(mount)
        }
    } else {
        null_mut()
    }
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn task_remote_map_path(remote_root: *const c_char, mount: *const c_char, path: *const c_char) -> *mut c_char {
    match (cstr(remote_root), mount.is_null(), cstr(path)) {
        (Some(r), false, Some(p)) => map_path(r, mount, p),
        _ => null_mut(),
    }
}

/// # Safety
/// `t` is NULL or a TaskRemote; `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_remote_local_path(t: *const TaskRemote, path: *const c_char) -> *mut c_char {
    let Some(t) = t.as_ref() else { return null_mut() };
    let places = t.places.lock().unwrap_or_else(|e| e.into_inner());
    match (places.as_ref(), cstr(path)) {
        (Some((mount, root)), Some(p)) => map_path(root.as_bytes(), mount.as_ptr(), p),
        _ => null_mut(),
    }
}

// --- Events, on the main thread ---

enum EventKind {
    /// The folder of the command on the machine
    Ready(CString),
    Output(Vec<u8>),
    /// The exit status and the error, if any
    Done(c_int, Option<CString>),
}

struct Event {
    t: Arc<TaskRemote>,
    kind: EventKind,
}

unsafe extern "C" fn on_event(p: *mut c_void) -> Gboolean {
    let ev = &*(p as *const Event);
    let t = &ev.t;
    if t.cancelled.load(Ordering::SeqCst) {
        return 0;
    }
    match &ev.kind {
        EventKind::Ready(dir) => {
            if let Some(f) = t.funcs.ready {
                f(t.data, dir.as_ptr());
            }
        }
        EventKind::Output(bytes) => {
            if let Some(f) = t.funcs.output.filter(|_| !bytes.is_empty()) {
                f(t.data, bytes.as_ptr().cast(), bytes.len());
            }
        }
        EventKind::Done(status, error) => {
            if let Some(f) = t.funcs.done {
                f(t.data, *status, error.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()));
            }
        }
    }
    0 // G_SOURCE_REMOVE
}

unsafe extern "C" fn event_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut Event));
}

/// Hand an event to the main thread (in order: the same priority)
fn post(t: &Arc<TaskRemote>, kind: EventKind) {
    let ev = Box::into_raw(Box::new(Event { t: Arc::clone(t), kind }));
    // SAFETY: on_event and event_free take the boxed event
    unsafe { g_main_context_invoke_full(null_mut(), 0, on_event, ev.cast(), Some(event_free)) };
}

// --- The thread ---

/// The output read: the first line (the process number) kept back
fn take_output(t: &Arc<TaskRemote>, first: &mut Vec<u8>, first_done: &mut bool, buf: &[u8]) {
    if *first_done {
        post(t, EventKind::Output(buf.to_vec()));
        return;
    }
    first.extend_from_slice(buf);
    let nl = first.iter().position(|&c| c == b'\n');
    if nl.is_none() && first.len() < MAX_FIRST_LINE {
        return;
    }
    *first_done = true;
    let mut skip = 0;
    if let Some(nl) = nl {
        // g_strndup(): up to a NUL
        let pid = parse_pid(glib::until_nul(&first[..nl]));
        if pid > 0 {
            t.running.lock().unwrap_or_else(|e| e.into_inner()).pid = pid;
            skip = nl + 1;
        }
    }
    if first.len() > skip {
        post(t, EventKind::Output(first[skip..].to_vec()));
    }
    first.clear();
}

/// A GError's message, then the error freed
unsafe fn take_error(error: &mut *mut c_void) -> Option<CString> {
    if error.is_null() {
        return None;
    }
    let msg = cstr((*(*error as *mut GErrorHead)).message).map(cstring);
    glib::g_error_free(*error);
    *error = null_mut();
    msg
}

unsafe fn remote_thread(t: Arc<TaskRemote>) {
    let mut error: *mut c_void = null_mut();
    let def = &*t.def;
    let mount = vfs_mount_of(def.dir);
    let root = if mount.is_null() { null_mut() } else { vfs_remote_absolute(mount, null_mut(), &mut error) };
    let dir = if root.is_null() { null_mut() } else { vfs_remote_absolute(def.dir, null_mut(), &mut error) };
    if dir.is_null() {
        let msg = take_error(&mut error).unwrap_or_else(|| tr("the folder is not on a remote machine"));
        post(&t, EventKind::Done(-1, Some(msg)));
        glib::g_free(root.cast());
        glib::g_free(mount.cast());
        return;
    }
    let mount = glib::take(mount).unwrap_or_default();
    let root = glib::take(root).unwrap_or_default();
    *t.places.lock().unwrap_or_else(|e| e.into_inner()) = Some((cstring(&mount), cstring(&root)));
    let dir = cstring(&glib::take(dir).unwrap_or_default());
    let line = task_remote_command_line(t.def);
    let proc = if t.cancelled.load(Ordering::SeqCst) { null_mut() } else { vfs_spawn(def.dir, line, &mut error) };
    glib::g_free(line.cast());
    if proc.is_null() {
        post(&t, EventKind::Done(-1, take_error(&mut error)));
        return;
    }
    t.running.lock().unwrap_or_else(|e| e.into_inner()).proc = proc;
    post(&t, EventKind::Ready(dir));
    // No input: a question asked would wait forever
    g_output_stream_close(ssh_process_get_stdin(proc), null_mut(), null_mut());
    let input = ssh_process_get_stdout(proc);
    let mut buf = vec![0u8; READ_BYTES];
    let mut first = Vec::new();
    let mut first_done = false;
    loop {
        let n = g_input_stream_read(input, buf.as_mut_ptr().cast(), READ_BYTES, null_mut(), null_mut());
        if n <= 0 {
            break;
        }
        take_output(&t, &mut first, &mut first_done, &buf[..n as usize]);
    }
    if !first.is_empty() {
        post(&t, EventKind::Output(first));
    }
    let status = ssh_process_wait(proc);
    t.running.lock().unwrap_or_else(|e| e.into_inner()).proc = null_mut();
    ssh_process_free(proc);
    post(&t, EventKind::Done(status, None));
}

/// The pointers handed to a thread
struct SendPtr<T>(T);
// SAFETY: what the pointers lead to is used by one thread at a time
unsafe impl<T> Send for SendPtr<T> {}

/// # Safety
/// `def` points to a TaskDef; `funcs` to TaskRemoteFuncs, called with
/// `data` on the main thread.
#[no_mangle]
pub unsafe extern "C" fn task_remote_start(def: *const TaskDef, funcs: *const TaskRemoteFuncs, data: *mut c_void) -> *const TaskRemote {
    let t = Arc::new(TaskRemote {
        cancelled: AtomicBool::new(false),
        def: task_def_copy(def),
        funcs: *funcs,
        data,
        running: Mutex::new(Running { proc: null_mut(), pid: 0 }),
        places: Mutex::new(None),
    });
    let thread_t = Arc::clone(&t);
    let spawned = std::thread::Builder::new().name("task-remote".into()).spawn(move || {
        // SAFETY: the task is kept alive by its reference
        unsafe { remote_thread(thread_t) }
    });
    if spawned.is_err() {
        post(&t, EventKind::Done(-1, None));
    }
    Arc::into_raw(t)
}

/// # Safety
/// `t` is NULL or a TaskRemote.
#[no_mangle]
pub unsafe extern "C" fn task_remote_stop(t: *const TaskRemote, kill_now: Gboolean) {
    let Some(t) = t.as_ref() else { return };
    let (pid, running) = {
        let r = t.running.lock().unwrap_or_else(|e| e.into_inner());
        let running = !r.proc.is_null();
        if running && (kill_now != 0 || r.pid == 0) {
            ssh_process_force_exit(r.proc);
        }
        (r.pid, running)
    };
    if !running || pid == 0 {
        return;
    }
    // The children first: once their parent is gone they cannot be found
    let sig = if kill_now != 0 { "KILL" } else { "TERM" };
    let dir = SendPtr(glib::g_strdup((*t.def).dir));
    let command = cstring(format!("pkill -{sig} -P {pid} 2>/dev/null; kill -{sig} {pid} 2>/dev/null; true").as_bytes());
    let job = move || {
        let dir = dir;
        let mut status = 0;
        let mut out: *mut c_void = null_mut();
        // SAFETY: C strings; out is ours
        unsafe {
            vfs_exec(dir.0, command.as_ptr(), null_mut(), null_mut(), &mut status, &mut out, null_mut());
            if !out.is_null() {
                g_bytes_unref(out);
            }
            glib::g_free(dir.0.cast());
        }
    };
    let _ = std::thread::Builder::new().name("task-remote-stop".into()).spawn(job);
}

/// # Safety
/// `t` is NULL or a TaskRemote of task_remote_start(), not used after.
#[no_mangle]
pub unsafe extern "C" fn task_remote_free(t: *const TaskRemote) {
    if t.is_null() {
        return;
    }
    (*t).cancelled.store(true, Ordering::SeqCst);
    task_remote_stop(t, 1);
    drop(Arc::from_raw(t));
}
