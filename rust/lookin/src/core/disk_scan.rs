//! Disk usage of a folder, read in a worker thread: the tree of its
//! folders with their sizes, and statistics on all its files. The scan is
//! owned by the thread that runs it, then given to the main thread; only
//! its progress is shared meanwhile. The tree once read: disk_scan_tree.rs.
#![forbid(unsafe_code)]

use crate::core::disk_remote::{self, DiskKind, DiskRemoteListing, DiskStat};
use crate::core::vfs::{vfs_is_remote, vfs_spawn_process};
use crate::glib;
use gtk4::gio;
use gtk4::gio::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_uint};
use std::sync::{Arc, Mutex, MutexGuard};

pub const DISK_SIZE_COUNT: usize = 10;

#[path = "disk_scan_tree.rs"]
mod tree;
pub use tree::*;

const DIR_FILES: usize = 20; // the largest files kept per folder
const TOP_FILES: usize = 50; // ... and for the whole tree
const MAX_ERRORS: usize = 100;
/// Longest extension counted as one ("tar.gz" counts as "gz"); longer: none
const EXT_MAX: usize = 12;

const AGE_COUNT: usize = 6;
const SIZE_COUNT: usize = 10;
const SIZE_TINY: c_int = 1;
const SIZE_HUGE: c_int = 9;

/// What a filter says of an entry of the scan
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Counted (a folder: what is in it goes through the filter)
    Keep,
    Skip,
    /// A folder counted with all it holds
    All,
}

const SEP: u8 = std::path::MAIN_SEPARATOR as u8;

