//! Remote files over SFTP on a thread of their own (core/vfs.rs): the
//! mounts, the thread and its calls, listing, stat, reading, commands and
//! the writes. The calls block: worker threads, or the main thread for
//! what the user waits for.
#![forbid(unsafe_code)]

use crate::core::sftp_client::{Sftp, SftpStat};
use crate::core::ssh_process::Process;
use crate::core::ssh_session::{
    ssh_exec_sync, ssh_session_argv, ssh_session_quote, ssh_session_shares_connection, ssh_spawn,
};
pub use crate::core::ssh_target::SshTarget;
use crate::gettext::tr;
use crate::glib as g;
use gtk4::gio::{Cancellable, IOErrorEnum};
use gtk4::glib::{self, Bytes, Error, MainContext, MainLoop};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_int, CStr, CString};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(60); // a call gives up after that
const POLL: Duration = Duration::from_millis(100); // how often a waiting call looks at its cancellable
const KNOWN_MAX: usize = 50000;

const FILE_TEST_IS_REGULAR: c_int = glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const FILE_TEST_IS_DIR: c_int = glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const FILE_TEST_EXISTS: c_int = glib::ffi::G_FILE_TEST_EXISTS as c_int;

fn io_error(code: IOErrorEnum, message: &CStr) -> Error {
    Error::new(code, &message.to_string_lossy())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// The mounts and the thread
// ---------------------------------------------------------------------------

/// A machine's folder. Its session lives on the thread (SESSIONS).
struct Mount {
    id: u64,
    local: Vec<u8>,
    key: Vec<u8>, // local as local_key(): what paths are compared with
    target: SshTarget,
    root: Vec<u8>,
    closed: AtomicBool, // unmounted: no new connection (thread)
}

struct Worker {
    context: MainContext,
    main_loop: MainLoop,
    handle: std::thread::JoinHandle<()>,
}

/// The mounts and the thread (lock: mounts, and starting the thread)
struct State {
    mounts: Vec<Arc<Mount>>,
    worker: Option<Worker>,
}

static STATE: Mutex<State> = Mutex::new(State { mounts: Vec::new(), worker: None });
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// On the thread: the session of each mount, by its id, from its first
    /// call on
    static SESSIONS: RefCell<HashMap<u64, Rc<Sftp>>> = RefCell::new(HashMap::new());
}

/// The thread's context, the thread started the first time
fn thread_context(st: &mut State) -> MainContext {
    let worker = st.worker.get_or_insert_with(|| {
        let context = MainContext::new();
        let main_loop = MainLoop::new(Some(&context), false);
        let (ctx, run) = (context.clone(), main_loop.clone());
        let handle = std::thread::Builder::new()
            .name("vfs".into())
            .spawn(move || ctx.with_thread_default(|| run.run()).expect("the vfs context"))
            .expect("vfs thread");
        Worker { context, main_loop, handle }
    });
    worker.context.clone()
}

/// Run func on the thread, after what was already given to it
fn invoke(context: &MainContext, func: impl FnOnce() + Send + 'static) {
    context.invoke_with_priority(glib::Priority::DEFAULT, func);
}

/// path without its trailing '/' (but "/")
fn strip_slashes(path: &[u8]) -> &[u8] {
    let mut n = path.len();
    while n > 1 && path[n - 1] == b'/' {
        n -= 1;
    }
    &path[..n]
}

/// A local path as compared with the mounts: on Windows '\\' is a separator
/// too (g_build_filename() makes them), so it becomes '/'; without its
/// trailing '/'. The part under a mount then is the remote path with '/'.
fn local_key(path: &[u8]) -> Vec<u8> {
    let path = strip_slashes(g::until_nul(path));
    if !cfg!(windows) {
        return path.to_vec();
    }
    let p: Vec<u8> = path.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect();
    strip_slashes(&p).to_vec()
}

