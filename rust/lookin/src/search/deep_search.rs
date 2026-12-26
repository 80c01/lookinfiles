//! A deep search below a folder (search/deep_search.rs): folders read
//! one at a time in name order on this machine, or find and grep run on a
//! remote one.

#![forbid(unsafe_code)]

use crate::core::vfs::{vfs_exec_bytes, vfs_is_remote, vfs_spawn_process};
use crate::glib;
use crate::search::deep_query::{DeepFilter, DeepQuery};
use crate::search::deep_search_remote::{deep_remote_parse_entry, deep_remote_parse_matches, DeepRemoteEntry};
use crate::search::remote_search::remote_search_grep_input_command;
use crate::search::text_search::TextMatcher;
use gtk4::gio::prelude::*;
use gtk4::gio::Cancellable;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

pub const DEEP_SEARCH_MAX_HITS: u32 = 1_000_000;

/// How a search ended
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SearchEnd {
    #[default]
    Running,
    Done,
    Stopped,
    Full,
    NoFolder,
}

const MAX_HITS: u64 = 1_000_000; // DEEP_SEARCH_MAX_HITS
const MAX_COUNT: u32 = 9999; // DEEP_SEARCH_MAX_COUNT
const REMOTE_BATCH_FILES: usize = 256; // files whose content one grep searches

// DeepSearchState

/// An entry found: its path, what it is and, when the content was
/// searched, its matches (the first one: line and column from 0, the line
/// as shown)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepHit {
    pub path: Vec<u8>,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub mtime: i64,
    pub matches: u32,
    /// More matches than counted
    pub more: bool,
    pub line: i32,
    pub column: i32,
    pub length: i32,
    pub text: Option<Vec<u8>>,
}

/// Where a search is: SearchEnd::Running, then how it ended; its counters
/// and the folder being read
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeepSearchProgress {
    pub state: SearchEnd,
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
    root: Vec<u8>,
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
}

fn is_dir_separator(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}

impl DeepSearch {
    /// A search of q below root; None when the query cannot run
    pub fn new(root: &[u8], q: &DeepQuery) -> Option<DeepSearch> {
        DeepFilter::new(q)?;
        let r = glib::until_nul(root);
        let mut path = if r.is_empty() { b".".to_vec() } else { r.to_vec() };
        // No trailing separator, but a filesystem root keeps its own
        while path.len() > 1 && is_dir_separator(path[path.len() - 1]) && glib::path_root_end(&path) != Some(path.len())
        {
            path.pop();
        }
        Some(DeepSearch { root: path.clone(), query: q.clone(), shared: Mutex::new(Shared::default()) })
    }

