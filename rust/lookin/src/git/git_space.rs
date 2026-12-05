//! The room of a git work tree in a disk scan (see src/git/git_space.h)

use crate::core::disk_scan::{disk_scan_is_excluded, disk_scan_lstat, disk_scan_root, disk_scan_root_path, DiskFile, DiskNode, DiskScan, DiskTally};
use crate::git::git_remote::{git_remote_list_files_by_kind, git_remote_top};
use crate::glib::{self, cstr, GArray, Gboolean};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

/// GIT_SPACE_TOP
const TOP: usize = 10;
/// GitFileKind
const FILE_TRACKED: c_int = 0;

const IFMT: u32 = 0o17_0000;
const IFDIR: u32 = 0o4_0000;
const IFREG: u32 = 0o10_0000;
#[cfg(not(windows))]
const IFLNK: u32 = 0o12_0000;

type GitKindFunc = unsafe extern "C" fn(*const c_char, c_int, *mut c_void) -> Gboolean;

extern "C" {
    fn g_canonicalize_filename(filename: *const c_char, relative_to: *const c_char) -> *mut c_char;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_array_set_clear_func(array: *mut GArray, clear: unsafe extern "C" fn(*mut c_void));
    fn g_array_insert_vals(array: *mut GArray, index: c_uint, data: *const c_void, len: c_uint) -> *mut GArray;
    fn g_array_remove_index(array: *mut GArray, index: c_uint) -> *mut GArray;
    // src/core/vfs.h and src/git/git_utils.h, called by name
    fn vfs_is_remote(path: *const c_char) -> Gboolean;
    fn find_git_root(start_dir: *const c_char) -> *mut c_char;
    fn git_path_prefix(top: *const c_char, path: *const c_char) -> *mut c_char;
    fn git_list_files_by_kind(root: *const c_char, with_ignored: Gboolean, func: GitKindFunc, data: *mut c_void) -> Gboolean;
}

/// GitSpaceEntry
#[repr(C)]
pub struct GitSpaceEntry {
    pub path: *mut c_char,
    pub size: u64,
    pub count: u64,
    pub dir: Gboolean,
}

/// GitSpace
#[repr(C)]
pub struct GitSpace {
    pub top: *mut c_char,
    pub top_shown: *mut c_char,
    pub inside: Gboolean,
    pub tracked: DiskTally,
    pub untracked: DiskTally,
    pub ignored: DiskTally,
    pub history: DiskTally,
    pub nested: DiskTally,
    pub ignored_top: *mut GArray, // GitSpaceEntry
    pub tracked_top: *mut GArray, // GitSpaceEntry
}