/// path is prefix or below it: what follows it, without leading '/'
fn under<'a>(path: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let mut r = path.strip_prefix(prefix)?;
    if !matches!(r.first(), None | Some(b'/')) {
        return None;
    }
    while let Some(rest) = r.strip_prefix(b"/") {
        r = rest;
    }
    Some(r)
}

/// The mount path is in and what follows it
fn find(path: &[u8]) -> Option<(Arc<Mount>, Vec<u8>)> {
    let key = local_key(path);
    if key.is_empty() {
        return None;
    }
    let st = lock(&STATE);
    st.mounts.iter().find_map(|m| under(&key, &m.key).map(|rest| (Arc::clone(m), strip_slashes(rest).to_vec())))
}

/// Close a mount taken out of the list, on the thread
fn close_mount(st: &mut State, m: Arc<Mount>) {
    invoke(&thread_context(st), move || {
        m.closed.store(true, Ordering::SeqCst);
        let session = SESSIONS.with_borrow_mut(|s| s.remove(&m.id));
        drop(session); // not in the borrow: the calls waiting end here
    });
}

/// See the folder remote_root of the machine target at the folder local
pub fn vfs_mount(local: &[u8], target: &SshTarget, remote_root: Option<&[u8]>) {
    let local = g::until_nul(local);
    if target.host().is_empty() {
        return;
    }
    let m = Mount {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        local: strip_slashes(local).to_vec(),
        key: local_key(local),
        target: target.clone(),
        root: g::until_nul(remote_root.unwrap_or_default()).to_vec(),
        closed: AtomicBool::new(false),
    };
    let mut st = lock(&STATE);
    if let Some(i) = st.mounts.iter().position(|old| old.key == m.key) {
        if st.mounts[i].target == m.target && st.mounts[i].root == m.root {
            return; // the same: its connection goes on
        }
        let old = st.mounts.remove(i);
        close_mount(&mut st, old);
    }
    st.mounts.push(Arc::new(m));
}

/// Forget the mount of the local folder; its connection closes
pub fn vfs_unmount(local: &[u8]) {
    let key = local_key(local);
    let mut st = lock(&STATE);
    if let Some(i) = st.mounts.iter().position(|m| m.key == key) {
        let m = st.mounts.remove(i);
        close_mount(&mut st, m);
    }
}

/// The path is in the folder of a remote machine
pub fn vfs_is_remote(path: &[u8]) -> bool {
    find(path).is_some()
}

/// The local folder of the mount path is in
pub fn vfs_mount_of(path: &[u8]) -> Option<Vec<u8>> {
    find(path).map(|(m, _)| m.local.clone())
}

/// Close every mount and stop the thread (not from the vfs thread)
pub fn vfs_shutdown() {
    let worker = {
        let mut st = lock(&STATE);
        while let Some(m) = st.mounts.pop() {
            close_mount(&mut st, m);
        }
        st.worker.take()
    };
    let Some(Worker { context, main_loop, handle }) = worker else { return };
    invoke(&context, move || main_loop.quit()); // after the closes
    let _ = handle.join();
}

/// The SFTP path of rel in remote_root
pub fn vfs_remote_path(remote_root: &[u8], rel: &[u8]) -> Vec<u8> {
    let root = strip_slashes(remote_root);
    let base = if root == b"~" { b"" } else { root.strip_prefix(b"~/").unwrap_or(root) };
    let mut sub = strip_slashes(rel);
    while let Some(rest) = sub.strip_prefix(b"/") {
        sub = rest;
    }
    if base.is_empty() {
        if sub.is_empty() {
            b".".to_vec()
        } else {
            sub.to_vec()
        } // the server starts in the home folder
    } else if sub.is_empty() {
        base.to_vec()
    } else if base == b"/" {
        [b"/", sub].concat()
    } else {
        [base, b"/", sub].concat()
    }
}

/// A remote path: its mount, and where it is on the machine
struct Place {
    mount: Arc<Mount>,
    remote: CString,
}

