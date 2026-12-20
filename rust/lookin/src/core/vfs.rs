//! Remote files over SFTP on a thread of their own (core/vfs.rs): the
//! mounts, the thread and its jobs, listing, stat, reading, commands and
//! the writes.

use crate::gettext::tr;
use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Condvar, Mutex};
use std::thread::ThreadId;
use crate::core::sftp_client::{
    sftp_client_finish, sftp_client_free, sftp_client_is_open, sftp_client_is_ready, sftp_client_list_async,
    sftp_client_list_finish, sftp_client_mkdir_async, sftp_client_read_finish, sftp_client_read_range_async,
    sftp_client_remove_async, sftp_client_rename_async, sftp_client_rmdir_async, sftp_client_spawn,
    sftp_client_stat_async, sftp_client_stat_finish, sftp_client_write_async,
};
use crate::core::sftp_proto::{sftp_attrs_is_dir, sftp_attrs_is_link};
use crate::core::ssh_session::{
    ssh_exec_sync, ssh_session_argv, ssh_session_quote, ssh_session_shares_connection, ssh_spawn,
};

const TIMEOUT_US: i64 = 60 * 1_000_000; // a call gives up after that
const POLL_US: i64 = 100 * 1000; // how often a waiting call looks at its cancellable
const KNOWN_MAX: usize = 50000;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_EXISTS as IO_ERROR_EXISTS;
use gtk4::gio::ffi::G_IO_ERROR_NO_SPACE as IO_ERROR_NO_SPACE;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
use gtk4::gio::ffi::G_IO_ERROR_CLOSED as IO_ERROR_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_PERMISSION_DENIED as IO_ERROR_PERMISSION_DENIED;
use gtk4::gio::ffi::G_IO_ERROR_TIMED_OUT as IO_ERROR_TIMED_OUT;
use gtk4::gio::ffi::G_IO_ERROR_WOULD_BLOCK as IO_ERROR_WOULD_BLOCK;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;
use gtk4::gio::ffi::G_IO_ERROR_BROKEN_PIPE as IO_ERROR_BROKEN_PIPE; // and CONNECTION_CLOSED
use gtk4::gio::ffi::G_IO_ERROR_NOT_CONNECTED as IO_ERROR_NOT_CONNECTED;

use crate::core::sftp_proto::{SFTP_ATTR_ACMODTIME, SFTP_ATTR_SIZE};

type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;

/// SshTarget (ssh_target.h), SftpAttrs (sftp_proto.rs)
pub use crate::core::ssh_session::SshTarget;
use crate::core::sftp_proto::SftpAttrs;

/// SftpEntry (sftp_client.rs)
#[repr(C)]
struct SftpEntry {
    name: *mut c_char,
    attrs: SftpAttrs,
}

/// VfsEntry
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VfsEntry {
    pub name: *mut c_char,
    pub is_dir: Gboolean,
    pub is_link: Gboolean,
    pub mtime: i64,
    pub size: i64,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_propagate_error(dest: *mut *mut c_void, src: *mut c_void);
    fn g_clear_error(error: *mut *mut c_void);
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_cancellable_set_error_if_cancelled(cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_main_context_new() -> *mut c_void;
    fn g_main_context_unref(context: *mut c_void);
    fn g_main_context_push_thread_default(context: *mut c_void);
    fn g_main_context_pop_thread_default(context: *mut c_void);
    fn g_main_context_invoke(context: *mut c_void, function: SourceFunc, data: *mut c_void);
    fn g_main_context_default() -> *mut c_void;
    fn g_main_context_is_owner(context: *mut c_void) -> Gboolean;
    fn g_main_loop_new(context: *mut c_void, is_running: Gboolean) -> *mut c_void;
    fn g_main_loop_run(loop_: *mut c_void);
    fn g_main_loop_quit(loop_: *mut c_void);
    fn g_main_loop_unref(loop_: *mut c_void);
    fn g_get_monotonic_time() -> i64;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_ptr_array_new_full(reserved: c_uint, free_func: Option<unsafe extern "C" fn(*mut c_void)>) -> *mut GPtrArray;
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), code, message.as_ptr());
}

/// A machine's folder. Its client is only touched on the thread.
struct Mount {
    refs: AtomicI32, // the list, the jobs
    local: Vec<u8>,
    key: Vec<u8>, // local as local_key(): what paths are compared with
    host: Option<CString>,
    user: Option<CString>,
    port: c_int,
    identity: Option<CString>,
    root: Option<CString>,
    closed: bool,        // unmounted: no new connection (thread)
    client: *mut c_void, // NULL until the first call (thread)
}

unsafe fn mount_ref(m: *mut Mount) -> *mut Mount {
    (*m).refs.fetch_add(1, Ordering::SeqCst);
    m
}

