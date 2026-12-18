//! The room of a git work tree in a disk scan (see git/git_space.rs)

use crate::core::disk_scan::{disk_scan_is_excluded, disk_scan_lstat, disk_scan_root, disk_scan_root_path, DiskFile, DiskNode, DiskScan, DiskTally};
use crate::git::git_remote::{git_remote_list_files_by_kind, git_remote_top};
use crate::glib::{self, cstr, cstring, Gboolean};
use gtk4::gio;
use gtk4::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;
use crate::core::vfs::vfs_is_remote;
use crate::git::git_utils::{canonical, find_root, list_files_by_kind, path_prefix};

/// GIT_SPACE_TOP
const TOP: usize = 10;
/// GitFileKind
const FILE_TRACKED: c_int = 0;

const IFMT: u32 = 0o17_0000;
const IFDIR: u32 = 0o4_0000;
const IFREG: u32 = 0o10_0000;
#[cfg(not(windows))]
const IFLNK: u32 = 0o12_0000;

/// A file or a folder of a work tree, and its room
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitSpaceEntry {
    /// Full path
    pub path: CString,
    pub size: u64,
    pub count: u64,
    pub dir: bool,
}

/// The room of a git work tree in a disk scan
#[derive(Default)]
pub struct GitSpace {
    /// The top of the work tree
    pub top: CString,
    /// The top as shown (a remote machine's: machine:path), None: top
    pub top_shown: Option<CString>,
    /// The folder scanned is below the top
    pub inside: bool,
    pub tracked: DiskTally,
    pub untracked: DiskTally,
    pub ignored: DiskTally,
    pub history: DiskTally,
    pub nested: DiskTally,
    /// The largest ignored entries, largest first (GIT_SPACE_TOP)
    pub ignored_top: Vec<GitSpaceEntry>,
    /// The largest tracked files, largest first (GIT_SPACE_TOP)
    pub tracked_top: Vec<GitSpaceEntry>,
}

struct Ctx<'a> {
    scan: *mut DiskScan,
    root: *const c_char, // the scan's root path
    // the root below the top, '/'-separated with a final '/', "" when the
    // root is the top
    prefix: Vec<u8>,
    cancel: Option<&'a gio::Cancellable>,
    space: GitSpace,
    dirs: HashMap<Vec<u8>, *mut DiskNode>, // folder below the root ("" the root)
    listed: HashSet<Vec<u8>>,              // files listed, below the root
    holders: HashSet<Vec<u8>>,             // folders holding a listed file or a nested repository
    nested: HashSet<Vec<u8>>,              // folders of the nested repositories
    #[cfg_attr(windows, allow(dead_code))] // no link counts there
    inodes: HashSet<(u64, u64)>,           // files with several links counted
}

fn file_type(st: &libc::stat) -> u32 {
    st.st_mode as u32 & IFMT
}

#[cfg(not(windows))]
fn is_symlink(st: &libc::stat) -> bool {
    file_type(st) == IFLNK
}

#[cfg(windows)]
fn is_symlink(_st: &libc::stat) -> bool {
    false // no symbolic links in the stat modes
}

fn join(rel: &[u8], name: &[u8]) -> Vec<u8> {
    if rel.is_empty() {
        name.to_vec()
    } else {
        [rel, b"/", name].concat()
    }
}

/// Every folder of the tree, by its path below the root
unsafe fn index_dirs(dirs: &mut HashMap<Vec<u8>, *mut DiskNode>, node: *mut DiskNode, rel: &[u8]) {
    dirs.insert(rel.to_vec(), node);
    for &c in glib::ptr_array_items::<DiskNode>((*node).children) {
        index_dirs(dirs, c, &join(rel, cstr((*c).name).unwrap_or_default()));
    }
}

/// rel's folder and the folders above it hold something listed
fn add_holders(holders: &mut HashSet<Vec<u8>>, rel: &[u8]) {
    let mut dir = rel;
    loop {
        dir = match dir.iter().rposition(|&c| c == b'/') {
            Some(i) => &dir[..i],
            None => b"",
        };
        if !holders.insert(dir.to_vec()) || dir.is_empty() {
            break; // the ones above are in
        }
    }
}