struct Ctx {
    scan: *mut DiskScan,
    root: *const c_char, // the scan's root path
    // the root below the top, '/'-separated with a final '/', "" when the
    // root is the top
    prefix: Vec<u8>,
    cancel: *mut c_void,
    space: *mut GitSpace,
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

unsafe extern "C" fn entry_clear(data: *mut c_void) {
    glib::g_free((*data.cast::<GitSpaceEntry>()).path.cast());
}

unsafe fn entries_new() -> *mut GArray {
    let a = glib::g_array_new(0, 1, std::mem::size_of::<GitSpaceEntry>() as u32);
    g_array_set_clear_func(a, entry_clear);
    a
}

/// # Safety
/// `space` is NULL or a result of git_space_compute()
#[no_mangle]
pub unsafe extern "C" fn git_space_free(space: *mut GitSpace) {
    let Some(sp) = space.as_mut() else { return };
    glib::g_free(sp.top.cast());
    glib::g_free(sp.top_shown.cast());
    glib::g_array_unref(sp.ignored_top);
    glib::g_array_unref(sp.tracked_top);
    glib::g_free(space.cast());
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

/// Keep e among the GIT_SPACE_TOP largest of top (largest first); takes its path
unsafe fn keep_largest(top: *mut GArray, e: GitSpaceEntry) {
    let items = glib::array_items::<GitSpaceEntry>(top);
    let mut at = items.len();
    while at > 0 && items[at - 1].size < e.size {
        at -= 1;
    }
    if at >= TOP {
        glib::g_free(e.path.cast());
        return;
    }
    g_array_insert_vals(top, at as c_uint, (&e as *const GitSpaceEntry).cast(), 1);
    if (*top).len as usize > TOP {
        g_array_remove_index(top, (*top).len - 1);
    }
}

unsafe fn build(root: *const c_char, rel: &[u8]) -> *mut c_char {
    let rel = glib::cstring(rel);
    g_build_filename(root, rel.as_ptr(), null::<c_char>())
}

unsafe extern "C" fn on_file(rel: *const c_char, kind: c_int, data: *mut c_void) -> Gboolean {
    let c = &mut *data.cast::<Ctx>();
    if g_cancellable_is_cancelled(c.cancel) != 0 {
        return 0;
    }
    let rel = cstr(rel).unwrap_or_default();
    if !c.prefix.is_empty() && !rel.starts_with(&c.prefix) {
        return 1; // beside the root
    }
    let mut r = &rel[c.prefix.len()..];
    while let [head @ .., b'/'] = r {
        r = head; // "repo/": a nested repository
    }
    if r.is_empty() {
        return 1;
    }
    let parent = match r.iter().rposition(|&ch| ch == b'/') {
        Some(i) => &r[..i],
        None => b"",
    };
    if !c.dirs.contains_key(parent) {
        return 1; // excluded, another filesystem...
    }
    let full = build(c.root, r);
    let mut st: libc::stat = std::mem::zeroed();
    if disk_scan_is_excluded(c.scan, full) != 0 || disk_scan_lstat(c.scan, full, &mut st) == 0 {
        glib::g_free(full.cast());
        return 1;
    }
    let sp = &mut *c.space;
    if file_type(&st) == IFDIR {
        // a submodule or a repository of its own
        if let Some(&node) = c.dirs.get(r) {
            if c.nested.insert(r.to_vec()) {
                sp.nested.size = sp.nested.size.wrapping_add((*node).size);
                sp.nested.count = sp.nested.count.wrapping_add((*node).n_files);
                add_holders(&mut c.holders, r);
            }
        }
        glib::g_free(full.cast());
        return 1;
    }
    let regular = file_type(&st) == IFREG;
    if !regular && !is_symlink(&st) {
        glib::g_free(full.cast());
        return 1;
    }
    #[cfg(not(windows))]
    if regular && st.st_nlink > 1 && !c.inodes.insert((st.st_dev as u64, st.st_ino as u64)) {
        // the scan counts a file once
        glib::g_free(full.cast());
        return 1;
    }
    let size = if st.st_size > 0 { st.st_size as u64 } else { 0 };
    let t = if kind == FILE_TRACKED { &mut sp.tracked } else { &mut sp.untracked };
    t.size = t.size.wrapping_add(size);
    if regular {
        t.count += 1;
    }
    add_holders(&mut c.holders, r);
    if kind == FILE_TRACKED && regular && size > 0 {
        keep_largest(sp.tracked_top, GitSpaceEntry { path: full, size, count: 1, dir: 0 });
    } else {
        glib::g_free(full.cast());
    }
    c.listed.insert(r.to_vec());
    1
}

/// The ignored entries below node (at rel): the folders holding nothing
/// listed, and the files kept by the scan that are not listed
unsafe fn find_ignored(c: &Ctx, node: *mut DiskNode, rel: &[u8], out: &mut Vec<GitSpaceEntry>) {
    for &child in glib::ptr_array_items::<DiskNode>((*node).children) {
        let name = cstr((*child).name).unwrap_or_default();
        let crel = join(rel, name);
        let history = (*c.space).inside == 0 && rel.is_empty() && name == b".git";
        if history || c.nested.contains(&crel) {
            // counted apart
        } else if c.holders.contains(&crel) {
            find_ignored(c, child, &crel, out);
        } else if (*child).size > 0 {
            out.push(GitSpaceEntry { path: build(c.root, &crel), size: (*child).size, count: (*child).n_files, dir: 1 });
        }
    }
    for f in glib::array_items::<DiskFile>((*node).files) {
        if f.size == 0 {
            continue;
        }
        let frel = join(rel, cstr(f.name).unwrap_or_default());
        if !c.listed.contains(&frel) {
            out.push(GitSpaceEntry { path: build(c.root, &frel), size: f.size, count: 1, dir: 0 });
        }
    }
}

/// # Safety
/// `scan` is a scan that ran; `cancel` NULL or a GCancellable
#[no_mangle]
pub unsafe extern "C" fn git_space_compute(scan: *mut DiskScan, cancel: *mut c_void) -> *mut GitSpace {
    let root_node = disk_scan_root(scan);
    let root = disk_scan_root_path(scan);
    if root_node.is_null() || root.is_null() {
        return null_mut();
    }
    let canon = g_canonicalize_filename(root, null());
    // git run on the machine, the sizes from the scan's listing
    let remote = vfs_is_remote(canon) != 0;
    let top = if remote { git_remote_top(canon, cancel) } else { find_git_root(canon) };
    if top.is_null() {
        glib::g_free(canon.cast());
        return null_mut();
    }
    let sp = glib::g_malloc0(std::mem::size_of::<GitSpace>()).cast::<GitSpace>();
    (*sp).top = top;
    (*sp).inside = (cstr(canon) != cstr(top)) as Gboolean;
    (*sp).ignored_top = entries_new();
    (*sp).tracked_top = entries_new();
    let prefix = glib::take(git_path_prefix(top, canon)).unwrap_or_default();
    let mut c = Ctx {
        scan,
        root,
        prefix,
        cancel,
        space: sp,
        dirs: HashMap::new(),
        listed: HashSet::new(),
        holders: HashSet::new(),
        nested: HashSet::new(),
        inodes: HashSet::new(),
    };
    index_dirs(&mut c.dirs, root_node, b"");

    let data = (&mut c as *mut Ctx).cast();
    let listed = if remote { git_remote_list_files_by_kind(top, on_file, data, cancel) } else { git_list_files_by_kind(top, 0, on_file, data) };
    let ok = listed != 0 && g_cancellable_is_cancelled(cancel) == 0;
    if ok {
        let s = &mut *sp;
        if s.inside == 0 {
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
        for (i, e) in all.into_iter().enumerate() {
            if i < TOP {
                glib::g_array_append_vals(s.ignored_top, (&e as *const GitSpaceEntry).cast(), 1);
            } else {
                glib::g_free(e.path.cast());
            }
        }
    }
    glib::g_free(canon.cast());
    if !ok {
        git_space_free(sp);
        return null_mut();
    }
    sp
}