unsafe fn mount_unref(m: *mut Mount) {
    if (*m).refs.fetch_sub(1, Ordering::SeqCst) != 1 {
        return;
    }
    let m = Box::from_raw(m);
    if !m.client.is_null() {
        sftp_client_free(m.client.cast()); // NULL once closed on the thread
    }
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

unsafe fn mount_target(m: *const Mount) -> SshTarget {
    SshTarget { host: opt_ptr(&(*m).host), user: opt_ptr(&(*m).user), port: (*m).port, identity_file: opt_ptr(&(*m).identity) }
}

/// The mounts and the thread (lock: mounts, and starting the thread)
struct State {
    mounts: Option<Vec<*mut Mount>>,
    thread: Option<(std::thread::JoinHandle<()>, ThreadId)>,
    context: *mut c_void,
    loop_: *mut c_void,
}

// SAFETY: the pointers are used under the lock, or by their own thread
unsafe impl Send for State {}

static STATE: Mutex<State> = Mutex::new(State { mounts: None, thread: None, context: std::ptr::null_mut(), loop_: std::ptr::null_mut() });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

struct Ptr(*mut c_void);
// SAFETY: a GMainContext and a GMainLoop are thread-safe
unsafe impl Send for Ptr {}

/// The thread's context, the thread started the first time. Lock held.
unsafe fn thread_context(st: &mut State) -> *mut c_void {
    if st.thread.is_none() {
        st.context = g_main_context_new();
        st.loop_ = g_main_loop_new(st.context, 0);
        let (ctx, lp) = (Ptr(st.context), Ptr(st.loop_));
        let handle = std::thread::Builder::new()
            .name("vfs".into())
            .spawn(move || {
                let (ctx, lp) = (ctx, lp);
                // SAFETY: the context and loop live until the thread is joined
                unsafe {
                    g_main_context_push_thread_default(ctx.0);
                    g_main_loop_run(lp.0);
                    g_main_context_pop_thread_default(ctx.0);
                }
            })
            .expect("vfs thread");
        let id = handle.thread().id();
        st.thread = Some((handle, id));
    }
    st.context
}

/// path without its trailing '/' (but "/")
fn strip_slashes(path: &[u8]) -> Vec<u8> {
    let mut n = path.len();
    while n > 1 && path[n - 1] == b'/' {
        n -= 1;
    }
    path[..n].to_vec()
}

/// A local path as compared with the mounts: on Windows '\\' is a separator
/// too (g_build_filename() makes them), so it becomes '/'; without its
/// trailing '/'. The part under a mount then is the remote path with '/'.
fn local_key(path: &[u8]) -> Vec<u8> {
    let p: Vec<u8> = if cfg!(windows) { path.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect() } else { path.to_vec() };
    strip_slashes(&p)
}

/// path is prefix or below it: what follows it, without leading '/'
fn under<'a>(path: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if !path.starts_with(prefix) || !matches!(path.get(prefix.len()), None | Some(b'/')) {
        return None;
    }
    let mut r = &path[prefix.len()..];
    while r.first() == Some(&b'/') {
        r = &r[1..];
    }
    Some(r)
}

/// The mount path is in (a ref) and what follows it. Lock held.
unsafe fn find_mount(st: &State, path: &[u8]) -> Option<(*mut Mount, Vec<u8>)> {
    let mounts = st.mounts.as_ref()?;
    if path.is_empty() {
        return None;
    }
    let key = local_key(path);
    for &m in mounts {
        if let Some(rest) = under(&key, &(*m).key) {
            return Some((mount_ref(m), strip_slashes(rest)));
        }
    }
    None
}

unsafe fn find(path: &[u8]) -> Option<(*mut Mount, Vec<u8>)> {
    let st = state();
    find_mount(&st, path)
}

/// On the thread: the client is closed; the last ref may go
unsafe extern "C" fn close_mount(data: *mut c_void) -> Gboolean {
    let m = data.cast::<Mount>();
    (*m).closed = true;
    if !(*m).client.is_null() {
        sftp_client_free((*m).client.cast());
        (*m).client = null_mut();
    }
    mount_unref(m);
    0
}

/// Lock held
unsafe fn drop_mount(st: &mut State, index: usize) {
    let m = st.mounts.as_mut().map(|v| v.remove(index)).unwrap_or(null_mut());
    let ctx = thread_context(st);
    g_main_context_invoke(ctx, close_mount, m.cast()); // the list's ref
}

fn dup(s: *const c_char) -> Option<CString> {
    // SAFETY: NULL or a C string
    unsafe { cstr(s) }.map(glib::cstring)
}

/// # Safety
/// `local` is NULL or a C string; `target` NULL or a target;
/// `remote_root` NULL or a C string.
pub unsafe extern "C" fn vfs_mount(local: *const c_char, target: *const SshTarget, remote_root: *const c_char) {
    let Some(l) = cstr(local) else { return };
    if target.is_null() || (*target).host.is_null() {
        return;
    }
    let m = Box::into_raw(Box::new(Mount {
        refs: AtomicI32::new(1),
        local: strip_slashes(l),
        key: local_key(l),
        host: dup((*target).host),
        user: dup((*target).user),
        port: (*target).port,
        identity: dup((*target).identity_file),
        root: dup(remote_root),
        closed: false,
        client: null_mut(),
    }));
    let mut st = state();
    let mounts = st.mounts.get_or_insert_with(Vec::new);
    if let Some(i) = mounts.iter().position(|&old| (*old).key == (*m).key) {
        let old = mounts[i];
        if (*old).host == (*m).host && (*old).user == (*m).user && (*old).port == (*m).port && (*old).identity == (*m).identity && (*old).root == (*m).root {
            drop(st); // the same: its connection goes on
            mount_unref(m);
            return;
        }
        drop_mount(&mut st, i);
    }
    st.mounts.get_or_insert_with(Vec::new).push(m);
}

/// Forget the mount of the local folder; its connection closes
pub fn vfs_unmount(local: &[u8]) {
    let l = local_key(local);
    let mut st = state();
    // SAFETY: the mounts of the list, under the lock
    unsafe {
        if let Some(i) = st.mounts.as_ref().and_then(|v| v.iter().position(|&m| (*m).key == l)) {
            drop_mount(&mut st, i);
        }
    }
}

/// The path is in the folder of a remote machine
pub fn vfs_is_remote(path: &[u8]) -> bool {
    // SAFETY: the mount found holds a ref, given back
    unsafe {
        match find(path) {
            Some((m, _)) => {
                mount_unref(m);
                true
            }
            None => false,
        }
    }
}

unsafe extern "C" fn quit_loop(data: *mut c_void) -> Gboolean {
    g_main_loop_quit(data);
    0
}

/// Close every mount and stop the thread (not from the vfs thread)
pub fn vfs_shutdown() {
    let mut st = state();
    // SAFETY: the mounts, the context and the loop of the state, under the
    // lock; the loop quits before the thread is joined, then they go
    unsafe {
        while st.mounts.as_ref().is_some_and(|v| !v.is_empty()) {
            let last = st.mounts.as_ref().map_or(0, |v| v.len() - 1);
            drop_mount(&mut st, last);
        }
        st.mounts = None;
        let Some((handle, _)) = st.thread.take() else { return };
        let (ctx, lp) = (st.context, st.loop_);
        drop(st);
        g_main_context_invoke(ctx, quit_loop, lp); // after the closes
        let _ = handle.join();
        let mut st = state();
        g_main_loop_unref(lp);
        g_main_context_unref(ctx);
        st.loop_ = null_mut();
        st.context = null_mut();
    }
}

