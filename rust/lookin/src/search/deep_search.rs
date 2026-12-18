//! A deep search below a folder (search/deep_search.rs): folders read
//! one at a time in name order on this machine, or find and grep run on a
//! remote one.

use crate::core::ssh_process::{
    ssh_process_force_exit, ssh_process_free, ssh_process_get_stdin, ssh_process_get_stdout, ssh_process_wait,
};
use crate::core::vfs::{vfs_exec, vfs_is_remote, vfs_spawn};
use crate::glib::{self, Gboolean};
use crate::search::deep_query::{DeepFilter, DeepQuery};
use crate::search::deep_search_remote::{deep_remote_find_command, deep_remote_parse_entry, deep_remote_parse_matches, DeepRemoteEntry};
use crate::search::remote_search::remote_search_grep_input_command;
use crate::search::text_search::TextMatcher;
use gtk4::gio::prelude::CancellableExt;
use gtk4::gio::Cancellable;
use gtk4::glib::translate::ToGlibPtr;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::Mutex;

pub const DEEP_SEARCH_MAX_HITS: u32 = 1_000_000;

/// DeepSearchState
pub const DEEP_SEARCH_RUNNING: c_int = 0;
pub const DEEP_SEARCH_STOPPED: c_int = 2;
pub const DEEP_SEARCH_FULL: c_int = 3;
pub const DEEP_SEARCH_NO_FOLDER: c_int = 4;

const MAX_HITS: u64 = 1_000_000; // DEEP_SEARCH_MAX_HITS
const MAX_COUNT: c_uint = 9999; // DEEP_SEARCH_MAX_COUNT
const REMOTE_BATCH_FILES: usize = 256; // files whose content one grep searches

// DeepSearchState
const DONE: c_int = 1;
const STOPPED: c_int = 2;
const FULL: c_int = 3;
const NO_FOLDER: c_int = 4;

extern "C" {
    fn g_path_skip_root(file_name: *const c_char) -> *const c_char;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_data_input_stream_new(base: *mut c_void) -> *mut c_void;
    fn g_data_input_stream_read_upto(
        stream: *mut c_void,
        stop_chars: *const c_char,
        stop_chars_len: isize,
        length: *mut usize,
        cancellable: *mut c_void,
        error: *mut *mut c_void,
    ) -> *mut c_char;
    fn g_data_input_stream_read_byte(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> u8;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_object_unref(object: *mut c_void);
}

/// An entry found: its path, what it is and, when the content was
/// searched, its matches (the first one: line and column from 0, the line
/// as shown)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepHit {
    pub path: CString,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub mtime: i64,
    pub matches: c_uint,
    /// More matches than counted
    pub more: bool,
    pub line: c_int,
    pub column: c_int,
    pub length: c_int,
    pub text: Option<CString>,
}

/// Where a search is: DEEP_SEARCH_RUNNING, then how it ended; its counters
/// and the folder being read
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepSearchProgress {
    pub state: c_int,
    pub dirs: u64,
    pub entries: u64,
    pub searched: u64,
    pub bytes: u64,
    pub found: u64,
    pub unreadable: u64,
    pub binary: u64,
    pub current: Option<Vec<u8>>,
}

/// What take() shares with the worker
#[derive(Default)]
struct Shared {
    progress: DeepSearchProgress,
    pending: Vec<DeepHit>, // not taken yet
}

/// A search: run() on a worker thread, take() on another
pub struct DeepSearch {
    root: CString,
    query: DeepQuery,
    shared: Mutex<Shared>,
}

/// One run: what only the worker uses
struct Run<'a> {
    s: &'a DeepSearch,
    filter: DeepFilter,
    matcher: Option<TextMatcher>,
    root_dev: u64,
    cancel: Option<&'a Cancellable>,
}