/// Keep e among the GIT_SPACE_TOP largest of top (largest first)
fn keep_largest(top: &mut Vec<GitSpaceEntry>, e: GitSpaceEntry) {
    let mut at = top.len();
    while at > 0 && top[at - 1].size < e.size {
        at -= 1;
    }
    if at >= TOP {
        return;
    }
    top.insert(at, e);
    top.truncate(TOP);
}

/// root/rel, as g_build_filename() joins them
fn build(root: *const c_char, rel: &[u8]) -> CString {
    // SAFETY: the scan's root, a C string
    let root = unsafe { cstr(root) }.unwrap_or_default();
    cstring(&glib::build_filename(root, rel))
}

fn cancelled(c: &Ctx) -> bool {
    c.cancel.is_some_and(|c| c.is_cancelled())
}

/// git_remote_list_files_by_kind()'s callback
unsafe extern "C" fn on_file(rel: *const c_char, kind: c_int, data: *mut c_void) -> Gboolean {
    file_found(&mut *data.cast::<Ctx>(), cstr(rel).unwrap_or_default(), kind) as Gboolean
}

/// A file of the work tree listed: rel below the top, its kind; false to
/// stop (cancelled)
fn file_found(c: &mut Ctx, rel: &[u8], kind: c_int) -> bool {
    if cancelled(c) {
        return false;
    }
    if !c.prefix.is_empty() && !rel.starts_with(&c.prefix) {
        return true; // beside the root
    }
    let mut r = &rel[c.prefix.len()..];
    while let [head @ .., b'/'] = r {
        r = head; // "repo/": a nested repository
    }
    if r.is_empty() {
        return true;
    }
    let parent = match r.iter().rposition(|&ch| ch == b'/') {
        Some(i) => &r[..i],
        None => b"",
    };
    if !c.dirs.contains_key(parent) {
        return true; // excluded, another filesystem...
    }
    let full = build(c.root, r);
    let Some(st) = scan_lstat(c.scan, &full) else { return true };
    let sp = &mut c.space;
    if file_type(&st) == IFDIR {
        // a submodule or a repository of its own
        if let Some(&node) = c.dirs.get(r) {
            if c.nested.insert(r.to_vec()) {
                // SAFETY: a node of the scan's tree
                let (size, n_files) = unsafe { ((*node).size, (*node).n_files) };
                sp.nested.size = sp.nested.size.wrapping_add(size);
                sp.nested.count = sp.nested.count.wrapping_add(n_files);
                add_holders(&mut c.holders, r);
            }
        }
        return true;
    }
    let regular = file_type(&st) == IFREG;
    if !regular && !is_symlink(&st) {
        return true;
    }
    #[cfg(not(windows))]
    if regular && st.st_nlink > 1 && !c.inodes.insert((st.st_dev as u64, st.st_ino as u64)) {
        // the scan counts a file once
        return true;
    }
    let size = if st.st_size > 0 { st.st_size as u64 } else { 0 };
    let t = if kind == FILE_TRACKED { &mut sp.tracked } else { &mut sp.untracked };
    t.size = t.size.wrapping_add(size);
    if regular {
        t.count += 1;
    }
    add_holders(&mut c.holders, r);
    if kind == FILE_TRACKED && regular && size > 0 {
        keep_largest(&mut sp.tracked_top, GitSpaceEntry { path: full, size, count: 1, dir: false });
    }
    c.listed.insert(r.to_vec());
    true
}

/// The lstat() of full through the scan (its machine), None if excluded or
/// gone
fn scan_lstat(scan: *mut DiskScan, full: &CString) -> Option<libc::stat> {
    // SAFETY: the scan of the computation, a C string, a stat to fill
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if disk_scan_is_excluded(scan, full.as_ptr()) != 0 || disk_scan_lstat(scan, full.as_ptr(), &mut st) == 0 {
            return None;
        }
        Some(st)
    }
}