/// The SFTP path of rel in remote_root
pub fn vfs_remote_path(remote_root: &[u8], rel: &[u8]) -> Vec<u8> {
    remote_path(remote_root, rel)
}

fn remote_path(remote_root: &[u8], rel: &[u8]) -> Vec<u8> {
    let root = strip_slashes(remote_root);
    let base: &[u8] = if root == b"~" {
        b""
    } else if root.starts_with(b"~/") {
        &root[2..]
    } else {
        &root
    };
    let r = strip_slashes(rel);
    let mut sub = &r[..];
    while sub.first() == Some(&b'/') {
        sub = &sub[1..];
    }
    if base.is_empty() {
        if sub.is_empty() { b".".to_vec() } else { sub.to_vec() } // the server starts in the home folder
    } else if sub.is_empty() {
        base.to_vec()
    } else if base == b"/" {
        [b"/", sub].concat()
    } else {
        [base, b"/", sub].concat()
    }
}

unsafe extern "C" fn entry_free(entry: *mut c_void) {
    let e = entry.cast::<VfsEntry>();
    if e.is_null() {
        return;
    }
    glib::g_free((*e).name.cast());
    glib::g_free(e.cast());
}

// ---------------------------------------------------------------------------
// Calls: a job run on the thread, waited for by the caller
// ---------------------------------------------------------------------------

/// What the caller waits on
struct Done {
    done: bool,
    error: *mut c_void,
}

// SAFETY: the GError moves from the thread to the caller under the lock
unsafe impl Send for Done {}

struct Job {
    refs: AtomicI32, // the caller, the thread
    m: *mut Mount,
    remote: CString,
    sync: Mutex<Done>,
    cond: Condvar,
    entries: *mut GPtrArray, // list: VfsEntry
    info: VfsEntry,          // stat
    offset: u64,             // read: from there
    max: u64,                // read: bytes wanted
    size: u64,               // read: the file's size
    bytes: *mut c_void, // read; write: the contents
    remote2: Option<CString>, // rename: the new path
    mode: u32,          // write, mkdir
    replace: bool,      // rename
    op: c_int,          // the plain operations: OP_*
    no_login: bool,                // asked by the main thread without a shared connection
    waiting: u32,                  // link targets being looked at
}

unsafe fn job_unref(j: *mut Job) {
    if (*j).refs.fetch_sub(1, Ordering::SeqCst) != 1 {
        return;
    }
    let mut j = Box::from_raw(j);
    mount_unref(j.m);
    if !j.entries.is_null() {
        glib::g_ptr_array_unref(j.entries);
    }
    if !j.bytes.is_null() {
        g_bytes_unref(j.bytes);
    }
    let d = j.sync.get_mut().unwrap_or_else(|e| e.into_inner());
    g_clear_error(&mut d.error);
}

/// On the thread: the job is over (error taken); the caller wakes
unsafe fn job_done(j: *mut Job, error: *mut c_void) {
    {
        let mut d = (*j).sync.lock().unwrap_or_else(|e| e.into_inner());
        if d.error.is_null() {
            d.error = error;
        } else if !error.is_null() {
            glib::g_error_free(error);
        }
        d.done = true;
        (*j).cond.notify_one();
    }
    job_unref(j);
}

/// On the thread: the machine's client, connected the first time or after
/// the connection was lost. Without a shared connection a call the main
/// thread waits for (no_login) fails at once while the session opens.
unsafe fn mount_client(m: *mut Mount, no_login: bool, error: *mut *mut c_void) -> *mut c_void {
    if (*m).closed {
        set_error(error, IO_ERROR_NOT_CONNECTED, &tr("the machine is disconnected"));
        return null_mut();
    }
    if !(*m).client.is_null() && sftp_client_is_open((*m).client.cast()) == 0 {
        sftp_client_free((*m).client.cast());
        (*m).client = null_mut();
    }
    if (*m).client.is_null() {
        let t = mount_target(m);
        (*m).client = sftp_client_spawn(&t, error).cast();
    }
    if !(*m).client.is_null() && no_login && sftp_client_is_ready((*m).client.cast()) == 0 {
        set_error(error, IO_ERROR_NOT_CONNECTED, &tr("the SSH connection to the machine is being opened"));
        return null_mut();
    }
    (*m).client
}

/// The job of path, or NULL (not remote: error set)
unsafe fn job_new(path: *const c_char, error: *mut *mut c_void) -> *mut Job {
    let Some((m, rel)) = find(cstr(path).unwrap_or_default()) else {
        set_error(error, IO_ERROR_NOT_SUPPORTED, &tr("not a folder of a remote machine"));
        return null_mut();
    };
    let root = (*m).root.as_ref().map_or(&b""[..], |r| r.as_bytes());
    Box::into_raw(Box::new(Job {
        refs: AtomicI32::new(1),
        m,
        remote: glib::cstring(&remote_path(root, &rel)),
        sync: Mutex::new(Done { done: false, error: null_mut() }),
        cond: Condvar::new(),
        entries: null_mut(),
        info: std::mem::zeroed(),
        offset: 0,
        max: 0,
        size: 0,
        bytes: null_mut(),
        remote2: None,
        mode: 0,
        replace: false,
        op: 0,
        no_login: !ssh_session_shares_connection() && g_main_context_is_owner(g_main_context_default()) != 0,
        waiting: 0,
    }))
}

/// Run func on the thread with j and wait (at most TIMEOUT_US). true when
/// the job is done: its results are there.
unsafe fn job_run(j: *mut Job, func: SourceFunc, cancel: *mut c_void, error: *mut *mut c_void) -> bool {
    let ctx = {
        let mut st = state();
        if st.thread.as_ref().is_some_and(|(_, id)| *id == std::thread::current().id()) {
            drop(st);
            // it would wait for itself
            set_error(error, IO_ERROR_WOULD_BLOCK, c"vfs call on its own thread");
            return false;
        }
        thread_context(&mut st)
    };
    (*j).refs.fetch_add(1, Ordering::SeqCst);
    g_main_context_invoke(ctx, func, j.cast());
    let deadline = g_get_monotonic_time() + TIMEOUT_US;
    let mut d = (*j).sync.lock().unwrap_or_else(|e| e.into_inner());
    while !d.done {
        let now = g_get_monotonic_time();
        if now >= deadline || g_cancellable_is_cancelled(cancel) != 0 {
            break;
        }
        let wait = (deadline.min(now + POLL_US) - now).max(0) as u64;
        d = (*j).cond.wait_timeout(d, std::time::Duration::from_micros(wait)).unwrap_or_else(|e| e.into_inner()).0;
    }
    let done = d.done;
    let mut local = if done { std::mem::replace(&mut d.error, null_mut()) } else { null_mut() };
    drop(d);
    if !done && g_cancellable_set_error_if_cancelled(cancel, &mut local) == 0 {
        set_error(&mut local, IO_ERROR_TIMED_OUT, &tr("the remote machine does not answer"));
    }
    if local.is_null() {
        return true;
    }
    g_propagate_error(error, local);
    false
}