impl Run<'_> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.s.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.is_cancelled())
    }

    /// The GCancellable for the C functions (NULL: none)
    fn cancel_ptr(&self) -> *mut c_void {
        let p: *mut gtk4::gio::ffi::GCancellable = self.cancel.to_glib_none().0;
        p.cast()
    }
}

fn is_dir_separator(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}

/// g_path_skip_root(): where the root of an absolute path ends
fn root_end(path: &[u8]) -> Option<usize> {
    let c = glib::cstring(path);
    // SAFETY: a C string; GLib returns NULL or a pointer into it
    unsafe {
        let p = g_path_skip_root(c.as_ptr());
        (!p.is_null()).then(|| p.offset_from(c.as_ptr()) as usize)
    }
}

impl DeepSearch {
    /// A search of q below root; None when the query cannot run
    pub fn new(root: &[u8], q: &DeepQuery) -> Option<DeepSearch> {
        DeepFilter::new(q)?;
        let r = glib::until_nul(root);
        let mut path = if r.is_empty() { b".".to_vec() } else { r.to_vec() };
        // No trailing separator, but a filesystem root keeps its own
        while path.len() > 1 && is_dir_separator(path[path.len() - 1]) && root_end(&path) != Some(path.len()) {
            path.pop();
        }
        Some(DeepSearch { root: glib::cstring(&path), query: q.clone(), shared: Mutex::new(Shared::default()) })
    }

    /// The folder searched (no trailing separator)
    pub fn root(&self) -> &CStr {
        &self.root
    }

    /// The entries found since the last time, and the progress
    pub fn take(&self) -> (Vec<DeepHit>, DeepSearchProgress) {
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        (std::mem::take(&mut shared.pending), shared.progress.clone())
    }

    /// Search (on a worker thread) until the end or cancel
    pub fn run(&self, cancel: Option<&Cancellable>) {
        let Some(filter) = DeepFilter::new(&self.query) else { return };
        let mut r = Run { s: self, filter, matcher: None, root_dev: 0, cancel };
        let root = self.root.as_bytes().to_vec();
        let remote = vfs_is_remote(self.root.to_bytes());
        let end = if remote {
            // SAFETY: the C functions of the remote machine, on our strings
            unsafe { run_remote(&r) }
        } else {
            match std::fs::metadata(glib::path_from_bytes(&root)).map(|m| stat_of(&m)) {
                Ok(st) if st.is_dir => {
                    r.root_dev = st.dev;
                    if r.filter.has_content() {
                        r.matcher = TextMatcher::new(self.query.content.as_deref().unwrap_or_default(), &self.query.content_opts);
                    }
                    let mut end = DONE;
                    let mut todo = VecDeque::new();
                    todo.push_front(DirTodo { path: root, depth: 1 });
                    while let Some(dir) = todo.pop_front() {
                        let go_on = !r.cancelled() && read_dir(&mut r, &dir, &mut todo);
                        if !go_on {
                            end = if r.cancelled() { STOPPED } else { FULL };
                            break;
                        }
                    }
                    end
                }
                _ => NO_FOLDER,
            }
        };
        let mut shared = r.lock();
        shared.progress.state = end;
        shared.progress.current = None;
    }
}

/// The kernel's pseudo filesystems: endless or blocking files
fn is_pseudo_dir(path: &[u8]) -> bool {
    cfg!(unix) && matches!(path, b"/proc" | b"/sys" | b"/dev")
}

/// The path below the root ("a/b.c")
fn relative<'a>(r: &Run, path: &'a [u8]) -> &'a [u8] {
    let n = r.s.root.as_bytes().len();
    let mut rel = &path[n.min(path.len())..];
    while let [c, rest @ ..] = rel {
        if !is_dir_separator(*c) {
            break;
        }
        rel = rest;
    }
    rel
}

/// Counters changed under the lock; false when the search is full
fn add_hit(r: &Run, hit: DeepHit) -> bool {
    let mut shared = r.lock();
    shared.pending.push(hit);
    shared.progress.found += 1;
    shared.progress.found < MAX_HITS
}