/// G_IS_DIR_SEPARATOR
fn is_sep(c: u8) -> bool {
    c == SEP || (cfg!(windows) && c == b'/')
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskFile {
    pub name: Vec<u8>,
    pub size: u64,
    pub disk: u64,
    pub mtime: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskTally {
    pub size: u64,
    pub count: u64,
}

impl DiskTally {
    fn add_one(&mut self, size: u64) {
        self.size = self.size.wrapping_add(size);
        self.count += 1;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskBigFile {
    pub path: Vec<u8>,
    pub size: u64,
    pub mtime: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskError {
    pub path: Vec<u8>,
    pub message: Vec<u8>,
}

/// The statistics of the whole tree
#[derive(Clone, Debug, Default)]
pub struct DiskStats {
    pub size: u64,
    pub disk: u64,
    pub n_files: u64,
    pub n_dirs: u64,
    pub n_symlinks: u64,
    pub n_special: u64,
    pub n_hardlinks: u64,
    pub n_empty_files: u64,
    pub n_empty_dirs: u64,
    pub n_mounts: u64,
    pub n_excluded: u64,
    pub n_errors: u64,
    /// The first errors
    pub errors: Vec<DiskError>,
    /// The largest files, largest first
    pub largest: Vec<DiskBigFile>,
    pub extensions: HashMap<Vec<u8>, DiskTally>,
    pub ages: [DiskTally; AGE_COUNT],
    pub sizes: [DiskTally; SIZE_COUNT],
    pub oldest: i64,
    pub newest: i64,
    pub max_depth: c_uint,
    pub deepest: Option<Vec<u8>>,
    pub now: i64,
}

/// Where a scan is
#[derive(Clone, Debug, Default)]
pub struct DiskScanSnapshot {
    pub files: u64,
    pub dirs: u64,
    pub size: u64,
    pub disk: u64,
    pub top_done: c_uint,
    pub top_total: c_uint,
    /// Bytes used on the filesystem when its root is scanned, else 0
    pub fs_used: u64,
    /// The folder being read
    pub current: Option<Vec<u8>>,
    /// The folders of the root already read, without their contents
    pub top: Vec<DiskNode>,
    pub root_files_size: u64,
    pub root_files_count: u64,
    pub done: bool,
}

/// The progress of a scan, shared with the thread that shows it
#[derive(Default)]
pub struct DiskProgress(Mutex<DiskScanSnapshot>);

impl DiskProgress {
    fn lock(&self) -> MutexGuard<'_, DiskScanSnapshot> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn snapshot(&self) -> DiskScanSnapshot {
        self.lock().clone()
    }
}

/// The verdict on an entry: its path below the root, whether it is a folder
/// (0 kept, 1 skipped, 2 kept with all it holds)
pub type DiskScanFilter = Box<dyn Fn(&[u8], bool) -> Verdict + Send>;

/// A scan: made, set up, run once, then read
pub struct DiskScan {
    root: Vec<u8>,
    one_filesystem: bool,
    tree: DiskTree,
    stats: DiskStats,
    path: Vec<u8>, // the entry being read
    inodes: HashSet<(u64, u64)>,
    excluded: HashSet<Vec<u8>>,
    filter: Option<DiskScanFilter>,
    root_dev: u64,
    cancel: Option<gio::Cancellable>,
    cancelled: bool,
    listing: Option<DiskRemoteListing>,
    progress: Arc<DiskProgress>,
}

/// The length of the root of path ("/", "C:\\", "\\\\server\\share"), 0 for a
/// relative one
fn root_len(path: &[u8]) -> usize {
    let seps = path.iter().take_while(|&&c| is_sep(c)).count();
    if cfg!(windows) {
        if seps == 2 && path.len() > 2 {
            let part = |from: usize| path[from..].iter().position(|&c| is_sep(c)).map_or(path.len(), |i| from + i);
            let server = part(2);
            return if server < path.len() { part(server + 1) } else { server };
        }
        if seps == 0 && path.len() > 2 && path[0].is_ascii_alphabetic() && path[1] == b':' && is_sep(path[2]) {
            return 3;
        }
    }
    seps
}

/// A copy of path without trailing separator (a filesystem root keeps its own)
fn trimmed_path(path: &[u8]) -> Vec<u8> {
    let mut len = path.len();
    while len > 1 && is_sep(path[len - 1]) && root_len(&path[..len]) != len {
        len -= 1;
    }
    path[..len].to_vec()
}

// ---------------------------------------------------------------------------
// Groups

/// The age group of a file (DiskAge)
pub fn disk_age_of(mtime: i64, now: i64) -> c_int {
    const DAY: i64 = 24 * 3600;
    let age = now.wrapping_sub(mtime);
    if age < DAY {
        0
    } else if age < 7 * DAY {
        1
    } else if age < 30 * DAY {
        2
    } else if age < 365 * DAY {
        3
    } else if age < 3 * 365 * DAY {
        4
    } else {
        5
    }
}

/// The top (excluded) of each group from DISK_SIZE_TINY
const SIZE_TOPS: [u64; 8] = [1 << 10, 10 << 10, 100 << 10, 1 << 20, 10 << 20, 100 << 20, 1 << 30, 10 << 30];
const _: () = assert!(SIZE_TOPS.len() == (SIZE_HUGE - SIZE_TINY) as usize);

/// The size group of a file (DiskSize)
pub fn disk_size_of(size: u64) -> c_int {
    if size == 0 {
        return 0;
    }
    match SIZE_TOPS.iter().position(|&top| size < top) {
        Some(i) => SIZE_TINY + i as c_int,
        None => SIZE_HUGE,
    }
}

/// The smallest and largest sizes of a group (-1: no largest)
pub fn disk_size_bounds(group: c_int) -> (i64, i64) {
    // DiskSize is unsigned in C (no negative value): a negative group is
    // past the last one
    let g = group as c_uint;
    let (lo, hi) = if g == 0 {
        (0, 0)
    } else if g == SIZE_TINY as c_uint {
        (1, SIZE_TOPS[0] as i64 - 1)
    } else if g < SIZE_HUGE as c_uint {
        let i = (g - SIZE_TINY as c_uint) as usize;
        (SIZE_TOPS[i - 1] as i64, SIZE_TOPS[i] as i64 - 1)
    } else {
        (SIZE_TOPS[SIZE_TOPS.len() - 1] as i64, -1)
    };
    (lo, hi)
}

/// The groups of from added to into (add) or taken from it
fn tally_add(into: &mut [DiskTally], from: &[DiskTally], add: bool) {
    for (i, f) in into.iter_mut().zip(from) {
        if add {
            i.size = i.size.wrapping_add(f.size);
            i.count = i.count.wrapping_add(f.count);
        } else {
            i.size = i.size.saturating_sub(f.size);
            i.count = i.count.saturating_sub(f.count);
        }
    }
}

// ---------------------------------------------------------------------------
// Reading

/// Index where a file of this size goes in sizes (largest first), keeping
/// max entries at most; None when it is too small to be kept
fn top_slot(sizes: &[u64], size: u64, max: usize) -> Option<usize> {
    let n = sizes.len();
    if n >= max && size <= sizes[n - 1] {
        return None;
    }
    let mut i = n;
    while i > 0 && sizes[i - 1] < size {
        i -= 1;
    }
    Some(i)
}

/// Insert item in list (largest first), max items at most
fn keep_largest<T>(list: &mut Vec<T>, item: T, size_of: fn(&T) -> u64, max: usize) {
    let sizes: Vec<u64> = list.iter().map(size_of).collect();
    if let Some(i) = top_slot(&sizes, size_of(&item), max) {
        list.truncate(max - 1);
        list.insert(i, item);
    }
}

/// Lower-case extension of a file name ("" for none or a long one)
fn extension_key(name: &[u8]) -> Vec<u8> {
    match name.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() && name.len() - dot - 1 <= EXT_MAX => {
            name[dot + 1..].to_ascii_lowercase()
        }
        _ => Vec::new(),
    }
}

#[cfg(not(windows))]
fn stat_of(m: &std::fs::Metadata) -> DiskStat {
    use std::os::unix::fs::MetadataExt;
    DiskStat {
        kind: kind_of(m.file_type()),
        size: m.size(),
        disk: m.blocks().wrapping_mul(512),
        mtime: m.mtime(),
        dev: m.dev(),
        ino: m.ino(),
        nlink: m.nlink(),
    }
}

/// No blocks, links nor devices there
#[cfg(windows)]
fn stat_of(m: &std::fs::Metadata) -> DiskStat {
    let since = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    DiskStat {
        kind: kind_of(m.file_type()),
        size: m.len(),
        disk: m.len(),
        mtime: since.map_or(0, |d| d.as_secs() as i64),
        dev: 0,
        ino: 0,
        nlink: 1,
    }
}

fn kind_of(t: std::fs::FileType) -> DiskKind {
    if t.is_symlink() {
        DiskKind::Symlink
    } else if t.is_dir() {
        DiskKind::Dir
    } else if t.is_file() {
        DiskKind::File
    } else {
        DiskKind::Special
    }
}

fn message_of(e: &std::io::Error) -> Vec<u8> {
    e.raw_os_error().map_or_else(|| e.to_string().into_bytes(), glib::strerror)
}

/// The names in a folder, its descriptor closed: a deep tree does not keep
/// one per level
fn names_in(path: &[u8]) -> std::io::Result<Vec<Vec<u8>>> {
    let entries = std::fs::read_dir(glib::path_from_bytes(path))?;
    Ok(entries.map_while(Result::ok).map(|e| glib::path_bytes(e.file_name().as_ref()).into_owned()).collect())
}

/// Is path the mount point of its filesystem? (its parent is on another one)
fn is_mount_point(path: &[u8], st: &DiskStat) -> bool {
    if root_len(path) == path.len() {
        return true;
    }
    if cfg!(windows) {
        return false;
    }
    let parent = std::fs::metadata(glib::path_from_bytes(&glib::dirname(path)));
    parent.is_ok_and(|p| {
        let p = stat_of(&p);
        p.dev != st.dev || p.ino == st.ino
    })
}

/// Bytes used on the filesystem of path, 0 if unknown
fn filesystem_used(path: &[u8]) -> u64 {
    const USED: &str = "filesystem::used";
    let info = gio::File::for_path(glib::path_from_bytes(path)).query_filesystem_info(USED, gio::Cancellable::NONE);
    info.map_or(0, |i| i.attribute_uint64(USED))
}

impl DiskScan {
    /// A scan of root (empty: the current folder), on its filesystem only or
    /// not
    pub fn new(root: &[u8], one_filesystem: bool) -> DiskScan {
        let root = trimmed_path(if root.is_empty() { b"." } else { root });
        DiskScan {
            tree: DiskTree::new(&root),
            path: root.clone(),
            root,
            one_filesystem,
            stats: DiskStats::default(),
            inodes: HashSet::new(),
            excluded: HashSet::new(),
            filter: None,
            root_dev: 0,
            cancel: None,
            cancelled: false,
            listing: None,
            progress: Arc::default(),
        }
    }

    /// Leave path out
    pub fn exclude(&mut self, path: &[u8]) {
        if !path.is_empty() {
            self.excluded.insert(trimmed_path(path));
        }
    }

    pub fn is_excluded(&self, path: &[u8]) -> bool {
        !self.excluded.is_empty() && self.excluded.contains(&trimmed_path(path))
    }

    pub fn set_filter(&mut self, filter: Option<DiskScanFilter>) {
        self.filter = filter;
    }

    /// The progress, to follow the scan from another thread
    pub fn progress(&self) -> Arc<DiskProgress> {
        self.progress.clone()
    }

    pub fn root_path(&self) -> &[u8] {
        &self.root
    }

    pub fn tree(&self) -> &DiskTree {
        &self.tree
    }

    pub fn tree_mut(&mut self) -> &mut DiskTree {
        &mut self.tree
    }

    pub fn stats(&self) -> &DiskStats {
        &self.stats
    }

    /// The scan was stopped before its end
    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    fn stop_asked(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.is_cancelled())
    }

    fn add_error(&mut self, message: Vec<u8>) {
        self.stats.n_errors += 1;
        if self.stats.errors.len() < MAX_ERRORS {
            self.stats.errors.push(DiskError { path: self.path.clone(), message });
        }
    }

    /// The path becomes the one of name inside the folder of length base
    fn path_enter(&mut self, base: usize, name: &[u8]) {
        self.path.truncate(base);
        if base > 0 && !is_sep(self.path[base - 1]) {
            self.path.push(SEP);
        }
        self.path.extend_from_slice(name);
    }

    /// The path below the root
    fn rel(&self) -> &[u8] {
        let rest = &self.path[self.root.len().min(self.path.len())..];
        &rest[rest.iter().take_while(|&&c| is_sep(c)).count()..]
    }

    /// A regular file directly in node (its path is the path)
    fn add_file(&mut self, node: NodeId, name: &[u8], file: &DiskStat) {
        let &DiskStat { size, disk, mtime, .. } = file;
        let st = &mut self.stats;
        let age = disk_age_of(mtime, st.now) as usize;
        let group = disk_size_of(size) as usize;

        let n = self.tree.node_mut(node);
        keep_largest(&mut n.files, DiskFile { name: name.to_vec(), size, disk, mtime }, |f| f.size, DIR_FILES);
        n.files_size = n.files_size.wrapping_add(size);
        n.files_count += 1;
        n.n_files += 1;
        n.size = n.size.wrapping_add(size);
        n.disk = n.disk.wrapping_add(disk);
        n.mtime = n.mtime.max(mtime);

        st.n_files += 1;
        st.size = st.size.wrapping_add(size);
        st.disk = st.disk.wrapping_add(disk);
        if size == 0 {
            st.n_empty_files += 1;
        }
        for t in [&mut st.ages[age], &mut st.sizes[group], &mut n.ages[age], &mut n.sizes[group]] {
            t.add_one(size);
        }
        if st.oldest == 0 || mtime < st.oldest {
            st.oldest = mtime;
        }
        st.newest = st.newest.max(mtime);
        st.extensions.entry(extension_key(name)).or_default().add_one(size);
        if st.largest.len() < TOP_FILES || st.largest.last().is_some_and(|f| f.size < size) {
            keep_largest(&mut st.largest, DiskBigFile { path: self.path.clone(), size, mtime }, |f| f.size, TOP_FILES);
        }
    }

    /// Is this file already counted through another of its links? (it is
    /// recorded when not)
    fn seen_link(&mut self, st: &DiskStat) -> bool {
        st.nlink > 1 && !self.inodes.insert((st.dev, st.ino))
    }

    /// The entries of the folder at the path: their names, and their stat
    /// for a remote folder
    fn read_names(&self) -> std::io::Result<Vec<(Vec<u8>, Option<DiskStat>)>> {
        let Some(listing) = &self.listing else {
            return Ok(names_in(&self.path)?.into_iter().map(|n| (n, None)).collect());
        };
        let entries = disk_remote::disk_remote_listing_dir(listing, self.rel());
        Ok(entries.into_iter().flatten().map(|(n, st)| (n.clone(), Some(*st))).collect())
    }

    /// Read the folder of node (its path is the path), depth 0 for the root;
    /// filtered: its entries go through the filter
    fn scan_dir(&mut self, node: NodeId, depth: c_uint, filtered: bool) {
        if self.stop_asked() {
            self.cancelled = true;
            return;
        }
        self.progress.lock().current = Some(self.path.clone());
        let names = match self.read_names() {
            Ok(names) => names,
            Err(e) => {
                self.tree.node_mut(node).unreadable = true;
                self.add_error(message_of(&e));
                return;
            }
        };
        if names.is_empty() && depth > 0 {
            self.stats.n_empty_dirs += 1;
        }

        let base = self.path.len();
        // (name, read unfiltered, own blocks)
        let mut subdirs: Vec<(&[u8], bool, u64)> = Vec::new();
        let (mut files, mut size, mut disk) = (0u64, 0u64, 0u64);
        for (name, listed) in &names {
            self.path_enter(base, name);
            if !self.excluded.is_empty() && self.excluded.contains(&self.path) {
                self.stats.n_excluded += 1;
                continue;
            }
            let st = match listed {
                Some(st) => *st,
                None => match std::fs::symlink_metadata(glib::path_from_bytes(&self.path)) {
                    Ok(m) => stat_of(&m),
                    Err(e) => {
                        self.add_error(message_of(&e));
                        continue;
                    }
                },
            };
            let mut all = !filtered;
            if let Some(filter) = self.filter.as_ref().filter(|_| filtered) {
                let verdict = filter(self.rel(), st.kind == DiskKind::Dir);
                if verdict == Verdict::Skip {
                    continue;
                }
                all = verdict == Verdict::All;
            }
            match st.kind {
                DiskKind::Symlink => self.stats.n_symlinks += 1,
                DiskKind::Dir if self.one_filesystem && st.dev != self.root_dev => self.stats.n_mounts += 1,
                DiskKind::Dir => subdirs.push((name, all, st.disk)),
                DiskKind::Special => self.stats.n_special += 1,
                DiskKind::File if self.seen_link(&st) => self.stats.n_hardlinks += 1,
                DiskKind::File => {
                    self.add_file(node, name, &st);
                    files += 1;
                    size = size.wrapping_add(st.size);
                    disk = disk.wrapping_add(st.disk);
                }
            }
        }
        self.path.truncate(base);
        for &(_, _, bytes) in &subdirs {
            disk = disk.wrapping_add(bytes);
        }

        {
            let mut p = self.progress.lock();
            p.files = p.files.wrapping_add(files);
            p.size = p.size.wrapping_add(size);
            p.disk = p.disk.wrapping_add(disk);
            p.dirs = p.dirs.wrapping_add(subdirs.len() as u64);
            if depth == 0 {
                let n = self.tree.node(node);
                p.top_total = subdirs.len() as c_uint;
                p.root_files_size = n.files_size;
                p.root_files_count = n.files_count;
            }
        }

        for &(name, all, bytes) in &subdirs {
            let child = self.tree.add(node, name);
            // A folder's own blocks are used on disk too (as du counts them)
            self.tree.node_mut(child).disk = bytes;
            self.stats.disk = self.stats.disk.wrapping_add(bytes);
            self.path_enter(base, name);
            self.stats.n_dirs += 1;
            if depth + 1 > self.stats.max_depth {
                self.stats.max_depth = depth + 1;
                self.stats.deepest = Some(self.path.clone());
            }
            self.scan_dir(child, depth + 1, !all);
            self.path.truncate(base);

            self.tree.sum_up(node, child);
            if depth == 0 {
                let mut p = self.progress.lock();
                p.top_done += 1;
                p.top.push(self.tree.node(child).flat());
            }
            if self.cancelled {
                break;
            }
        }
        self.tree.sort_children(node);
    }

    /// A remote machine's tree, listed there by find (disk_remote.rs); None
    /// when it could not run
    fn list_remote(&mut self) -> Option<DiskRemoteListing> {
        let command = disk_remote::disk_remote_command(self.one_filesystem);
        let mut process = vfs_spawn_process(&self.root, command.to_bytes()).ok()?;
        let _ = process.stdin().close(gio::Cancellable::NONE);
        let output = process.stdout();
        let mut listing = disk_remote::disk_remote_listing_new();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut record: Vec<u8> = Vec::new(); // cut at the end of a read
        let mut count: u64 = 0;
        while !self.stop_asked() {
            let read = match output.read(&mut buffer[..], self.cancel.as_ref()) {
                Ok(n) if n > 0 => n,
                _ => break,
            };
            let mut parts = buffer[..read].split(|&c| c == 0);
            record.extend_from_slice(parts.next().unwrap_or_default());
            for next in parts {
                if let Some(rel) = disk_remote::disk_remote_listing_add(&mut listing, &record) {
                    count += 1;
                    if count & 1023 == 0 {
                        // Where find is: the progress while it lists
                        self.progress.lock().current = Some(glib::build_filename(&self.root, rel));
                    }
                }
                record.clear();
                record.extend_from_slice(next);
            }
        }
        if !record.is_empty() {
            disk_remote::disk_remote_listing_add(&mut listing, &record);
        }
        if self.stop_asked() {
            process.force_exit();
            self.cancelled = true;
        }
        process.wait();
        Some(listing)
    }

    /// Read the tree (in a worker thread), until cancelled
    pub fn run(&mut self, cancel: Option<&gio::Cancellable>) {
        self.cancel = cancel.cloned();
        self.stats.now = gtk4::glib::real_time() / 1_000_000;
        let root = if vfs_is_remote(&self.root) {
            // the whole tree listed there first
            self.listing = self.list_remote();
            let root = self.listing.as_ref().and_then(disk_remote::disk_remote_listing_root).copied();
            root.ok_or_else(|| glib::strerror(libc::ENOENT))
        } else {
            // The root itself is followed when it is a link: it is what was asked
            std::fs::metadata(glib::path_from_bytes(&self.root)).map(|m| stat_of(&m)).map_err(|e| message_of(&e))
        };
        let root =
            root.and_then(|st| if st.kind == DiskKind::Dir { Ok(st) } else { Err(glib::strerror(libc::ENOTDIR)) });
        match root {
            Err(message) => {
                self.tree.node_mut(DiskTree::ROOT).unreadable = true;
                self.add_error(message);
            }
            Ok(st) => {
                self.root_dev = st.dev;
                self.tree.node_mut(DiskTree::ROOT).disk = st.disk;
                self.stats.disk = st.disk;
                if self.listing.is_none() && is_mount_point(&self.root, &st) {
                    self.progress.lock().fs_used = filesystem_used(&self.root);
                }
                self.scan_dir(DiskTree::ROOT, 0, self.filter.is_some());
            }
        }
        self.inodes = HashSet::new();
        self.filter = None;
        self.cancel = None; // a remote listing stays: lstat()
        let mut p = self.progress.lock();
        p.current = None;
        p.done = true;
    }

    /// The lstat() of a path of the tree (a remote one: from its listing)
    pub fn lstat(&self, path: &[u8]) -> Option<DiskStat> {
        let Some(listing) = &self.listing else {
            return std::fs::symlink_metadata(glib::path_from_bytes(path)).ok().map(|m| stat_of(&m));
        };
        let rest = path.strip_prefix(&self.root[..])?;
        if rest.first().is_some_and(|&c| !is_sep(c)) {
            return None;
        }
        let rel = &rest[rest.iter().take_while(|&&c| is_sep(c)).count()..];
        if rel.is_empty() {
            return disk_remote::disk_remote_listing_root(listing).copied();
        }
        let (dir, name) = match rel.iter().rposition(|&c| c == SEP) {
            Some(i) => (&rel[..i], &rel[i + 1..]),
            None => (&b""[..], rel),
        };
        disk_remote::disk_remote_listing_find(listing, dir, name).copied()
    }
}