// ---------------------------------------------------------------------------
// List
// ---------------------------------------------------------------------------

struct LinkStat {
    j: *mut Job,
    e: *mut VfsEntry,
}

unsafe extern "C" fn on_link_stat(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let ls = Box::from_raw(data.cast::<LinkStat>());
    let mut a: SftpAttrs = std::mem::zeroed();
    if sftp_client_stat_finish(res, &mut a, null_mut()) != 0 {
        // a dangling link stays a file
        (*ls.e).is_dir = sftp_attrs_is_dir(&a) as Gboolean;
        if a.flags & SFTP_ATTR_SIZE != 0 {
            (*ls.e).size = a.size as i64;
        }
        if a.flags & SFTP_ATTR_ACMODTIME != 0 {
            (*ls.e).mtime = a.mtime as i64;
        }
    }
    let j = ls.j;
    (*j).waiting -= 1;
    if (*j).waiting == 0 {
        job_done(j, null_mut());
    }
}

unsafe extern "C" fn on_listed(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let j = data.cast::<Job>();
    let mut error = null_mut();
    let list = sftp_client_list_finish(res, &mut error);
    if list.is_null() {
        job_done(j, error);
        return;
    }
    (*j).entries = g_ptr_array_new_full((*list).len, Some(entry_free));
    (*j).waiting = 1; // this function
    let remote = (*j).remote.as_bytes();
    for &item in glib::ptr_array_items::<SftpEntry>(list) {
        let s = &*item;
        let e = glib::g_malloc0(std::mem::size_of::<VfsEntry>()).cast::<VfsEntry>();
        (*e).name = glib::g_strdup(s.name);
        (*e).is_dir = sftp_attrs_is_dir(&s.attrs) as Gboolean;
        (*e).is_link = sftp_attrs_is_link(&s.attrs) as Gboolean;
        (*e).size = if s.attrs.flags & SFTP_ATTR_SIZE != 0 { s.attrs.size as i64 } else { 0 };
        (*e).mtime = if s.attrs.flags & SFTP_ATTR_ACMODTIME != 0 { s.attrs.mtime as i64 } else { 0 };
        glib::g_ptr_array_add((*j).entries, e.cast());
        if (*e).is_link != 0 && !(*(*j).m).client.is_null() {
            // a link to a folder opens as one
            let ls = Box::into_raw(Box::new(LinkStat { j, e }));
            (*j).waiting += 1;
            let name = cstr(s.name).unwrap_or_default();
            let full = match remote {
                b"." => name.to_vec(),
                b"/" => [b"/", name].concat(),
                _ => [remote, b"/", name].concat(),
            };
            let full = glib::cstring(&full);
            sftp_client_stat_async((*(*j).m).client.cast(), full.as_ptr(), 1, null_mut(), Some(on_link_stat), ls.cast());
        }
    }
    glib::g_ptr_array_unref(list);
    (*j).waiting -= 1;
    if (*j).waiting == 0 {
        job_done(j, null_mut());
    }
}

unsafe extern "C" fn run_list(data: *mut c_void) -> Gboolean {
    let j = data.cast::<Job>();
    let mut error = null_mut();
    let c = mount_client((*j).m, (*j).no_login, &mut error);
    if c.is_null() {
        job_done(j, error);
    } else {
        sftp_client_list_async(c.cast(), (*j).remote.as_ptr(), null_mut(), Some(on_listed), j.cast());
    }
    0
}

/// What the last listings and stats said of each path (vfs_peek())
static KNOWN: Mutex<Option<HashMap<Vec<u8>, KnownEntry>>> = Mutex::new(None);

struct KnownEntry(VfsEntry);
// SAFETY: the copies kept have no name (NULL)
unsafe impl Send for KnownEntry {}

fn know(path: &[u8], e: &VfsEntry) {
    let mut copy = *e;
    copy.name = null_mut();
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let map = known.get_or_insert_with(HashMap::new);
    if map.len() >= KNOWN_MAX {
        map.clear(); // bounded
    }
    map.insert(path.to_vec(), KnownEntry(copy));
}

/// command run in the remote folder of j
unsafe fn command_in(j: *const Job, command: *const c_char) -> CString {
    let dir = ssh_session_quote((*j).remote.as_bytes());
    let line = [b"cd ", &dir[..], b" && { ", cstr(command).unwrap_or_default(), b"; }"].concat();
    glib::cstring(&line)
}

/// # Safety
/// `path` and `command` are C strings; `input` NULL or a GBytes; `cancel`
/// NULL or a GCancellable; `status` a gint location; `out` a GBytes*
/// location; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_exec(path: *const c_char, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean {
    *out = null_mut();
    let j = job_new(path, error); // the mount and the remote path; not run on the thread
    if j.is_null() {
        return 0;
    }
    let t = mount_target((*j).m);
    let line = command_in(j, command);
    let ok = ssh_exec_sync(&t, line.as_ptr(), input, cancel, status, out, error);
    job_unref(j);
    ok
}

