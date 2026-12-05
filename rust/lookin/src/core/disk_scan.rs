//! Disk usage of a folder, read in a worker thread (see
//! src/core/disk_scan.h). The tree and the statistics are the C structures
//! of the header (read by the disk usage views and git_space); the scan
//! itself is opaque to C.

use crate::core::disk_remote::{self, DiskRemoteListing};
use crate::glib::{self, cstr, strdup, GArray, GHashTable, GPtrArray, Gboolean};
use std::cell::UnsafeCell;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};

#[path = "disk_scan_tree.rs"]
mod tree;
pub use tree::*;

/// GStatBuf (see disk_remote.rs)
type GStatBuf = libc::stat;

const DIR_FILES: c_uint = 20; // DISK_SCAN_DIR_FILES
const TOP_FILES: c_uint = 50; // DISK_SCAN_TOP_FILES
const MAX_ERRORS: c_uint = 100; // DISK_SCAN_MAX_ERRORS
/// Longest extension counted as one ("tar.gz" counts as "gz"); longer: none
const EXT_MAX: usize = 12;

const AGE_COUNT: usize = 6;
const SIZE_COUNT: usize = 10;
const SIZE_TINY: c_int = 1;
const SIZE_HUGE: c_int = 9;

/// DiskFilterVerdict
const FILTER_SKIP: c_int = 1;
const FILTER_ALL: c_int = 2;

const IFMT: u32 = 0o17_0000;
const IFDIR: u32 = 0o4_0000;
const IFREG: u32 = 0o10_0000;
#[cfg(not(windows))]
const IFLNK: u32 = 0o12_0000;

#[cfg(not(windows))]
pub(crate) const SEP: u8 = b'/';
#[cfg(windows)]
pub(crate) const SEP: u8 = b'\\';

/// G_IS_DIR_SEPARATOR
pub(crate) fn is_sep(c: u8) -> bool {
    c == SEP || (cfg!(windows) && c == b'/')
}