    /// The folder searched (no trailing separator)
    pub fn root(&self) -> &[u8] {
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
        let root = self.root.to_vec();
        let remote = vfs_is_remote(&self.root);
        let end = if remote {
            r.run_remote()
        } else {
            match std::fs::metadata(glib::path_from_bytes(&root)).map(|m| stat_of(&m)) {
                Ok(st) if st.is_dir => {
                    r.root_dev = st.dev;
                    if r.filter.has_content() {
                        r.matcher = TextMatcher::new(
                            self.query.content.as_deref().unwrap_or_default(),
                            &self.query.content_opts,
                        );
                    }
                    let mut end = SearchEnd::Done;
                    let mut todo = VecDeque::new();
                    todo.push_front(DirTodo { path: root, depth: 1 });
                    while let Some(dir) = todo.pop_front() {
                        let go_on = !r.cancelled() && r.read_dir(&dir, &mut todo);
                        if !go_on {
                            end = if r.cancelled() { SearchEnd::Stopped } else { SearchEnd::Full };
                            break;
                        }
                    }
                    end
                }
                _ => SearchEnd::NoFolder,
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

impl Run<'_> {
    /// The path below the root ("a/b.")
    fn relative<'a>(&self, path: &'a [u8]) -> &'a [u8] {
        let n = self.s.root.len();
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
    fn add_hit(&self, hit: DeepHit) -> bool {
        let mut shared = self.lock();
        shared.pending.push(hit);
        shared.progress.found += 1;
        shared.progress.found < MAX_HITS
    }

    /// The content of a file passing the other criteria: true when it matches
    /// (hit filled)
    fn search_content(&mut self, path: &[u8], hit: &mut DeepHit) -> bool {
        let Some(matcher) = self.matcher.as_mut() else { return false };
        let fm = matcher.search_file(path, MAX_COUNT, self.cancel);
        let found = fm.count > 0;
        {
            let mut shared = self.lock();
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
            hit.text = Some(fm.text.clone());
        }
        found
    }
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
    Some(
        entries
            .map_while(Result::ok)
            .map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned())
            .collect(),
    )
}

impl Run<'_> {
    /// Read one folder: test its entries, add its subfolders to todo (in name
    /// order once popped); false when the search ends
    fn read_dir(&mut self, dir: &DirTodo, todo: &mut VecDeque<DirTodo>) -> bool {
        self.lock().progress.current = Some(dir.path.clone());
        let Some(mut names) = dir_names(&dir.path) else {
            self.lock().progress.unreadable += 1;
            return true;
        };
        names.sort();

        let q = &self.s.query;
        let mut go_on = true;
        let mut subdirs: Vec<DirTodo> = Vec::new();
        let mut tested = 0u64;
        for (i, name) in names.iter().enumerate() {
            if (i & 255) == 0 && self.cancelled() {
                go_on = false;
                break;
            }
            if name.first() == Some(&b'.') && !q.hidden {
                continue;
            }
            let path = glib::build_filename(&dir.path, name);
            let Some(st) = lstat(&path) else {
                self.lock().progress.unreadable += 1;
                continue;
            };
            if self.filter.excluded(self.relative(&path), st.is_dir) {
                continue;
            }
            tested += 1;
            if self.filter.match_entry(name, st.is_dir, st.size, st.mtime) {
                let mut hit = DeepHit {
                    is_dir: st.is_dir,
                    is_link: st.is_link,
                    size: st.size,
                    mtime: st.mtime,
                    ..DeepHit::default()
                };
                let keep = self.matcher.is_none() || (st.is_reg && self.search_content(&path, &mut hit));
                if keep && !self.cancelled() {
                    hit.path = path.clone();
                    if !self.add_hit(hit) {
                        go_on = false;
                    }
                }
            }
            let q = &self.s.query;
            let enter = st.is_dir
                && (q.max_depth <= 0 || dir.depth < q.max_depth as u32)
                && !is_pseudo_dir(&path)
                && !(q.one_filesystem && st.dev != self.root_dev);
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
        let mut shared = self.lock();
        shared.progress.dirs += 1;
        shared.progress.entries += tested;
        go_on
    }
}

// --- On a remote machine: find and grep run there ---

/// A file passing the other criteria, its content to search
struct Pending {
    rel: Vec<u8>,
    hit: DeepHit,
}

/// grep run on the remote machine, the names on its input: its output
fn exec_with_input(root: &[u8], cmd: &[u8], names: &[u8], cancel: Option<&Cancellable>) -> Option<Vec<u8>> {
    let input = gtk4::glib::Bytes::from(names);
    let (out, _status) = vfs_exec_bytes(root, cmd, Some(&input), cancel).ok()?;
    Some(out.to_vec())
}

impl Run<'_> {
    /// Search the content of the files of batch (emptied); false when the
    /// search ends
    fn grep_batch(&self, batch: &mut Vec<Pending>) -> bool {
        if batch.is_empty() {
            return true;
        }
        let s = self.s;
        let mut names = Vec::new();
        let mut bytes = 0u64;
        for p in batch.iter() {
            names.extend_from_slice(&p.rel); // with its NUL
            bytes += p.hit.size;
        }
        let content = s.query.content.as_deref().unwrap_or_default();
        let cmd = remote_search_grep_input_command(content, &s.query.content_opts, MAX_COUNT);
        let out = exec_with_input(&s.root, &cmd, &names, self.cancel);
        let ran = out.is_some();
        let found = out.map_or_else(HashMap::new, |data| {
            deep_remote_parse_matches(&data, content, &s.query.content_opts, MAX_COUNT)
        });
        {
            let mut shared = self.lock();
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
            let Some(m) = found.get(&p.rel) else { continue };
            if self.cancelled() {
                continue;
            }
            let mut hit = p.hit;
            hit.matches = m.count;
            hit.more = m.more;
            hit.line = m.line;
            hit.column = m.column;
            hit.length = m.length;
            hit.text = Some(m.text.clone());
            go_on = self.add_hit(hit);
        }
        batch.clear();
        go_on
    }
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

impl Run<'_> {
    /// One entry listed by find; false when the search ends
    fn remote_entry(&self, e: &DeepRemoteEntry, excluded: &mut HashSet<Vec<u8>>, batch: &mut Vec<Pending>) -> bool {
        let s = self.s;
        let is_dir = e.type_ == b'd';
        let rel = e.rel;
        if below_excluded(excluded, rel) {
            return true;
        }
        if self.filter.excluded(rel, is_dir) {
            if is_dir {
                excluded.insert(rel.to_vec());
            }
            return true;
        }
        {
            let mut shared = self.lock();
            shared.progress.entries += 1;
            if is_dir {
                shared.progress.dirs += 1;
                shared.progress.current = Some(glib::build_filename(&s.root, rel));
            }
        }
        let name = match rel.iter().rposition(|&c| c == b'/') {
            Some(i) => &rel[i + 1..],
            None => rel,
        };
        if !self.filter.match_entry(name, is_dir, e.size, e.mtime) {
            return true;
        }
        let hit = DeepHit {
            path: glib::build_filename(&s.root, rel),
            is_dir,
            is_link: e.type_ == b'l',
            size: e.size,
            mtime: e.mtime,
            ..DeepHit::default()
        };
        if s.query.content.as_deref().is_none_or(|c| c.is_empty()) || !self.filter.has_content() {
            return self.add_hit(hit);
        }
        if e.type_ != b'f' {
            return true;
        }
        batch.push(Pending { rel: rel.to_vec(), hit });
        batch.len() < REMOTE_BATCH_FILES || self.grep_batch(batch)
    }