/// vfs_exec() of command in path, input (if any) on its standard input:
/// the output (None for none) and the exit status; the error when it could
/// not run (None when it failed without one)
pub fn vfs_exec_bytes(path: &[u8], command: &[u8], input: Option<&gtk4::glib::Bytes>, cancel: Option<&gtk4::gio::Cancellable>)
                      -> Result<(Option<gtk4::glib::Bytes>, c_int), Option<gtk4::glib::Error>> {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    let (path, command) = (glib::cstring(path), glib::cstring(command));
    let mut status = 0;
    let (mut out, mut error) = (null_mut(), null_mut());
    let cancel = ToGlibPtr::<*mut gtk4::gio::ffi::GCancellable>::to_glib_none(&cancel).0;
    let input = ToGlibPtr::<*const gtk4::glib::ffi::GBytes>::to_glib_none(&input).0;
    // SAFETY: C strings, a GBytes or NULL kept alive by the caller, a
    // GCancellable or NULL, locations; the output is a new GBytes or NULL,
    // the error a new GError or NULL
    unsafe {
        let ran = vfs_exec(path.as_ptr(), command.as_ptr(), input.cast_mut().cast(), cancel.cast(), &mut status, &mut out, &mut error) != 0;
        let out: Option<gtk4::glib::Bytes> = from_glib_full(out.cast::<gtk4::glib::ffi::GBytes>());
        let error: Option<gtk4::glib::Error> = from_glib_full(error.cast::<gtk4::glib::ffi::GError>());
        if ran { Ok((out, status)) } else { Err(error) }
    }
}

/// vfs_exec() of command in path, with no input: the output (None for
/// none) and the exit status; the error when it could not run (an empty
/// G_IO_ERROR_FAILED when none was given)
pub fn vfs_exec_output(path: &[u8], command: &[u8], cancel: Option<&gtk4::gio::Cancellable>)
                       -> Result<(Option<gtk4::glib::Bytes>, c_int), gtk4::glib::Error> {
    vfs_exec_bytes(path, command, None, cancel)
        .map_err(|e| e.unwrap_or_else(|| gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::Failed, "")))
}

/// The local folder of the mount path is in
pub fn vfs_mount_of(path: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: the mount found holds a ref, given back
    unsafe {
        let (m, _) = find(path)?;
        let local = (*m).local.clone();
        mount_unref(m);
        Some(local)
    }
}

/// # Safety
/// `path` is a C string; `cancel` NULL or a GCancellable; `error` NULL or
/// a GError location.
pub unsafe extern "C" fn vfs_remote_absolute(path: *const c_char, cancel: *mut c_void, error: *mut *mut c_void) -> *mut c_char {
    let mut status = 0;
    let mut out = null_mut();
    if vfs_exec(path, c"pwd -P".as_ptr(), null_mut(), cancel, &mut status, &mut out, error) == 0 {
        return null_mut();
    }
    let mut len = 0usize;
    let data = g_bytes_get_data(out, &mut len).cast::<u8>();
    let abs = if status == 0 && !data.is_null() {
        let d = std::slice::from_raw_parts(data, len);
        let d = &d[..d.iter().position(|&c| c == 0).unwrap_or(d.len())]; // g_strndup()
        Some(glib::strip(d).to_vec())
    } else {
        None
    };
    g_bytes_unref(out);
    match abs {
        Some(a) if a.first() == Some(&b'/') => strdup(&a),
        _ => {
            set_error(error, IO_ERROR_FAILED, &tr("the folder of the machine cannot be found"));
            null_mut()
        }
    }
}

/// # Safety
/// `path` and `command` are C strings; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_command_argv(path: *const c_char, command: *const c_char, error: *mut *mut c_void) -> *mut GPtrArray {
    let j = job_new(path, error);
    if j.is_null() {
        return null_mut();
    }
    let t = mount_target((*j).m);
    let argv = ssh_session_argv(&t, 0);
    glib::g_ptr_array_add(argv, strdup(command_in(j, command).as_bytes()).cast());
    job_unref(j);
    argv
}

/// vfs_remote_absolute() of a Rust path: the absolute path there of the
/// machine's folder path, or the error (None when it failed without one)
pub fn vfs_remote_dir(path: &[u8]) -> Result<Vec<u8>, Option<gtk4::glib::Error>> {
    let path = glib::cstring(path);
    let mut error: *mut c_void = null_mut();
    // SAFETY: a C string and a location; the result and the error are ours
    unsafe {
        let abs = vfs_remote_absolute(path.as_ptr(), null_mut(), &mut error);
        let e: Option<gtk4::glib::Error> = gtk4::glib::translate::from_glib_full(error.cast::<gtk4::glib::ffi::GError>());
        glib::take(abs).ok_or(e)
    }
}

/// vfs_command_argv() of Rust strings: the words running command in path
/// on its machine, or the error (None when it failed without one)
pub fn vfs_command_words(path: &[u8], command: &[u8]) -> Result<Vec<Vec<u8>>, Option<gtk4::glib::Error>> {
    let (path, command) = (glib::cstring(path), glib::cstring(command));
    let mut error: *mut c_void = null_mut();
    // SAFETY: C strings and a location; the array (of C strings) and the
    // error are ours
    unsafe {
        let argv = vfs_command_argv(path.as_ptr(), command.as_ptr(), &mut error);
        let e: Option<gtk4::glib::Error> = gtk4::glib::translate::from_glib_full(error.cast::<gtk4::glib::ffi::GError>());
        if argv.is_null() {
            return Err(e);
        }
        let words = (0..(*argv).len as usize)
            .map(|i| cstr((*(*argv).pdata.add(i)).cast()).unwrap_or_default().to_vec())
            .collect();
        glib::g_ptr_array_unref(argv);
        Ok(words)
    }
}

/// # Safety
/// `path` and `command` are C strings; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_spawn(path: *const c_char, command: *const c_char, error: *mut *mut c_void) -> *mut c_void {
    let j = job_new(path, error);
    if j.is_null() {
        return null_mut();
    }
    let t = mount_target((*j).m);
    let line = command_in(j, command);
    let p = ssh_spawn(&t, line.as_ptr(), error);
    job_unref(j);
    p
}

/// vfs_spawn() of command in path: the process, None when it could not
/// start
pub fn vfs_spawn_process(path: &[u8], command: &[u8]) -> Option<crate::core::ssh_process::Process> {
    let (path, command) = (glib::cstring(path), glib::cstring(command));
    // SAFETY: C strings; the process returned (or NULL) is owned by the
    // result
    unsafe { crate::core::ssh_process::Process::from_raw(vfs_spawn(path.as_ptr(), command.as_ptr(), null_mut()).cast()) }
}