/// The content of a file passing the other criteria: true when it matches
/// (hit filled)
fn search_content(r: &mut Run, path: &[u8], hit: &mut DeepHit) -> bool {
    let Some(matcher) = r.matcher.as_mut() else { return false };
    let fm = matcher.search_file(path, MAX_COUNT, r.cancel);
    let found = fm.count > 0;
    {
        let mut shared = r.lock();
        shared.progress.bytes += fm.bytes_read;
        if fm.binary {
            shared.progress.binary += 1;
        } else if fm.unreadable {
            shared.progress.unreadable += 1;
        } else {
            shared.progress.searched += 1;
        }
    }
    if found {
        hit.matches = fm.count;
        hit.more = fm.capped;
        hit.line = fm.line;
        hit.column = fm.column;
        hit.length = fm.length;
        hit.text = Some(glib::cstring(&fm.text));
    }
    found
}

/// What g_lstat() gives the search
struct Stat {
    is_dir: bool,
    is_reg: bool,
    is_link: bool,
    size: u64,
    mtime: i64,
    dev: u64,
}

fn stat_of(meta: &std::fs::Metadata) -> Stat {
    let t = meta.file_type();
    #[cfg(unix)]
    let (mtime, dev) = {
        use std::os::unix::fs::MetadataExt;
        (meta.mtime(), meta.dev())
    };
    #[cfg(not(unix))]
    let (mtime, dev) = (
        match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
            Ok(Ok(d)) => d.as_secs() as i64,
            Ok(Err(e)) => -(e.duration().as_secs_f64().ceil() as i64),
            Err(_) => 0,
        },
        0, // GLib's st_dev on Windows: the drive of the path, the root's for all
    );
    Stat { is_dir: t.is_dir(), is_reg: t.is_file(), is_link: t.is_symlink(), size: meta.len(), mtime, dev }
}

fn lstat(path: &[u8]) -> Option<Stat> {
    std::fs::symlink_metadata(glib::path_from_bytes(path)).ok().map(|m| stat_of(&m))
}

/// A folder to read: its path and its depth (1: the entries of the root)
struct DirTodo {
    path: Vec<u8>,
    depth: u32,
}

/// The names in a folder, None when it cannot be read
fn dir_names(dir: &[u8]) -> Option<Vec<Vec<u8>>> {
    let entries = std::fs::read_dir(glib::path_from_bytes(dir)).ok()?;
    Some(entries.map_while(Result::ok).map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned()).collect())
}

/// Read one folder: test its entries, add its subfolders to todo (in name
/// order once popped); false when the search ends
fn read_dir(r: &mut Run, dir: &DirTodo, todo: &mut VecDeque<DirTodo>) -> bool {
    r.lock().progress.current = Some(dir.path.clone());
    let Some(mut names) = dir_names(&dir.path) else {
        r.lock().progress.unreadable += 1;
        return true;
    };
    names.sort();

    let q = &r.s.query;
    let mut go_on = true;
    let mut subdirs: Vec<DirTodo> = Vec::new();
    let mut tested = 0u64;
    for (i, name) in names.iter().enumerate() {
        if (i & 255) == 0 && r.cancelled() {
            go_on = false;
            break;
        }
        if name.first() == Some(&b'.') && !q.hidden {
            continue;
        }
        let path = glib::build_filename(&dir.path, name);
        let Some(st) = lstat(&path) else {
            r.lock().progress.unreadable += 1;
            continue;
        };
        if r.filter.excluded(relative(r, &path), st.is_dir) {
            continue;
        }
        tested += 1;
        if r.filter.match_entry(name, st.is_dir, st.size, st.mtime) {
            let mut hit = DeepHit { is_dir: st.is_dir, is_link: st.is_link, size: st.size, mtime: st.mtime, ..DeepHit::default() };
            let keep = r.matcher.is_none() || (st.is_reg && search_content(r, &path, &mut hit));
            if keep && !r.cancelled() {
                hit.path = glib::cstring(&path);
                if !add_hit(r, hit) {
                    go_on = false;
                }
            }
        }
        let q = &r.s.query;
        let enter = st.is_dir
            && (q.max_depth <= 0 || dir.depth < q.max_depth as u32)
            && !is_pseudo_dir(&path)
            && !(q.one_filesystem && st.dev != r.root_dev);
        if enter {
            subdirs.push(DirTodo { path, depth: dir.depth + 1 });
        }
        if !go_on {
            break;
        }
    }
    // Pushed last first: the first name comes out first
    for sub in subdirs.into_iter().rev() {
        todo.push_front(sub);
    }
    let mut shared = r.lock();
    shared.progress.dirs += 1;
    shared.progress.entries += tested;
    go_on
}