#[repr(C)]
pub struct DiskFile {
    pub name: *mut c_char,
    pub size: u64,
    pub disk: u64,
    pub mtime: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DiskTally {
    pub size: u64,
    pub count: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskNode {
    pub name: *mut c_char,
    pub parent: *mut DiskNode,
    pub children: *mut GPtrArray, // DiskNode*, largest first
    pub files: *mut GArray,       // DiskFile, largest first
    pub size: u64,
    pub disk: u64,
    pub files_size: u64,
    pub files_count: u64,
    pub n_files: u64,
    pub n_dirs: u64,
    pub mtime: i64,
    pub unreadable: Gboolean,
    pub sizes: [DiskTally; SIZE_COUNT],
    pub ages: [DiskTally; AGE_COUNT],
}

#[repr(C)]
pub struct DiskBigFile {
    pub path: *mut c_char,
    pub size: u64,
    pub mtime: i64,
}

#[repr(C)]
pub struct DiskError {
    pub path: *mut c_char,
    pub message: *mut c_char,
}

#[repr(C)]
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
    pub errors: *mut GArray,             // DiskError
    pub largest: *mut GArray,            // DiskBigFile
    pub extensions: *mut GHashTable,     // extension -> DiskTally*
    pub ages: [DiskTally; AGE_COUNT],
    pub sizes: [DiskTally; SIZE_COUNT],
    pub oldest: i64,
    pub newest: i64,
    pub max_depth: c_uint,
    pub deepest: *mut c_char,
    pub now: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskScanSnapshot {
    pub files: u64,
    pub dirs: u64,
    pub size: u64,
    pub disk: u64,
    pub top_done: c_uint,
    pub top_total: c_uint,
    pub fs_used: u64,
    pub current: *mut c_char,
    pub top: *mut GPtrArray, // DiskNode* copies
    pub root_files_size: u64,
    pub root_files_count: u64,
    pub done: Gboolean,
}

type DiskScanFilter = Option<unsafe extern "C" fn(*const c_char, Gboolean, *mut c_void) -> c_int>;

/// What only disk_scan_run()'s thread changes while it runs
struct Work {
    root_path: *mut c_char,
    root: Vec<u8>, // root_path's bytes
    one_filesystem: bool,
    tree: *mut DiskNode,
    stats: DiskStats,
    path: Vec<u8>, // the folder being read, NUL-terminated
    inodes: HashSet<(u64, u64)>,
    excluded: HashSet<Vec<u8>>,
    filter: DiskScanFilter,
    filter_data: *mut c_void,
    root_dev: u64,
    cancel: *mut c_void,
    cancelled: bool,
    listing: *mut DiskRemoteListing,
}

/// DiskScan (opaque to C): the progress is shared with any thread
pub struct DiskScan {
    work: UnsafeCell<Work>,
    progress: Mutex<DiskScanSnapshot>,
}

extern "C" {
    fn g_lstat(filename: *const c_char, buf: *mut GStatBuf) -> c_int;
    fn g_stat(filename: *const c_char, buf: *mut GStatBuf) -> c_int;
    fn g_strerror(errnum: c_int) -> *const c_char;
    fn g_path_skip_root(file_name: *const c_char) -> *const c_char;
    fn g_get_real_time() -> i64;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_error_free(error: *mut c_void);
    fn g_array_set_size(array: *mut GArray, length: c_uint) -> *mut GArray;
    fn g_array_insert_vals(array: *mut GArray, index: c_uint, data: *const c_void, len: c_uint) -> *mut GArray;
    fn g_ptr_array_new_full(reserved: c_uint, free_func: Option<unsafe extern "C" fn(*mut c_void)>) -> *mut GPtrArray;
    fn g_hash_table_unref(table: *mut GHashTable);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_query_filesystem_info(file: *mut c_void, attributes: *const c_char, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_file_info_has_attribute(info: *mut c_void, attribute: *const c_char) -> Gboolean;
    fn g_file_info_get_attribute_uint64(info: *mut c_void, attribute: *const c_char) -> u64;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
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
    // src/core/vfs.h and ssh_process.h, called by name
    fn vfs_is_remote(path: *const c_char) -> Gboolean;
    fn vfs_spawn(path: *const c_char, command: *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn ssh_process_get_stdin(p: *mut c_void) -> *mut c_void;
    fn ssh_process_get_stdout(p: *mut c_void) -> *mut c_void;
    fn ssh_process_force_exit(p: *mut c_void);
    fn ssh_process_wait(p: *mut c_void) -> c_int;
    fn ssh_process_free(p: *mut c_void);
}

fn is_cancelled(cancel: *mut c_void) -> bool {
    // SAFETY: NULL or a GCancellable
    unsafe { g_cancellable_is_cancelled(cancel) != 0 }
}

fn strerror(code: c_int) -> Vec<u8> {
    // SAFETY: GLib's static message
    unsafe { cstr(g_strerror(code)).unwrap_or_default().to_vec() }
}

fn errno() -> c_int {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn lock(m: &Mutex<DiskScanSnapshot>) -> MutexGuard<'_, DiskScanSnapshot> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// Nodes

pub(crate) unsafe fn node_new(name: &[u8], parent: *mut DiskNode) -> *mut DiskNode {
    let n = glib::g_malloc0(std::mem::size_of::<DiskNode>()).cast::<DiskNode>();
    (*n).name = strdup(name);
    (*n).parent = parent;
    n
}

pub(crate) unsafe extern "C" fn node_free(data: *mut c_void) {
    let n = data.cast::<DiskNode>();
    if n.is_null() {
        return;
    }
    if !(*n).children.is_null() {
        glib::g_ptr_array_unref((*n).children);
    }
    if !(*n).files.is_null() {
        for f in glib::array_items::<DiskFile>((*n).files) {
            glib::g_free(f.name.cast());
        }
        glib::g_array_unref((*n).files);
    }
    glib::g_free((*n).name.cast());
    glib::g_free(n.cast());
}

/// A copy of a node's own values, without its children and files
unsafe fn node_copy_flat(n: *const DiskNode) -> *mut DiskNode {
    let c = glib::g_malloc(std::mem::size_of::<DiskNode>()).cast::<DiskNode>();
    c.write(*n);
    (*c).name = glib::g_strdup((*n).name);
    (*c).parent = null_mut();
    (*c).children = null_mut();
    (*c).files = null_mut();
    c
}

/// A copy of path without trailing separator (a filesystem root keeps its own)
pub(crate) fn trimmed_path(path: &[u8]) -> Vec<u8> {
    let mut len = path.len();
    while len > 1 && is_sep(path[len - 1]) {
        let c = glib::cstring(&path[..len]);
        // SAFETY: a C string
        let skip = unsafe { g_path_skip_root(c.as_ptr()) };
        if !skip.is_null() && skip == c.as_ptr().wrapping_add(len) {
            break;
        }
        len -= 1;
    }
    path[..len].to_vec()
}

/// # Safety
/// `root` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn disk_scan_new(root: *const c_char, one_filesystem: Gboolean) -> *mut DiskScan {
    let root = match cstr(root) {
        Some(r) if !r.is_empty() => r,
        _ => b".",
    };
    let path = trimmed_path(root);
    let mut buf = path.clone();
    buf.push(0);
    let progress = DiskScanSnapshot {
        files: 0,
        dirs: 0,
        size: 0,
        disk: 0,
        top_done: 0,
        top_total: 0,
        fs_used: 0,
        current: null_mut(),
        top: glib::g_ptr_array_new_with_free_func(Some(node_free)),
        root_files_size: 0,
        root_files_count: 0,
        done: 0,
    };
    let stats = DiskStats {
        size: 0,
        disk: 0,
        n_files: 0,
        n_dirs: 0,
        n_symlinks: 0,
        n_special: 0,
        n_hardlinks: 0,
        n_empty_files: 0,
        n_empty_dirs: 0,
        n_mounts: 0,
        n_excluded: 0,
        n_errors: 0,
        errors: glib::g_array_new(0, 0, std::mem::size_of::<DiskError>() as u32),
        largest: glib::g_array_new(0, 0, std::mem::size_of::<DiskBigFile>() as u32),
        extensions: glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free)),
        ages: [DiskTally::default(); AGE_COUNT],
        sizes: [DiskTally::default(); SIZE_COUNT],
        oldest: 0,
        newest: 0,
        max_depth: 0,
        deepest: null_mut(),
        now: 0,
    };
    let work = Work {
        root_path: strdup(&path),
        tree: node_new(&path, null_mut()),
        root: path,
        one_filesystem: one_filesystem != 0,
        stats,
        path: buf,
        inodes: HashSet::new(),
        excluded: HashSet::new(),
        filter: None,
        filter_data: null_mut(),
        root_dev: 0,
        cancel: null_mut(),
        cancelled: false,
        listing: null_mut(),
    };
    Box::into_raw(Box::new(DiskScan { work: UnsafeCell::new(work), progress: Mutex::new(progress) }))
}

/// # Safety
/// `s` is NULL or a scan of disk_scan_new(), not running
#[no_mangle]
pub unsafe extern "C" fn disk_scan_free(s: *mut DiskScan) {
    if s.is_null() {
        return;
    }
    let s = Box::from_raw(s);
    let w = &mut *s.work.get();
    node_free(w.tree.cast());
    for e in glib::array_items::<DiskError>(w.stats.errors) {
        glib::g_free(e.path.cast());
        glib::g_free(e.message.cast());
    }
    glib::g_array_unref(w.stats.errors);
    for f in glib::array_items::<DiskBigFile>(w.stats.largest) {
        glib::g_free(f.path.cast());
    }
    glib::g_array_unref(w.stats.largest);
    g_hash_table_unref(w.stats.extensions);
    glib::g_free(w.stats.deepest.cast());
    disk_remote::disk_remote_listing_free(w.listing);
    let mut progress = lock(&s.progress);
    disk_scan_snapshot_clear(&mut *progress);
    drop(progress);
    glib::g_free(w.root_path.cast());
}

// ---------------------------------------------------------------------------
// Groups

#[no_mangle]
pub extern "C" fn disk_age_of(mtime: i64, now: i64) -> c_int {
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

#[no_mangle]
pub extern "C" fn disk_size_of(size: u64) -> c_int {
    if size == 0 {
        return 0;
    }
    match SIZE_TOPS.iter().position(|&top| size < top) {
        Some(i) => SIZE_TINY + i as c_int,
        None => SIZE_HUGE,
    }
}

/// # Safety
/// `min` and `max` are NULL or writable
#[no_mangle]
pub unsafe extern "C" fn disk_size_bounds(group: c_int, min: *mut i64, max: *mut i64) {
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
    if !min.is_null() {
        *min = lo;
    }
    if !max.is_null() {
        *max = hi;
    }
}

/// The groups of from added to into (add) or taken from it
pub(crate) fn tally_add(into: &mut [DiskTally], from: &[DiskTally], add: bool) {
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

unsafe fn add_error(w: &mut Work, path: &[u8], message: &[u8]) {
    w.stats.n_errors += 1;
    if (*w.stats.errors).len >= MAX_ERRORS {
        return;
    }
    let e = DiskError { path: strdup(path), message: strdup(message) };
    glib::g_array_append_vals(w.stats.errors, (&e as *const DiskError).cast(), 1);
}

/// Index where a file of this size goes in sizes (largest first), keeping
/// max entries at most; None when it is too small to be kept
fn top_slot(sizes: &[u64], size: u64, max: c_uint) -> Option<usize> {
    let n = sizes.len();
    if n >= max as usize && size <= sizes[n - 1] {
        return None;
    }
    let mut i = n;
    while i > 0 && sizes[i - 1] < size {
        i -= 1;
    }
    Some(i)
}

unsafe fn keep_dir_file(node: *mut DiskNode, name: &[u8], size: u64, disk: u64, mtime: i64) {
    if (*node).files.is_null() {
        (*node).files = glib::g_array_new(0, 0, std::mem::size_of::<DiskFile>() as u32);
    }
    let files = (*node).files;
    let sizes: Vec<u64> = glib::array_items::<DiskFile>(files).iter().map(|f| f.size).collect();
    let Some(i) = top_slot(&sizes, size, DIR_FILES) else { return };
    if (*files).len >= DIR_FILES {
        glib::g_free(glib::array_items::<DiskFile>(files)[(*files).len as usize - 1].name.cast());
        g_array_set_size(files, (*files).len - 1);
    }
    let f = DiskFile { name: strdup(name), size, disk, mtime };
    g_array_insert_vals(files, i as c_uint, (&f as *const DiskFile).cast(), 1);
}

unsafe fn keep_big_file(st: &mut DiskStats, path: &[u8], size: u64, mtime: i64) {
    let sizes: Vec<u64> = glib::array_items::<DiskBigFile>(st.largest).iter().map(|f| f.size).collect();
    let Some(i) = top_slot(&sizes, size, TOP_FILES) else { return };
    if (*st.largest).len >= TOP_FILES {
        glib::g_free(glib::array_items::<DiskBigFile>(st.largest)[(*st.largest).len as usize - 1].path.cast());
        g_array_set_size(st.largest, (*st.largest).len - 1);
    }
    let f = DiskBigFile { path: strdup(path), size, mtime };
    g_array_insert_vals(st.largest, i as c_uint, (&f as *const DiskBigFile).cast(), 1);
}

/// Lower-case extension of a file name ("" for none or a long one)
fn extension_key(name: &[u8]) -> Vec<u8> {
    match name.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() && name.len() - dot - 1 <= EXT_MAX => name[dot + 1..].to_ascii_lowercase(),
        _ => Vec::new(),
    }
}

impl Work {
    /// The path being read, without its NUL
    fn path(&self) -> &[u8] {
        &self.path[..self.path.len() - 1]
    }

    fn path_truncate(&mut self, len: usize) {
        self.path.truncate(len);
        self.path.push(0);
    }

    /// The path becomes the one of name inside the folder of length base
    fn path_enter(&mut self, base: usize, name: &[u8]) {
        self.path.truncate(base);
        if base > 0 && !is_sep(self.path[base - 1]) {
            self.path.push(SEP);
        }
        self.path.extend_from_slice(name);
        self.path.push(0);
    }

    fn path_ptr(&self) -> *const c_char {
        self.path.as_ptr().cast()
    }

    /// The path below the root
    fn rel(&self) -> &[u8] {
        let p = self.path();
        let mut i = self.root.len().min(p.len());
        while i < p.len() && is_sep(p[i]) {
            i += 1;
        }
        &p[i..]
    }

    /// A regular file directly in node (its path is the path)
    unsafe fn add_file(&mut self, node: *mut DiskNode, name: &[u8], size: u64, disk: u64, mtime: i64) {
        keep_dir_file(node, name, size, disk, mtime);
        let n = &mut *node;
        n.files_size = n.files_size.wrapping_add(size);
        n.files_count += 1;
        n.n_files += 1;
        n.size = n.size.wrapping_add(size);
        n.disk = n.disk.wrapping_add(disk);
        if mtime > n.mtime {
            n.mtime = mtime;
        }

        let st = &mut self.stats;
        st.n_files += 1;
        st.size = st.size.wrapping_add(size);
        st.disk = st.disk.wrapping_add(disk);
        if size == 0 {
            st.n_empty_files += 1;
        }
        let age = disk_age_of(mtime, st.now) as usize;
        let group = disk_size_of(size) as usize;
        for t in [&mut st.ages[age], &mut st.sizes[group], &mut n.ages[age], &mut n.sizes[group]] {
            t.size = t.size.wrapping_add(size);
            t.count += 1;
        }
        if st.oldest == 0 || mtime < st.oldest {
            st.oldest = mtime;
        }
        if mtime > st.newest {
            st.newest = mtime;
        }
        let ext = glib::cstring(&extension_key(name));
        let mut t = glib::g_hash_table_lookup(st.extensions, ext.as_ptr().cast()).cast::<DiskTally>();
        if t.is_null() {
            t = glib::g_malloc0(std::mem::size_of::<DiskTally>()).cast();
            glib::g_hash_table_insert(st.extensions, glib::g_strdup(ext.as_ptr()).cast(), t.cast());
        }
        (*t).size = (*t).size.wrapping_add(size);
        (*t).count += 1;
        let path = self.path().to_vec();
        keep_big_file(&mut self.stats, &path, size, mtime);
    }

    /// Is this file already counted through another of its links? (it is
    /// recorded when not)
    #[cfg(not(windows))]
    fn seen_link(&mut self, st: &GStatBuf) -> bool {
        if st.st_nlink <= 1 {
            return false;
        }
        !self.inodes.insert((st.st_dev as u64, st.st_ino as u64))
    }

    #[cfg(windows)]
    fn seen_link(&mut self, _st: &GStatBuf) -> bool {
        false
    }
}

fn file_type(st: &GStatBuf) -> u32 {
    st.st_mode as u32 & IFMT
}

#[cfg(not(windows))]
fn disk_bytes(st: &GStatBuf) -> u64 {
    (st.st_blocks as u64).wrapping_mul(512)
}

#[cfg(windows)]
fn disk_bytes(st: &GStatBuf) -> u64 {
    st.st_size as u64
}

#[cfg(not(windows))]
fn is_symlink(st: &GStatBuf) -> bool {
    file_type(st) == IFLNK
}

#[cfg(windows)]
fn is_symlink(_st: &GStatBuf) -> bool {
    false
}

/// Compare nodes: largest first, then by name
unsafe fn compare_size(x: *const DiskNode, y: *const DiskNode) -> std::cmp::Ordering {
    (*y).size.cmp(&(*x).size).then_with(|| cstr((*x).name).cmp(&cstr((*y).name)))
}

pub(crate) unsafe fn sort_children(children: *mut GPtrArray) {
    if children.is_null() || (*children).len == 0 {
        return;
    }
    let items = std::slice::from_raw_parts_mut((*children).pdata.cast::<*mut DiskNode>(), (*children).len as usize);
    items.sort_by(|a, b| compare_size(*a, *b));
}

/// Read the folder of node (its path is the path), depth 0 for the root;
/// filtered: its entries go through the filter
unsafe fn scan_dir(s: &DiskScan, w: &mut Work, node: *mut DiskNode, depth: c_uint, filtered: bool) {
    if is_cancelled(w.cancel) {
        w.cancelled = true;
        return;
    }
    {
        let mut p = lock(&s.progress);
        glib::g_free(p.current.cast());
        p.current = strdup(w.path());
    }

    // (name, its stat for a remote folder)
    let mut names: Vec<(CString, *const GStatBuf)> = Vec::new();
    let listed = !w.listing.is_null();
    if listed {
        let rel_dir = glib::cstring(w.rel());
        let entries = disk_remote::disk_remote_listing_dir(w.listing, rel_dir.as_ptr());
        if !entries.is_null() {
            for (k, v) in glib::hash_table_pairs(entries) {
                names.push((glib::cstring(cstr(k.cast()).unwrap_or_default()), v.cast_const().cast()));
            }
        }
    } else {
        let mut err: *mut c_void = null_mut();
        let dir = g_dir_open(w.path_ptr(), 0, &mut err);
        if dir.is_null() {
            (*node).unreadable = 1;
            let message = if err.is_null() { Vec::new() } else { cstr((*err.cast::<glib::GErrorHead>()).message).unwrap_or_default().to_vec() };
            let path = w.path().to_vec();
            add_error(w, &path, &message);
            if !err.is_null() {
                g_error_free(err);
            }
            return;
        }
        // Names first, the folder closed before going down: a deep tree
        // does not keep a descriptor per level
        loop {
            let name = g_dir_read_name(dir);
            if name.is_null() {
                break;
            }
            names.push((glib::cstring(cstr(name).unwrap_or_default()), null()));
        }
        g_dir_close(dir);
    }
    if names.is_empty() && depth > 0 {
        w.stats.n_empty_dirs += 1;
    }

    let base = w.path().len();
    let excluded = !w.excluded.is_empty();
    // (index in names, read unfiltered, own blocks)
    let mut subdirs: Vec<(usize, bool, u64)> = Vec::new();
    let (mut files, mut size, mut disk) = (0u64, 0u64, 0u64);
    for (i, (name, listed_st)) in names.iter().enumerate() {
        let name = name.as_bytes();
        w.path_enter(base, name);
        if excluded && w.excluded.contains(w.path()) {
            w.stats.n_excluded += 1;
            continue;
        }
        let mut st: GStatBuf = std::mem::zeroed();
        if listed {
            st = **listed_st;
        } else if g_lstat(w.path_ptr(), &mut st) != 0 {
            let message = strerror(errno());
            let path = w.path().to_vec();
            add_error(w, &path, &message);
            continue;
        }
        let mut all = !filtered;
        if filtered {
            let dir = file_type(&st) == IFDIR && !is_symlink(&st);
            let rel = w.path_ptr().add(w.path().len() - w.rel().len());
            let v = match w.filter {
                Some(f) => f(rel, dir as Gboolean, w.filter_data),
                None => 0,
            };
            if v == FILTER_SKIP {
                continue;
            }
            all = v == FILTER_ALL;
        }
        if is_symlink(&st) {
            w.stats.n_symlinks += 1;
        } else if file_type(&st) == IFDIR {
            if w.one_filesystem && st.st_dev as u64 != w.root_dev {
                w.stats.n_mounts += 1;
            } else {
                subdirs.push((i, all, disk_bytes(&st)));
            }
        } else if file_type(&st) != IFREG {
            w.stats.n_special += 1;
        } else if w.seen_link(&st) {
            w.stats.n_hardlinks += 1;
        } else {
            let bytes = disk_bytes(&st);
            w.add_file(node, name, st.st_size as u64, bytes, st.st_mtime as i64);
            files += 1;
            size = size.wrapping_add(st.st_size as u64);
            disk = disk.wrapping_add(bytes);
        }
    }
    w.path_truncate(base);
    for &(_, _, bytes) in &subdirs {
        disk = disk.wrapping_add(bytes);
    }

    {
        let mut p = lock(&s.progress);
        p.files = p.files.wrapping_add(files);
        p.size = p.size.wrapping_add(size);
        p.disk = p.disk.wrapping_add(disk);
        p.dirs = p.dirs.wrapping_add(subdirs.len() as u64);
        if depth == 0 {
            p.top_total = subdirs.len() as c_uint;
            p.root_files_size = (*node).files_size;
            p.root_files_count = (*node).files_count;
        }
    }

    for &(i, all, bytes) in &subdirs {
        let name = names[i].0.as_bytes();
        let child = node_new(name, node);
        // A folder's own blocks are used on disk too (as du counts them)
        (*child).disk = bytes;
        w.stats.disk = w.stats.disk.wrapping_add(bytes);
        w.path_enter(base, name);
        let d = depth + 1;
        w.stats.n_dirs += 1;
        if d > w.stats.max_depth {
            w.stats.max_depth = d;
            glib::g_free(w.stats.deepest.cast());
            w.stats.deepest = strdup(w.path());
        }
        scan_dir(s, w, child, d, !all);
        w.path_truncate(base);

        let n = &mut *node;
        let c = &*child;
        n.size = n.size.wrapping_add(c.size);
        n.disk = n.disk.wrapping_add(c.disk);
        n.n_files = n.n_files.wrapping_add(c.n_files);
        n.n_dirs = n.n_dirs.wrapping_add(c.n_dirs + 1);
        tally_add(&mut n.sizes, &c.sizes, true);
        tally_add(&mut n.ages, &c.ages, true);
        if c.mtime > n.mtime {
            n.mtime = c.mtime;
        }
        if n.children.is_null() {
            n.children = glib::g_ptr_array_new_with_free_func(Some(node_free));
        }
        glib::g_ptr_array_add(n.children, child.cast());
        if depth == 0 {
            let mut p = lock(&s.progress);
            p.top_done += 1;
            glib::g_ptr_array_add(p.top, node_copy_flat(child).cast());
        }
        if w.cancelled {
            break;
        }
    }
    sort_children((*node).children);
}

/// Is path the mount point of its filesystem? (its parent is on another one)
unsafe fn is_mount_point(path: *const c_char, st: &GStatBuf) -> bool {
    let skip = g_path_skip_root(path);
    if !skip.is_null() && *skip == 0 {
        return true;
    }
    #[cfg(not(windows))]
    {
        let parent = glib::g_path_get_dirname(path);
        let mut pst: GStatBuf = std::mem::zeroed();
        let mount = g_stat(parent, &mut pst) == 0 && (pst.st_dev != st.st_dev || pst.st_ino == st.st_ino);
        glib::g_free(parent.cast());
        mount
    }
    #[cfg(windows)]
    {
        let _ = st;
        false
    }
}

/// Bytes used on the filesystem of path, 0 if unknown
unsafe fn filesystem_used(path: *const c_char) -> u64 {
    const USED: &std::ffi::CStr = c"filesystem::used";
    let file = g_file_new_for_path(path);
    let info = g_file_query_filesystem_info(file, USED.as_ptr(), null_mut(), null_mut());
    let mut used = 0;
    if !info.is_null() && g_file_info_has_attribute(info, USED.as_ptr()) != 0 {
        used = g_file_info_get_attribute_uint64(info, USED.as_ptr());
    }
    if !info.is_null() {
        glib::g_object_unref(info);
    }
    glib::g_object_unref(file);
    used
}

/// # Safety
/// `s` is NULL or a scan; `path` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn disk_scan_exclude(s: *mut DiskScan, path: *const c_char) {
    let (Some(s), Some(path)) = (s.as_ref(), cstr(path)) else { return };
    if path.is_empty() {
        return;
    }
    (*s.work.get()).excluded.insert(trimmed_path(path));
}

/// # Safety
/// `s` is NULL or a scan; `path` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn disk_scan_is_excluded(s: *const DiskScan, path: *const c_char) -> Gboolean {
    let (Some(s), Some(path)) = (s.as_ref(), cstr(path)) else { return 0 };
    let w = &*s.work.get();
    (!w.excluded.is_empty() && w.excluded.contains(&trimmed_path(path))) as Gboolean
}

/// # Safety
/// `s` is NULL or a scan
#[no_mangle]
pub unsafe extern "C" fn disk_scan_set_filter(s: *mut DiskScan, filter: DiskScanFilter, data: *mut c_void) {
    let Some(s) = s.as_ref() else { return };
    let w = &mut *s.work.get();
    w.filter = filter;
    w.filter_data = data;
}

/// A remote machine's tree, listed there by find (disk_remote.h); NULL when
/// it could not run
unsafe fn list_remote(s: &DiskScan, w: &mut Work) -> *mut DiskRemoteListing {
    let cmd = disk_remote::disk_remote_command(w.one_filesystem as Gboolean);
    let proc = vfs_spawn(w.root_path, cmd, null_mut());
    glib::g_free(cmd.cast());
    if proc.is_null() {
        return null_mut();
    }
    g_output_stream_close(ssh_process_get_stdin(proc), null_mut(), null_mut());
    let input = g_data_input_stream_new(ssh_process_get_stdout(proc));
    let l = disk_remote::disk_remote_listing_new();
    let mut n: u64 = 0;
    let mut len: usize = 0;
    while !is_cancelled(w.cancel) {
        let rec = g_data_input_stream_read_upto(input, c"".as_ptr(), 1, &mut len, w.cancel, null_mut());
        if rec.is_null() {
            break;
        }
        g_data_input_stream_read_byte(input, null_mut(), null_mut()); // the NUL
        let mut rel: *const c_char = null();
        if disk_remote::disk_remote_listing_add(l, rec, &mut rel) != 0 && {
            n += 1;
            n & 1023 == 0
        } {
            // Where find is: the progress while it lists
            let mut p = lock(&s.progress);
            glib::g_free(p.current.cast());
            p.current = g_build_filename(w.root_path, rel, null::<c_char>());
        }
        glib::g_free(rec.cast());
    }
    glib::g_object_unref(input);
    if is_cancelled(w.cancel) {
        ssh_process_force_exit(proc);
        w.cancelled = true;
    }
    ssh_process_wait(proc);
    ssh_process_free(proc);
    l
}

/// # Safety
/// `s` is NULL or a scan; `cancel` NULL or a GCancellable
#[no_mangle]
pub unsafe extern "C" fn disk_scan_run(s: *mut DiskScan, cancel: *mut c_void) {
    let Some(s) = s.as_ref() else { return };
    let w = &mut *s.work.get();
    w.cancel = cancel;
    w.stats.now = g_get_real_time() / 1_000_000;
    let mut st: GStatBuf = std::mem::zeroed();
    let found;
    let mut code = 0;
    if vfs_is_remote(w.root_path) != 0 {
        // the whole tree listed there first
        w.listing = list_remote(s, w);
        let root = disk_remote::disk_remote_listing_root(w.listing);
        found = !root.is_null();
        if found {
            st = *root;
        }
        code = libc::ENOENT;
    } else {
        // The root itself is followed when it is a link: it is what was asked
        found = g_stat(w.root_path, &mut st) == 0;
        if !found {
            code = errno();
        }
    }
    if !found || file_type(&st) != IFDIR {
        (*w.tree).unreadable = 1;
        let message = strerror(if found { libc::ENOTDIR } else { code });
        let root = w.root.clone();
        add_error(w, &root, &message);
    } else {
        w.root_dev = st.st_dev as u64;
        (*w.tree).disk = disk_bytes(&st);
        w.stats.disk = (*w.tree).disk;
        if w.listing.is_null() && is_mount_point(w.root_path, &st) {
            let used = filesystem_used(w.root_path);
            lock(&s.progress).fs_used = used;
        }
        let filtered = w.filter.is_some();
        scan_dir(s, w, w.tree, 0, filtered);
    }
    w.inodes.clear();
    w.cancel = null_mut(); // a remote listing stays: disk_scan_lstat()
    let mut p = lock(&s.progress);
    glib::g_free(p.current.cast());
    p.current = null_mut();
    p.done = 1;
}

/// # Safety
/// `s` is NULL or a scan; `path` NULL or a C string; `st` writable
#[no_mangle]
pub unsafe extern "C" fn disk_scan_lstat(s: *const DiskScan, path: *const c_char, st: *mut GStatBuf) -> Gboolean {
    let (Some(s), Some(p)) = (s.as_ref(), cstr(path)) else { return 0 };
    let w = &*s.work.get();
    if w.listing.is_null() {
        return (g_lstat(path, st) == 0) as Gboolean;
    }
    let n = w.root.len();
    if !p.starts_with(&w.root) || (p.len() > n && !is_sep(p[n])) {
        return 0;
    }
    let mut i = n;
    while i < p.len() && is_sep(p[i]) {
        i += 1;
    }
    let rel = &p[i..];
    if rel.is_empty() {
        let root = disk_remote::disk_remote_listing_root(w.listing);
        if !root.is_null() {
            *st = *root;
        }
        return (!root.is_null()) as Gboolean;
    }
    let slash = rel.iter().rposition(|&c| c == SEP);
    let (dir, name) = match slash {
        Some(k) => (&rel[..k], &rel[k + 1..]),
        None => (&b""[..], rel),
    };
    let dir = glib::cstring(dir);
    let entries = disk_remote::disk_remote_listing_dir(w.listing, dir.as_ptr());
    let name = glib::cstring(name);
    let found = if entries.is_null() { null_mut() } else { glib::g_hash_table_lookup(entries, name.as_ptr().cast()) };
    if !found.is_null() {
        *st = *found.cast::<GStatBuf>();
    }
    (!found.is_null()) as Gboolean
}

/// # Safety
/// `s` is NULL or a scan; `out` writable
#[no_mangle]
pub unsafe extern "C" fn disk_scan_snapshot(s: *mut DiskScan, out: *mut DiskScanSnapshot) {
    std::ptr::write_bytes(out, 0, 1);
    let Some(s) = s.as_ref() else { return };
    let p = lock(&s.progress);
    *out = *p;
    (*out).current = glib::g_strdup(p.current);
    let top = glib::ptr_array_items::<DiskNode>(p.top);
    (*out).top = g_ptr_array_new_full(top.len() as c_uint, Some(node_free));
    for &n in top {
        glib::g_ptr_array_add((*out).top, node_copy_flat(n).cast());
    }
}

/// # Safety
/// `snap` is NULL or a snapshot
#[no_mangle]
pub unsafe extern "C" fn disk_scan_snapshot_clear(snap: *mut DiskScanSnapshot) {
    let Some(snap) = snap.as_mut() else { return };
    glib::g_free(snap.current.cast());
    snap.current = null_mut();
    if !snap.top.is_null() {
        glib::g_ptr_array_unref(snap.top);
        snap.top = null_mut();
    }
}

/// # Safety
/// `s` is NULL or a scan
#[no_mangle]
pub unsafe extern "C" fn disk_scan_root_path(s: *const DiskScan) -> *const c_char {
    s.as_ref().map_or(null(), |s| (*s.work.get()).root_path)
}

/// # Safety
/// `s` is NULL or a scan
#[no_mangle]
pub unsafe extern "C" fn disk_scan_root(s: *mut DiskScan) -> *mut DiskNode {
    s.as_ref().map_or(null_mut(), |s| (*s.work.get()).tree)
}

/// # Safety
/// `s` is NULL or a scan
#[no_mangle]
pub unsafe extern "C" fn disk_scan_stats(s: *const DiskScan) -> *const DiskStats {
    s.as_ref().map_or(null(), |s| &(*s.work.get()).stats as *const DiskStats)
}

/// # Safety
/// `s` is NULL or a scan
#[no_mangle]
pub unsafe extern "C" fn disk_scan_cancelled(s: *const DiskScan) -> Gboolean {
    s.as_ref().is_some_and(|s| (*s.work.get()).cancelled) as Gboolean
}