/// # Safety
/// `path` is NULL or a C string; `e` a VfsEntry to fill.
pub unsafe extern "C" fn vfs_peek(path: *const c_char, e: *mut VfsEntry) -> Gboolean {
    let Some(p) = cstr(path) else { return 0 };
    let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    match known.as_ref().and_then(|m| m.get(p)) {
        Some(k) => {
            *e = k.0;
            1
        }
        None => 0,
    }
}

/// # Safety
/// `path` is a C string; `cancel` NULL or a GCancellable; `error` NULL or
/// a GError location.
pub unsafe extern "C" fn vfs_list(path: *const c_char, cancel: *mut c_void, error: *mut *mut c_void) -> *mut GPtrArray {
    let j = job_new(path, error);
    if j.is_null() {
        return null_mut();
    }
    let mut out = null_mut();
    if job_run(j, run_list, cancel, error) {
        let _d = (*j).sync.lock().unwrap_or_else(|e| e.into_inner());
        out = std::mem::replace(&mut (*j).entries, null_mut());
    }
    job_unref(j);
    if !out.is_null() {
        for &e in glib::ptr_array_items::<VfsEntry>(out) {
            let full = glib::take(g_build_filename(path, (*e).name, null_mut::<c_char>())).unwrap_or_default();
            know(&full, &*e);
        }
    }
    out
}

/// An entry of vfs_list_entries()
#[derive(Debug, Clone, Default)]
pub struct VfsListEntry {
    pub name: Vec<u8>,
    pub is_dir: bool,
    pub is_link: bool,
    pub mtime: i64,
    pub size: i64,
}

/// vfs_list() of a remote folder: its entries, or the error (None when it
/// failed without one)
pub fn vfs_list_entries(path: &[u8], cancel: Option<&gtk4::gio::Cancellable>) -> Result<Vec<VfsListEntry>, Option<gtk4::glib::Error>> {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    let path = glib::cstring(path);
    let mut error = null_mut();
    let cancel = ToGlibPtr::<*mut gtk4::gio::ffi::GCancellable>::to_glib_none(&cancel).0;
    // SAFETY: a C string, NULL or a GCancellable; the array returned is
    // ours, its items VfsEntry, released here
    unsafe {
        let list = vfs_list(path.as_ptr(), cancel.cast(), &mut error);
        if list.is_null() {
            return Err((!error.is_null()).then(|| from_glib_full(error.cast::<gtk4::glib::ffi::GError>())));
        }
        let out = glib::ptr_array_items::<VfsEntry>(list)
            .iter()
            .map(|&v| {
                let v = &*v;
                VfsListEntry { name: cstr(v.name).unwrap_or_default().to_vec(), is_dir: v.is_dir != 0, is_link: v.is_link != 0, mtime: v.mtime, size: v.size }
            })
            .collect();
        glib::g_ptr_array_unref(list);
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Stat, read
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_stat(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let j = data.cast::<Job>();
    let mut a: SftpAttrs = std::mem::zeroed();
    let mut error = null_mut();
    if sftp_client_stat_finish(res, &mut a, &mut error) != 0 {
        (*j).info.is_dir = sftp_attrs_is_dir(&a) as Gboolean;
        (*j).info.size = if a.flags & SFTP_ATTR_SIZE != 0 { a.size as i64 } else { 0 };
        (*j).info.mtime = if a.flags & SFTP_ATTR_ACMODTIME != 0 { a.mtime as i64 } else { 0 };
    }
    job_done(j, error);
}

unsafe extern "C" fn run_stat(data: *mut c_void) -> Gboolean {
    let j = data.cast::<Job>();
    let mut error = null_mut();
    let c = mount_client((*j).m, (*j).no_login, &mut error);
    if c.is_null() {
        job_done(j, error);
    } else {
        sftp_client_stat_async(c.cast(), (*j).remote.as_ptr(), 1, null_mut(), Some(on_stat), j.cast());
    }
    0
}

/// # Safety
/// `path` is a C string; `e` NULL or a VfsEntry to fill; `cancel` NULL or
/// a GCancellable; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_stat(path: *const c_char, e: *mut VfsEntry, cancel: *mut c_void, error: *mut *mut c_void) -> Gboolean {
    let j = job_new(path, error);
    if j.is_null() {
        return 0;
    }
    let ok = job_run(j, run_stat, cancel, error);
    if ok && !e.is_null() {
        {
            let _d = (*j).sync.lock().unwrap_or_else(|e| e.into_inner());
            *e = (*j).info;
            (*e).name = null_mut();
        }
        know(cstr(path).unwrap_or_default(), &*e);
    }
    job_unref(j);
    ok as Gboolean
}

unsafe extern "C" fn on_read(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let j = data.cast::<Job>();
    let mut error = null_mut();
    (*j).bytes = sftp_client_read_finish(res, &mut (*j).size, &mut error);
    job_done(j, error);
}

unsafe extern "C" fn run_read(data: *mut c_void) -> Gboolean {
    let j = data.cast::<Job>();
    let mut error = null_mut();
    let c = mount_client((*j).m, (*j).no_login, &mut error);
    if c.is_null() {
        job_done(j, error);
    } else {
        sftp_client_read_range_async(c.cast(), (*j).remote.as_ptr(), (*j).offset, (*j).max, null_mut(), Some(on_read), j.cast());
    }
    0
}

/// # Safety
/// As vfs_read_range().
pub unsafe extern "C" fn vfs_read(path: *const c_char, max: u64, size: *mut u64, cancel: *mut c_void, error: *mut *mut c_void) -> *mut c_void {
    vfs_read_range(path, 0, max, size, cancel, error)
}

/// # Safety
/// `path` is a C string; `size` NULL or a guint64 location; `cancel` NULL
/// or a GCancellable; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_read_range(path: *const c_char, offset: u64, max: u64, size: *mut u64, cancel: *mut c_void, error: *mut *mut c_void) -> *mut c_void {
    if !size.is_null() {
        *size = 0;
    }
    let j = job_new(path, error);
    if j.is_null() {
        return null_mut();
    }
    (*j).offset = offset;
    (*j).max = max;
    let mut out = null_mut();
    if job_run(j, run_read, cancel, error) {
        let _d = (*j).sync.lock().unwrap_or_else(|e| e.into_inner());
        out = std::mem::replace(&mut (*j).bytes, null_mut());
        if !size.is_null() {
            *size = (*j).size;
        }
    }
    job_unref(j);
    out
}