// --- On a remote machine: find and grep run there ---

/// A file passing the other criteria, its content to search
struct Pending {
    rel: CString,
    hit: DeepHit,
}

/// grep run on the remote machine, the names on its input: its output
///
/// # Safety
/// `root` is a C string; `cancel` NULL or a GCancellable.
unsafe fn exec_with_input(root: *const c_char, cmd: &CStr, names: &[u8], cancel: *mut c_void) -> Option<Vec<u8>> {
    let input = g_bytes_new(names.as_ptr().cast(), names.len());
    let mut status = 0;
    let mut out = null_mut();
    let ran = vfs_exec(root, cmd.as_ptr(), input, cancel, &mut status, &mut out, null_mut()) != 0;
    g_bytes_unref(input);
    if !ran {
        return None;
    }
    let mut len = 0usize;
    let data = g_bytes_get_data(out, &mut len).cast::<u8>();
    let bytes = if data.is_null() || len == 0 { Vec::new() } else { std::slice::from_raw_parts(data, len).to_vec() };
    g_bytes_unref(out);
    Some(bytes)
}

/// Search the content of the files of batch (emptied); false when the
/// search ends
///
/// # Safety
/// As exec_with_input().
unsafe fn grep_batch(r: &Run, batch: &mut Vec<Pending>) -> bool {
    if batch.is_empty() {
        return true;
    }
    let s = r.s;
    let mut names = Vec::new();
    let mut bytes = 0u64;
    for p in batch.iter() {
        names.extend_from_slice(p.rel.as_bytes_with_nul()); // with its NUL
        bytes += p.hit.size;
    }
    let content = s.query.content.as_deref().unwrap_or_default();
    let cmd = glib::cstring(&remote_search_grep_input_command(content, &s.query.content_opts, MAX_COUNT));
    let out = exec_with_input(s.root.as_ptr(), &cmd, &names, r.cancel_ptr());
    let ran = out.is_some();
    let found = out.map_or_else(HashMap::new, |data| deep_remote_parse_matches(&data, content, &s.query.content_opts, MAX_COUNT));
    {
        let mut shared = r.lock();
        if ran {
            shared.progress.searched += batch.len() as u64;
            shared.progress.bytes += bytes;
        } else {
            shared.progress.unreadable += batch.len() as u64;
        }
    }
    let mut go_on = true;
    for p in batch.drain(..) {
        if !go_on {
            break;
        }
        let Some(m) = found.get(p.rel.as_bytes()) else { continue };
        if r.cancelled() {
            continue;
        }
        let mut hit = p.hit;
        hit.matches = m.count;
        hit.more = m.more;
        hit.line = m.line;
        hit.column = m.column;
        hit.length = m.length;
        hit.text = Some(glib::cstring(&m.text));
        go_on = add_hit(r, hit);
    }
    batch.clear();
    go_on
}

/// rel, or a folder above it, was left out (excluded: their paths)
fn below_excluded(excluded: &HashSet<Vec<u8>>, rel: &[u8]) -> bool {
    if excluded.is_empty() {
        return false;
    }
    let mut path = rel;
    while let Some(slash) = path.iter().rposition(|&c| c == b'/') {
        path = &path[..slash];
        if excluded.contains(path) {
            return true;
        }
    }
    false
}