/// The ignored entries below node (at rel): the folders holding nothing
/// listed, and the files kept by the scan that are not listed
unsafe fn find_ignored(c: &Ctx, node: *mut DiskNode, rel: &[u8], out: &mut Vec<GitSpaceEntry>) {
    for &child in glib::ptr_array_items::<DiskNode>((*node).children) {
        let name = cstr((*child).name).unwrap_or_default();
        let crel = join(rel, name);
        let history = !c.space.inside && rel.is_empty() && name == b".git";
        if history || c.nested.contains(&crel) {
            // counted apart
        } else if c.holders.contains(&crel) {
            find_ignored(c, child, &crel, out);
        } else if (*child).size > 0 {
            out.push(GitSpaceEntry { path: build(c.root, &crel), size: (*child).size, count: (*child).n_files, dir: true });
        }
    }
    for f in glib::array_items::<DiskFile>((*node).files) {
        if f.size == 0 {
            continue;
        }
        let frel = join(rel, cstr(f.name).unwrap_or_default());
        if !c.listed.contains(&frel) {
            out.push(GitSpaceEntry { path: build(c.root, &frel), size: f.size, count: 1, dir: false });
        }
    }
}

/// The room of the git work tree holding the folder of a scan that ran:
/// None outside one, or when cancelled
///
/// # Safety
/// `scan` is a scan that ran (C-shaped, core/disk_scan.rs).
pub unsafe fn git_space_compute(scan: *mut DiskScan, cancel: Option<&gio::Cancellable>) -> Option<GitSpace> {
    let root_node = disk_scan_root(scan);
    let root = disk_scan_root_path(scan);
    if root_node.is_null() || root.is_null() {
        return None;
    }
    let canon = canonical(cstr(root).unwrap_or_default());
    // git run on the machine, the sizes from the scan's listing
    let c_canon = cstring(&canon);
    let remote = vfs_is_remote(&canon);
    let cancel_ptr: *mut c_void = cancel.map_or(null_mut(), |c| c.as_ptr().cast());
    let top = if remote { glib::take(git_remote_top(c_canon.as_ptr(), cancel_ptr)) } else { find_root(&canon) }?;
    let mut c = Ctx {
        scan,
        root,
        prefix: path_prefix(&top, &canon),
        cancel,
        space: GitSpace { inside: canon != top, top: cstring(&top), ..GitSpace::default() },
        dirs: HashMap::new(),
        listed: HashSet::new(),
        holders: HashSet::new(),
        nested: HashSet::new(),
        inodes: HashSet::new(),
    };
    index_dirs(&mut c.dirs, root_node, b"");

    let listed = if remote {
        let top = cstring(&top);
        git_remote_list_files_by_kind(top.as_ptr(), on_file, (&mut c as *mut Ctx).cast(), cancel_ptr) != 0
    } else {
        list_files_by_kind(&top, false, &mut |rel, kind| file_found(&mut c, rel, kind))
    };
    if !listed || cancelled(&c) {
        return None;
    }
    let s = &mut c.space;
    if !s.inside {
        if let Some(&git) = c.dirs.get(&b".git"[..]) {
            s.history = DiskTally { size: (*git).size, count: (*git).n_files };
        }
    }
    let size = s.tracked.size.wrapping_add(s.untracked.size).wrapping_add(s.history.size).wrapping_add(s.nested.size);
    let count = s.tracked.count.wrapping_add(s.untracked.count).wrapping_add(s.history.count).wrapping_add(s.nested.count);
    s.ignored.size = (*root_node).size.saturating_sub(size);
    s.ignored.count = (*root_node).n_files.saturating_sub(count);
    let mut all = Vec::new();
    find_ignored(&c, root_node, b"", &mut all);
    all.sort_by(|a, b| b.size.cmp(&a.size));
    all.truncate(TOP);
    c.space.ignored_top = all;
    Some(c.space)
}