/// # Safety
/// `error` is NULL or a GError.
pub unsafe extern "C" fn vfs_error_is_connection(error: *const c_void) -> Gboolean {
    if error.is_null() {
        return 0;
    }
    let e = &*error.cast::<glib::GErrorHead>();
    (e.domain == g_io_error_quark()
        && matches!(
            e.code,
            IO_ERROR_NOT_CONNECTED
                | IO_ERROR_CLOSED
                | IO_ERROR_TIMED_OUT
                | IO_ERROR_BROKEN_PIPE
                | IO_ERROR_INVALID_DATA
                | IO_ERROR_NOT_SUPPORTED
                | IO_ERROR_WOULD_BLOCK
        )) as Gboolean
}

// ---------------------------------------------------------------------------
// Write, make, remove, rename
// ---------------------------------------------------------------------------

const OP_WRITE: c_int = 0;
const OP_MKDIR: c_int = 1;
const OP_REMOVE: c_int = 2;
const OP_RMDIR: c_int = 3;
const OP_RENAME: c_int = 4;

const FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;

extern "C" {
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_test(path: *const c_char, test: c_int) -> Gboolean;
    fn g_path_get_dirname(path: *const c_char) -> *mut c_char;
}

unsafe extern "C" fn on_plain(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut error = null_mut();
    sftp_client_finish(res, &mut error);
    job_done(data.cast(), error);
}

unsafe extern "C" fn run_plain(data: *mut c_void) -> Gboolean {
    let j = data.cast::<Job>();
    let mut error = null_mut();
    let c = mount_client((*j).m, (*j).no_login, &mut error);
    if c.is_null() {
        job_done(j, error);
        return 0;
    }
    let remote = (*j).remote.as_ptr();
    match (*j).op {
        OP_WRITE => sftp_client_write_async(c.cast(), remote, (*j).bytes, (*j).mode, null_mut(), Some(on_plain), data),
        OP_MKDIR => sftp_client_mkdir_async(c.cast(), remote, (*j).mode, null_mut(), Some(on_plain), data),
        OP_REMOVE => sftp_client_remove_async(c.cast(), remote, null_mut(), Some(on_plain), data),
        OP_RMDIR => sftp_client_rmdir_async(c.cast(), remote, null_mut(), Some(on_plain), data),
        _ => sftp_client_rename_async(c.cast(), remote, opt_ptr(&(*j).remote2), (*j).replace as Gboolean, null_mut(), Some(on_plain), data),
    }
    0
}

unsafe fn plain(j: *mut Job, error: *mut *mut c_void) -> Gboolean {
    let ok = job_run(j, run_plain, null_mut(), error);
    job_unref(j);
    ok as Gboolean
}