/// Where path is; the error when it is on no machine
fn place(path: &[u8]) -> Result<Place, Error> {
    let Some((mount, rel)) = find(path) else {
        return Err(io_error(IOErrorEnum::NotSupported, &tr("not a folder of a remote machine")));
    };
    let remote = g::cstring(&vfs_remote_path(&mount.root, &rel));
    Ok(Place { mount, remote })
}

// ---------------------------------------------------------------------------
// Calls: a job run on the thread, waited for by the caller
// ---------------------------------------------------------------------------

/// Where the thread leaves the result of a call
struct Slot<T> {
    result: Mutex<Option<Result<T, Error>>>,
    filled: Condvar,
}

/// Gives the result of a call to its caller, once
struct Reply<T>(Arc<Slot<T>>);

impl<T> Reply<T> {
    fn send(self, result: Result<T, Error>) {
        *lock(&self.0.result) = Some(result);
        self.0.filled.notify_one();
    }
}

/// On the thread: the machine's session, connected the first time or after
/// the connection was lost. Without a shared connection a call the main
/// thread waits for (no_login) fails at once while the session opens.
fn session(m: &Mount, no_login: bool) -> Result<Rc<Sftp>, Error> {
    if m.closed.load(Ordering::SeqCst) {
        return Err(io_error(IOErrorEnum::NotConnected, &tr("the machine is disconnected")));
    }
    let known = SESSIONS.with_borrow(|s| s.get(&m.id).cloned());
    let session = match known.filter(|s| s.is_open()) {
        Some(s) => s,
        None => {
            let lost = SESSIONS.with_borrow_mut(|s| s.remove(&m.id));
            drop(lost);
            let new = Rc::new(Sftp::open(&m.target)?);
            SESSIONS.with_borrow_mut(|s| s.insert(m.id, Rc::clone(&new)));
            new
        }
    };
    if no_login && !session.is_ready() {
        return Err(io_error(IOErrorEnum::NotConnected, &tr("the SSH connection to the machine is being opened")));
    }
    Ok(session)
}