/// One entry listed by find; false when the search ends
///
/// # Safety
/// As exec_with_input().
unsafe fn remote_entry(r: &Run, e: &DeepRemoteEntry, excluded: &mut HashSet<Vec<u8>>, batch: &mut Vec<Pending>) -> bool {
    let s = r.s;
    let is_dir = e.type_ == b'd';
    let rel = e.rel;
    if below_excluded(excluded, rel) {
        return true;
    }
    if r.filter.excluded(rel, is_dir) {
        if is_dir {
            excluded.insert(rel.to_vec());
        }
        return true;
    }
    {
        let mut shared = r.lock();
        shared.progress.entries += 1;
        if is_dir {
            shared.progress.dirs += 1;
            shared.progress.current = Some(glib::build_filename(s.root.as_bytes(), rel));
        }
    }
    let name = match rel.iter().rposition(|&c| c == b'/') {
        Some(i) => &rel[i + 1..],
        None => rel,
    };
    if !r.filter.match_entry(name, is_dir, e.size, e.mtime) {
        return true;
    }
    let hit = DeepHit {
        path: glib::cstring(&glib::build_filename(s.root.as_bytes(), rel)),
        is_dir,
        is_link: e.type_ == b'l',
        size: e.size,
        mtime: e.mtime,
        ..DeepHit::default()
    };
    if s.query.content.as_deref().map_or(true, |c| c.is_empty()) || !r.filter.has_content() {
        return add_hit(r, hit);
    }
    if e.type_ != b'f' {
        return true;
    }
    batch.push(Pending { rel: glib::cstring(rel), hit });
    batch.len() < REMOTE_BATCH_FILES || grep_batch(r, batch)
}

/// # Safety
/// The search's root is a remote folder (vfs_is_remote()).
unsafe fn run_remote(r: &Run) -> c_int {
    let s = r.s;
    let cmd = glib::cstring(&deep_remote_find_command(&s.query));
    let proc_ = vfs_spawn(s.root.as_ptr(), cmd.as_ptr(), null_mut());
    if proc_.is_null() {
        return NO_FOLDER;
    }
    g_output_stream_close(ssh_process_get_stdin(proc_.cast()), null_mut(), null_mut());
    let input = g_data_input_stream_new(ssh_process_get_stdout(proc_.cast()));
    let mut excluded = HashSet::new();
    let mut batch: Vec<Pending> = Vec::new();
    let mut go_on = true;
    let mut entered = false; // the folder could be read
    while go_on && !r.cancelled() {
        let mut len = 0usize;
        let rec = g_data_input_stream_read_upto(input, c"".as_ptr(), 1, &mut len, r.cancel_ptr(), null_mut()); // up to the NUL
        if rec.is_null() {
            break; // the end of the output
        }
        g_data_input_stream_read_byte(input, null_mut(), null_mut()); // the NUL
        let record = if len == 0 { None } else { deep_remote_parse_entry(std::slice::from_raw_parts(rec.cast::<u8>(), len)) };
        if let Some(e) = record {
            if e.type_ == b'r' {
                entered = true;
            } else {
                go_on = remote_entry(r, &e, &mut excluded, &mut batch);
            }
        }
        glib::g_free(rec.cast());
    }
    if go_on && !r.cancelled() {
        go_on = grep_batch(r, &mut batch);
    }
    drop(batch);
    g_object_unref(input);
    if !go_on || r.cancelled() {
        ssh_process_force_exit(proc_.cast());
    }
    ssh_process_wait(proc_.cast());
    ssh_process_free(proc_.cast());
    if r.cancelled() {
        STOPPED
    } else if !go_on {
        FULL
    } else if entered {
        DONE
    } else {
        NO_FOLDER
    }
}