/// # Safety
/// `path` is a C string; `contents` NULL or a GBytes; `error` NULL or a
/// GError location.
pub unsafe extern "C" fn vfs_write(path: *const c_char, contents: *mut c_void, mode: u32, error: *mut *mut c_void) -> Gboolean {
    let j = job_new(path, error);
    if j.is_null() {
        return 0;
    }
    (*j).op = OP_WRITE;
    (*j).bytes = if contents.is_null() { g_bytes_new(std::ptr::null(), 0) } else { g_bytes_ref(contents) };
    (*j).mode = mode;
    plain(j, error)
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_mkdir(path: *const c_char, mode: u32, error: *mut *mut c_void) -> Gboolean {
    let j = job_new(path, error);
    if j.is_null() {
        return 0;
    }
    (*j).op = OP_MKDIR;
    (*j).mode = mode;
    plain(j, error)
}

unsafe fn error_code(error: *const c_void) -> Option<c_int> {
    if error.is_null() {
        return None;
    }
    let e = &*error.cast::<glib::GErrorHead>();
    (e.domain == g_io_error_quark()).then_some(e.code)
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_mkdir_with_parents(path: *const c_char, mode: u32, error: *mut *mut c_void) -> Gboolean {
    let mut e: VfsEntry = std::mem::zeroed();
    let mut err = null_mut();
    if vfs_stat(path, &mut e, null_mut(), &mut err) != 0 {
        if e.is_dir != 0 {
            return 1;
        }
        set_error(error, IO_ERROR_EXISTS, &tr("a file of that name already exists"));
        return 0;
    }
    if error_code(err) != Some(IO_ERROR_NOT_FOUND) {
        g_propagate_error(error, err);
        return 0;
    }
    g_clear_error(&mut err);
    let parent = g_path_get_dirname(path);
    let mut ok = 1;
    if cstr(parent) != cstr(path) && vfs_is_remote(cstr(parent).unwrap_or_default()) {
        ok = vfs_mkdir_with_parents(parent, mode, error);
    }
    glib::g_free(parent.cast());
    (ok != 0 && vfs_mkdir(path, mode, error) != 0) as Gboolean
}

unsafe fn remove_one(path: *const c_char, op: c_int, error: *mut *mut c_void) -> Gboolean {
    let j = job_new(path, error);
    if j.is_null() {
        return 0;
    }
    (*j).op = op;
    plain(j, error)
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_remove(path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    remove_one(path, OP_REMOVE, error)
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_delete_tree(path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let p = glib::cstring(&strip_slashes(cstr(path).unwrap_or_default()));
    let is_mount = match find(p.as_bytes()) {
        Some((m, rel)) => {
            mount_unref(m);
            rel.is_empty()
        }
        None => false,
    };
    if is_mount {
        // never the whole folder of the machine
        set_error(error, IO_ERROR_PERMISSION_DENIED, &tr("the folder of the machine itself cannot be deleted"));
        return 0;
    }
    let mut err = null_mut();
    let mut ok = remove_one(p.as_ptr(), OP_REMOVE, &mut err) != 0; // a file, a link
    if !ok && vfs_error_is_connection(err) == 0 {
        let not_file = err; // why, if it is no folder either
        err = null_mut();
        let list = vfs_list(p.as_ptr(), null_mut(), &mut err);
        ok = !list.is_null();
        if !ok {
            g_clear_error(&mut err);
            err = not_file;
        } else {
            glib::g_error_free(not_file);
            for &e in glib::ptr_array_items::<VfsEntry>(list) {
                let child = glib::cstring(&[p.as_bytes(), b"/", cstr((*e).name).unwrap_or_default()].concat());
                ok = if (*e).is_dir != 0 && (*e).is_link == 0 { vfs_delete_tree(child.as_ptr(), &mut err) } else { remove_one(child.as_ptr(), OP_REMOVE, &mut err) } != 0;
                if !ok {
                    break;
                }
            }
            glib::g_ptr_array_unref(list);
        }
        if ok {
            ok = remove_one(p.as_ptr(), OP_RMDIR, &mut err) != 0;
        }
    }
    if !ok {
        g_propagate_error(error, err);
    }
    ok as Gboolean
}

/// # Safety
/// `from` and `to` are C strings; `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_rename(from: *const c_char, to: *const c_char, replace: Gboolean, error: *mut *mut c_void) -> Gboolean {
    let j = job_new(from, error);
    if j.is_null() {
        return 0;
    }
    let found = find(cstr(to).unwrap_or_default());
    let same = matches!(found, Some((m2, _)) if m2 == (*j).m);
    if !same {
        if let Some((m2, _)) = found {
            mount_unref(m2);
        }
        job_unref(j);
        set_error(error, IO_ERROR_NOT_SUPPORTED, &tr("a file can only be renamed on its own machine"));
        return 0;
    }
    let Some((m2, rel)) = found else { return 0 };
    let root = (*m2).root.as_ref().map_or(&b""[..], |r| r.as_bytes());
    (*j).remote2 = Some(glib::cstring(&remote_path(root, &rel)));
    mount_unref(m2);
    (*j).op = OP_RENAME;
    (*j).replace = replace != 0;
    plain(j, error)
}

/// g_file_test() of a local path; a stat over SFTP for a remote one
pub fn vfs_file_test(path: &[u8], test: c_int) -> bool {
    if path.is_empty() {
        return false;
    }
    let c = glib::cstring(path);
    let remote = vfs_is_remote(path);
    let mut e = VfsEntry { name: null_mut(), is_dir: 0, is_link: 0, mtime: 0, size: 0 };
    let mut err = null_mut();
    // SAFETY: a C string, an entry and an error location of ours; the
    // error of a failed stat freed
    unsafe {
        if !remote {
            return g_file_test(c.as_ptr(), test) != 0;
        }
        if vfs_stat(c.as_ptr(), &mut e, null_mut(), &mut err) == 0 {
            glib::g_error_free(err);
            return false;
        }
    }
    test & FILE_TEST_EXISTS != 0 || (test & FILE_TEST_IS_DIR != 0 && e.is_dir != 0) || (test & FILE_TEST_IS_REGULAR != 0 && e.is_dir == 0)
}

/// # Safety
/// `path` is a C string; `contents` a location; `len` NULL or a location;
/// `error` NULL or a GError location.
pub unsafe extern "C" fn vfs_file_get_contents(path: *const c_char, max: u64, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean {
    if !vfs_is_remote(cstr(path).unwrap_or_default()) {
        return g_file_get_contents(path, contents, len, error);
    }
    let mut size = 0u64;
    let bytes = vfs_read(path, max.wrapping_add(1), &mut size, null_mut(), error);
    if bytes.is_null() {
        return 0;
    }
    let mut n = 0usize;
    let data = g_bytes_get_data(bytes, &mut n).cast::<u8>();
    if n as u64 > max || size > max {
        g_bytes_unref(bytes);
        set_error(error, IO_ERROR_NO_SPACE, &tr("the file is too large to copy"));
        return 0;
    }
    let out = glib::g_malloc(n + 1).cast::<u8>();
    if n > 0 {
        std::ptr::copy_nonoverlapping(data, out, n);
    }
    *out.add(n) = 0;
    *contents = out.cast();
    if !len.is_null() {
        *len = n;
    }
    g_bytes_unref(bytes);
    1
}

/// vfs_write() of contents into path (mode for a new file): Ok, or the
/// error (None when it failed without one)
pub fn vfs_write_contents(path: &[u8], contents: &[u8], mode: u32) -> Result<(), Option<gtk4::glib::Error>> {
    let path = glib::cstring(path);
    let bytes = gtk4::glib::Bytes::from(contents);
    let mut error: *mut c_void = null_mut();
    // SAFETY: a C string, a GBytes of ours (vfs_write() takes its own
    // reference) and a location whose error is taken here
    unsafe {
        let raw: *const gtk4::glib::ffi::GBytes = gtk4::glib::translate::ToGlibPtr::to_glib_none(&bytes).0;
        if vfs_write(path.as_ptr(), raw as *mut c_void, mode, &mut error) != 0 {
            return Ok(());
        }
        Err((!error.is_null()).then(|| gtk4::glib::translate::from_glib_full(error.cast::<gtk4::glib::ffi::GError>())))
    }
}

/// vfs_file_get_contents() of path (at most max bytes when remote): its
/// bytes, or the error (None when it failed without one)
pub fn vfs_file_contents(path: &[u8], max: u64) -> Result<Vec<u8>, Option<gtk4::glib::Error>> {
    let path = glib::cstring(path);
    let mut text: *mut c_char = null_mut();
    let mut len = 0usize;
    let mut error: *mut c_void = null_mut();
    // SAFETY: a C string and locations; the text (len bytes) and the error
    // are ours, taken here
    unsafe {
        if vfs_file_get_contents(path.as_ptr(), max, &mut text, &mut len, &mut error) == 0 {
            return Err((!error.is_null()).then(|| gtk4::glib::translate::from_glib_full(error.cast::<gtk4::glib::ffi::GError>())));
        }
        let out = if text.is_null() { Vec::new() } else { std::slice::from_raw_parts(text.cast::<u8>(), len).to_vec() };
        glib::g_free(text.cast());
        Ok(out)
    }
}