/// Run func on the thread with the session of path, and wait (at most
/// TIMEOUT) for what it replies
fn call<T, F>(path: &[u8], cancel: Option<&Cancellable>, func: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: FnOnce(&Sftp, Place, Reply<T>) + Send + 'static,
{
    let place = place(path)?;
    let no_login = !ssh_session_shares_connection() && MainContext::default().is_owner();
    let context = {
        let mut st = lock(&STATE);
        if st.worker.as_ref().is_some_and(|w| w.handle.thread().id() == std::thread::current().id()) {
            // it would wait for itself
            return Err(io_error(IOErrorEnum::WouldBlock, c"vfs call on its own thread"));
        }
        thread_context(&mut st)
    };
    let slot = Arc::new(Slot { result: Mutex::new(None), filled: Condvar::new() });
    let reply = Reply(Arc::clone(&slot));
    invoke(&context, move || match session(&place.mount, no_login) {
        Ok(s) => func(&s, place, reply),
        Err(e) => reply.send(Err(e)),
    });
    let deadline = Instant::now() + TIMEOUT;
    let mut result = lock(&slot.result);
    loop {
        if let Some(r) = result.take() {
            return r;
        }
        if let Some(c) = cancel {
            c.set_error_if_cancelled()?;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io_error(IOErrorEnum::TimedOut, &tr("the remote machine does not answer")));
        }
        result = slot.filled.wait_timeout(result, left.min(POLL)).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// The error is of the connection, not the server's answer
pub fn vfs_error_is_connection(error: &Error) -> bool {
    matches!(
        error.kind::<IOErrorEnum>(),
        Some(
            IOErrorEnum::NotConnected
                | IOErrorEnum::Closed
                | IOErrorEnum::TimedOut
                | IOErrorEnum::BrokenPipe // and CONNECTION_CLOSED
                | IOErrorEnum::InvalidData
                | IOErrorEnum::NotSupported
                | IOErrorEnum::WouldBlock
        )
    )
}

// ---------------------------------------------------------------------------
// List, stat, read
// ---------------------------------------------------------------------------

/// What is known of a remote file
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VfsStat {
    pub is_dir: bool,
    pub mtime: i64,
    pub size: i64,
}

/// An entry of vfs_list_entries()
#[derive(Debug, Clone, Default)]
pub struct VfsListEntry {
    pub name: Vec<u8>,
    pub is_dir: bool, // of its target for a link
    pub is_link: bool,
    pub mtime: i64,
    pub size: i64,
}

/// What the last listings and stats said of each path (vfs_peek())
static KNOWN: Mutex<Option<HashMap<Vec<u8>, VfsStat>>> = Mutex::new(None);

fn know(path: &[u8], stat: VfsStat) {
    let mut known = lock(&KNOWN);
    let map = known.get_or_insert_with(HashMap::new);
    if map.len() >= KNOWN_MAX {
        map.clear(); // bounded
    }
    map.insert(g::until_nul(path).to_vec(), stat);
}

/// What the last listing or stat said of path, at once (None: not seen yet)
pub fn vfs_peek(path: &[u8]) -> Option<VfsStat> {
    lock(&KNOWN).as_ref()?.get(g::until_nul(path)).copied()
}

/// A listing whose links are being looked at
struct Listing {
    entries: RefCell<Vec<VfsListEntry>>,
    waiting: Cell<usize>,
    reply: Cell<Option<Reply<Vec<VfsListEntry>>>>,
}

impl Listing {
    /// One thing less to wait for: replies after the last one
    fn step(&self) {
        self.waiting.set(self.waiting.get() - 1);
        if self.waiting.get() == 0 {
            if let Some(reply) = self.reply.take() {
                reply.send(Ok(self.entries.take()));
            }
        }
    }

    /// The target of the link at index i; a dangling link stays a file
    fn link_seen(&self, i: usize, target: Result<SftpStat, Error>) {
        if let Ok(t) = target {
            let e = &mut self.entries.borrow_mut()[i];
            e.is_dir = t.is_dir;
            e.size = t.size.unwrap_or(e.size);
            e.mtime = t.mtime.unwrap_or(e.mtime);
        }
        self.step();
    }
}

/// On the thread: the entries listed in a folder of the machine; a link to
/// a folder opens as one, so the targets of the links are asked for
fn listed(place: &Place, items: Vec<(Vec<u8>, SftpStat)>, reply: Reply<Vec<VfsListEntry>>) {
    let entries: Vec<VfsListEntry> = items
        .into_iter()
        .map(|(name, s)| VfsListEntry {
            name,
            is_dir: s.is_dir,
            is_link: s.is_link,
            mtime: s.mtime.unwrap_or(0),
            size: s.size.unwrap_or(0),
        })
        .collect();
    let session = SESSIONS.with_borrow(|s| s.get(&place.mount.id).cloned());
    let links: Vec<(usize, CString)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.is_link)
        .map(|(i, e)| {
            let full = match place.remote.as_bytes() {
                b"." => e.name.clone(),
                b"/" => [b"/", &e.name[..]].concat(),
                dir => [dir, b"/", &e.name].concat(),
            };
            (i, g::cstring(&full))
        })
        .collect();
    let listing =
        Rc::new(Listing { entries: RefCell::new(entries), waiting: Cell::new(1), reply: Cell::new(Some(reply)) });
    if let Some(session) = session {
        for (i, full) in links {
            listing.waiting.set(listing.waiting.get() + 1);
            let l = Rc::clone(&listing);
            session.stat(&full, move |target| l.link_seen(i, target));
        }
    }
    listing.step(); // this function
}

/// The entries of a remote folder
pub fn vfs_list_entries(path: &[u8], cancel: Option<&Cancellable>) -> Result<Vec<VfsListEntry>, Error> {
    let entries = call(path, cancel, |s, place, reply| {
        let remote = place.remote.clone();
        s.list(&remote, move |items| match items {
            Ok(items) => listed(&place, items, reply),
            Err(e) => reply.send(Err(e)),
        });
    })?;
    for e in &entries {
        know(&g::build_filename(path, &e.name), VfsStat { is_dir: e.is_dir, mtime: e.mtime, size: e.size });
    }
    Ok(entries)
}

/// The stat of a remote path, links followed
pub fn vfs_stat(path: &[u8], cancel: Option<&Cancellable>) -> Result<VfsStat, Error> {
    let s = call(path, cancel, |s, place, reply| s.stat(&place.remote, move |r| reply.send(r)))?;
    let stat = VfsStat { is_dir: s.is_dir, mtime: s.mtime.unwrap_or(0), size: s.size.unwrap_or(0) };
    know(path, stat);
    Ok(stat)
}

/// The first bytes of a remote file (at most max), and the file's size
pub fn vfs_read(path: &[u8], max: u64, cancel: Option<&Cancellable>) -> Result<(Bytes, u64), Error> {
    vfs_read_range(path, 0, max, cancel)
}

/// vfs_read() from offset on
pub fn vfs_read_range(path: &[u8], offset: u64, max: u64, cancel: Option<&Cancellable>) -> Result<(Bytes, u64), Error> {
    let stop = cancel.cloned(); // the transfer too, not only the wait
    call(path, cancel, move |s, place, reply| s.read(&place.remote, offset, max, stop.as_ref(), move |r| reply.send(r)))
}

/// g_file_test() of a local path; a stat over SFTP for a remote one
pub fn vfs_file_test(path: &[u8], test: c_int) -> bool {
    if path.is_empty() {
        return false;
    }
    if !vfs_is_remote(path) {
        return g::file_test(path, test);
    }
    vfs_stat(path, None).is_ok_and(|s| {
        test & FILE_TEST_EXISTS != 0
            || (test & FILE_TEST_IS_DIR != 0 && s.is_dir)
            || (test & FILE_TEST_IS_REGULAR != 0 && !s.is_dir)
    })
}

/// The bytes of path, local or remote (then at most max)
pub fn vfs_file_contents(path: &[u8], max: u64) -> Result<Vec<u8>, Error> {
    if !vfs_is_remote(path) {
        return glib::file_get_contents(g::path_from_bytes(g::until_nul(path))).map(|s| s.to_vec());
    }
    let (bytes, size) = vfs_read(path, max.saturating_add(1), None)?;
    if bytes.len() as u64 > max || size > max {
        return Err(io_error(IOErrorEnum::NoSpace, &tr("the file is too large to copy")));
    }
    Ok(bytes.to_vec())
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// The shell line running command in the folder of the machine
fn command_in(place: &Place, command: &[u8]) -> Vec<u8> {
    let dir = ssh_session_quote(place.remote.as_bytes());
    [b"cd ", &dir[..], b" && { ", g::until_nul(command), b"; }"].concat()
}

/// Run command in path, input (if any) on its standard input: its output
/// and exit status; the error when it could not run
pub fn vfs_exec_bytes(
    path: &[u8],
    command: &[u8],
    input: Option<&Bytes>,
    cancel: Option<&Cancellable>,
) -> Result<(Bytes, c_int), Error> {
    let place = place(path)?; // not run on the thread
    ssh_exec_sync(&place.mount.target, &command_in(&place, command), input, cancel)
}

/// vfs_exec_bytes() with no input
pub fn vfs_exec_output(path: &[u8], command: &[u8], cancel: Option<&Cancellable>) -> Result<(Bytes, c_int), Error> {
    vfs_exec_bytes(path, command, None, cancel)
}

/// The absolute path, on its machine, of the remote folder path
pub fn vfs_remote_dir(path: &[u8]) -> Result<Vec<u8>, Error> {
    let (out, status) = vfs_exec_output(path, b"pwd -P", None)?;
    let dir = g::strip(g::until_nul(&out));
    if status == 0 && dir.first() == Some(&b'/') {
        Ok(dir.to_vec())
    } else {
        Err(io_error(IOErrorEnum::Failed, &tr("the folder of the machine cannot be found")))
    }
}

/// The words (an ssh command) running command in path on its machine
pub fn vfs_command_words(path: &[u8], command: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let place = place(path)?;
    let mut argv = ssh_session_argv(&place.mount.target, 0);
    argv.push(command_in(&place, command));
    Ok(argv)
}

/// command started in path
pub fn vfs_spawn_process(path: &[u8], command: &[u8]) -> Result<Process, Error> {
    let place = place(path)?;
    ssh_spawn(&place.mount.target, &command_in(&place, command))
}

// ---------------------------------------------------------------------------
// Write, make, remove, rename
// ---------------------------------------------------------------------------

/// Write contents into path (mode for a new file)
pub fn vfs_write_contents(path: &[u8], contents: &[u8], mode: u32) -> Result<(), Error> {
    let contents = Bytes::from(contents);
    call(path, None, move |s, place, reply| s.write(&place.remote, &contents, mode, move |r| reply.send(r)))
}

fn mkdir(path: &[u8], mode: u32) -> Result<(), Error> {
    call(path, None, move |s, place, reply| s.mkdir(&place.remote, mode, move |r| reply.send(r)))
}

/// Make the remote folder path and its parents
pub fn vfs_mkdir_with_parents(path: &[u8], mode: u32) -> Result<(), Error> {
    match vfs_stat(path, None) {
        Ok(s) if s.is_dir => return Ok(()),
        Ok(_) => return Err(io_error(IOErrorEnum::Exists, &tr("a file of that name already exists"))),
        Err(e) if !e.matches(IOErrorEnum::NotFound) => return Err(e),
        Err(_) => {}
    }
    let parent = g::dirname(path);
    if parent != path && vfs_is_remote(&parent) {
        vfs_mkdir_with_parents(&parent, mode)?;
    }
    mkdir(path, mode)
}

/// Remove a remote file or link
pub fn vfs_remove(path: &[u8]) -> Result<(), Error> {
    call(path, None, |s, place, reply| s.remove(&place.remote, move |r| reply.send(r)))
}

/// Delete a remote file, or a folder with all it holds (links not followed)
pub fn vfs_delete_tree(path: &[u8]) -> Result<(), Error> {
    let path = strip_slashes(g::until_nul(path));
    if find(path).is_some_and(|(_, rel)| rel.is_empty()) {
        // never the whole folder of the machine
        return Err(io_error(IOErrorEnum::PermissionDenied, &tr("the folder of the machine itself cannot be deleted")));
    }
    let not_file = match vfs_remove(path) {
        Err(e) if !vfs_error_is_connection(&e) => e, // why, if it is no folder either
        done => return done,                         // a file, a link
    };
    let entries = vfs_list_entries(path, None).map_err(|_| not_file)?;
    for e in entries {
        let child = [path, b"/", &e.name].concat();
        if e.is_dir && !e.is_link {
            vfs_delete_tree(&child)?;
        } else {
            vfs_remove(&child)?;
        }
    }
    call(path, None, |s, place, reply| s.rmdir(&place.remote, move |r| reply.send(r)))
}

/// Rename a remote file on its machine; replace: over an existing one
pub fn vfs_rename(from: &[u8], to: &[u8], replace: bool) -> Result<(), Error> {
    let (source, target) = (place(from)?, place(to).ok());
    let Some(target) = target.filter(|t| Arc::ptr_eq(&t.mount, &source.mount)) else {
        return Err(io_error(IOErrorEnum::NotSupported, &tr("a file can only be renamed on its own machine")));
    };
    call(from, None, move |s, place, reply| s.rename(&place.remote, &target.remote, replace, move |r| reply.send(r)))
}