    /// The search of a remote folder (vfs_is_remote())
    fn run_remote(&self) -> SearchEnd {
        let s = self.s;
        let cmd = s.query.find_command();
        let Ok(mut proc_) = vfs_spawn_process(&s.root, &cmd) else { return SearchEnd::NoFolder };
        let _ = proc_.stdin().close(None::<&Cancellable>);
        let input = gtk4::gio::DataInputStream::new(&proc_.stdout());
        let mut excluded = HashSet::new();
        let mut batch: Vec<Pending> = Vec::new();
        let mut go_on = true;
        let mut entered = false; // the folder could be read
        while go_on && !self.cancelled() {
            let Ok(rec) = input.read_upto(b"\0", self.cancel) else { break }; // up to the NUL
                                                                              // the NUL (none: the end of the output, when nothing was read)
            if DataInputStreamExt::read_byte(&input, None::<&Cancellable>).is_err() && rec.is_empty() {
                break;
            }
            let record = if rec.is_empty() { None } else { deep_remote_parse_entry(&rec) };
            if let Some(e) = record {
                if e.type_ == b'r' {
                    entered = true;
                } else {
                    go_on = self.remote_entry(&e, &mut excluded, &mut batch);
                }
            }
        }
        if go_on && !self.cancelled() {
            go_on = self.grep_batch(&mut batch);
        }
        drop(batch);
        drop(input);
        if !go_on || self.cancelled() {
            proc_.force_exit();
        }
        proc_.wait();
        drop(proc_);
        if self.cancelled() {
            SearchEnd::Stopped
        } else if !go_on {
            SearchEnd::Full
        } else if entered {
            SearchEnd::Done
        } else {
            SearchEnd::NoFolder
        }
    }
}
