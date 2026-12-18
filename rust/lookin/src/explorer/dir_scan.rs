//! Directory listings for the explorer tree, read off the UI thread (see
//! explorer/dir_scan.rs)

use crate::core::vfs::VfsEntry;
use crate::glib::{self, cstr, GArray, GHashTable, GPtrArray, Gboolean};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::file_types::file_extension;
use crate::core::vfs::{vfs_is_remote, vfs_list};

/// Sort orders of the explorer (AppData sort_mode)
pub const SORT_NAME: c_int = 0;
pub const SORT_DATE: c_int = 1;
pub const SORT_SIZE: c_int = 2;
pub const SORT_EXT: c_int = 3;
pub const SORT_COUNT: c_int = 4;

/// DIR_SCAN_SELF
const SELF: &CStr = c".";

/// DirScanEntry
#[repr(C)]
pub struct DirScanEntry {
    pub name: *mut c_char,
    pub is_dir: Gboolean,
    pub mtime: i64,
    pub size: i64, // 0 for folders
    // Sort keys made once per entry by dir_scan_read() (NULL: computed by
    // each comparison)
    pub name_key: *mut c_char,
    pub ext_key: *mut c_char,
}

/// DirScanNode
#[repr(C)]
pub struct DirScanNode {
    pub dirname: *mut c_char,
    pub unreadable: Gboolean,
    pub entries: *mut GArray,     // DirScanEntry, sorted
    pub children: *mut GPtrArray, // DirScanNode* per entry, NULL when not expanded
}

type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type TaskThreadFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);

extern "C" {
    // vfs.rs, called by name (a test can replace them with -Wl,--wrap)
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_utf8_collate_key(s: *const c_char, len: isize) -> *mut c_char;
    fn g_utf8_collate(a: *const c_char, b: *const c_char) -> c_int;
    fn g_array_insert_vals(array: *mut GArray, index: c_uint, data: *const c_void, len: c_uint) -> *mut GArray;
    fn g_ptr_array_new() -> *mut GPtrArray;
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut c_void);
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_hash_table_add(table: *mut GHashTable, key: *mut c_void) -> Gboolean;
    fn g_hash_table_get_keys_as_ptr_array(table: *mut GHashTable) -> *mut GPtrArray;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_io_error_quark() -> u32;
    fn g_error_free(error: *mut c_void);
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
    fn g_task_new(source: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void) -> *mut c_void;
    fn g_task_set_task_data(task: *mut c_void, data: *mut c_void, destroy: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_task_run_in_thread(task: *mut c_void, func: TaskThreadFunc);
    fn g_task_return_pointer(task: *mut c_void, result: *mut c_void, destroy: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_task_propagate_pointer(task: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

use gtk4::gio::ffi::G_IO_ERROR_CANCELLED;
const G_LOG_LEVEL_DEBUG: c_int = gtk4::glib::ffi::G_LOG_LEVEL_DEBUG as c_int;

fn cancelled(cancellable: *mut c_void) -> bool {
    // SAFETY: NULL or a GCancellable
    unsafe { g_cancellable_is_cancelled(cancellable) != 0 }
}

/// Extension sort key: the extension, casefolded
unsafe fn ext_key_of(name: *const c_char) -> *mut c_char {
    let ext = glib::cstring(file_extension(cstr(name).unwrap_or_default()));
    glib::g_utf8_casefold(ext.as_ptr(), -1)
}

unsafe fn strcmp(a: *const c_char, b: *const c_char) -> c_int {
    libc::strcmp(a, b)
}

unsafe fn compare_ext(a: &DirScanEntry, b: &DirScanEntry) -> c_int {
    if !a.ext_key.is_null() && !b.ext_key.is_null() {
        return strcmp(a.ext_key, b.ext_key);
    }
    let xa = ext_key_of(a.name);
    let xb = ext_key_of(b.name);
    let res = match (xa.is_null(), xb.is_null()) {
        (false, false) => strcmp(xa, xb),
        (true, true) => 0,
        (true, false) => -1,
        (false, true) => 1,
    };
    glib::g_free(xa.cast());
    glib::g_free(xb.cast());
    res
}

unsafe fn compare_name(a: &DirScanEntry, b: &DirScanEntry) -> c_int {
    if !a.name_key.is_null() && !b.name_key.is_null() {
        return strcmp(a.name_key, b.name_key);
    }
    g_utf8_collate(a.name, b.name)
}

unsafe fn compare(a: &DirScanEntry, b: &DirScanEntry, sort: c_int) -> c_int {
    if a.is_dir != b.is_dir {
        return if a.is_dir != 0 { -1 } else { 1 };
    }
    let res = match sort {
        SORT_DATE => (b.mtime.cmp(&a.mtime)) as c_int,
        SORT_SIZE => (b.size.cmp(&a.size)) as c_int,
        SORT_EXT => compare_ext(a, b),
        _ => 0,
    };
    if res != 0 {
        res
    } else {
        compare_name(a, b)
    }
}

/// # Safety
/// `a` and `b` point to entries
pub unsafe extern "C" fn dir_scan_compare(a: *const DirScanEntry, b: *const DirScanEntry, sort: c_int) -> c_int {
    compare(&*a, &*b, sort)
}

/// # Safety
/// `node` is NULL or a node of dir_scan_read()
pub unsafe extern "C" fn dir_scan_node_free(node: *mut DirScanNode) {
    if node.is_null() {
        return;
    }
    let n = &*node;
    glib::g_free(n.dirname.cast());
    if !n.entries.is_null() {
        for e in glib::array_items::<DirScanEntry>(n.entries) {
            glib::g_free(e.name.cast());
            glib::g_free(e.name_key.cast());
            glib::g_free(e.ext_key.cast());
        }
        glib::g_array_unref(n.entries);
    }
    if !n.children.is_null() {
        for &c in glib::ptr_array_items::<DirScanNode>(n.children) {
            dir_scan_node_free(c);
        }
        glib::g_ptr_array_unref(n.children);
    }
    glib::g_free(node.cast());
}

unsafe fn append(entries: *mut GArray, e: DirScanEntry) {
    glib::g_array_append_vals(entries, (&e as *const DirScanEntry).cast(), 1);
}

/// g_build_filename(dir, name)
unsafe fn build(dir: *const c_char, name: *const c_char) -> *mut c_char {
    g_build_filename(dir, name, null::<c_char>())
}

/// st_mtime of g_stat(): whole seconds since the epoch
#[cfg(unix)]
fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::mtime(meta)
}

/// st_mtime of g_stat(): whole seconds since the epoch
#[cfg(not(unix))]
fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_secs() as i64,
        Ok(Err(e)) => -(e.duration().as_secs_f64().ceil() as i64),
        Err(_) => 0,
    }
}

/// g_stat() of path (follows links)
unsafe fn stat(path: *const c_char) -> Option<std::fs::Metadata> {
    std::fs::metadata(glib::path_from_bytes(cstr(path)?)).ok()
}

/// The entries of node->dirname read from the disk (or the mount); false
/// when cancelled
unsafe fn read_local(node: &mut DirScanNode, show_hidden: bool, cancellable: *mut c_void) -> bool {
    let dir = g_dir_open(node.dirname, 0, null_mut());
    if dir.is_null() {
        node.unreadable = 1;
        return true;
    }
    loop {
        let name = g_dir_read_name(dir);
        if name.is_null() {
            break;
        }
        if cancelled(cancellable) {
            g_dir_close(dir);
            return false;
        }
        if !show_hidden && *name == b'.' as c_char {
            continue;
        }
        let full = build(node.dirname, name);
        let meta = stat(full);
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let e = DirScanEntry {
            name: glib::g_strdup(name),
            is_dir: is_dir as Gboolean,
            mtime: meta.as_ref().map_or(0, mtime_seconds),
            size: match &meta {
                Some(m) if !is_dir => m.len() as i64,
                _ => 0,
            },
            name_key: null_mut(),
            ext_key: null_mut(),
        };
        glib::g_free(full.cast());
        append(node.entries, e);
    }
    g_dir_close(dir);
    true
}

/// The entries of a remote folder over SFTP (vfs.rs); unreadable when the
/// SFTP session cannot serve them (not open, lost). Always true.
unsafe fn read_remote(node: &mut DirScanNode, show_hidden: bool, cancellable: *mut c_void) -> bool {
    let mut error: *mut c_void = null_mut();
    let list = vfs_list(node.dirname, cancellable, &mut error);
    if list.is_null() {
        if g_error_matches(error, g_io_error_quark(), G_IO_ERROR_CANCELLED) == 0 {
            let message = (*error.cast::<glib::GErrorHead>()).message;
            g_log(null(), G_LOG_LEVEL_DEBUG, c"SFTP listing of %s: %s".as_ptr(), node.dirname, message);
        }
        node.unreadable = 1; // never the empty local folder it is seen at
        g_error_free(error);
        return true;
    }
    for &v in glib::ptr_array_items::<VfsEntry>(list) {
        let v = &*v;
        if !show_hidden && *v.name == b'.' as c_char {
            continue;
        }
        append(
            node.entries,
            DirScanEntry {
                name: glib::g_strdup(v.name),
                is_dir: v.is_dir,
                mtime: v.mtime,
                size: if v.is_dir != 0 { 0 } else { v.size },
                name_key: null_mut(),
                ext_key: null_mut(),
            },
        );
    }
    glib::g_ptr_array_unref(list);
    true
}

/// # Safety
/// `dirname` is a C string; `expanded` NULL or a set of C strings;
/// `cancellable` NULL or a GCancellable
pub unsafe extern "C" fn dir_scan_read(dirname: *const c_char, show_hidden: Gboolean, sort: c_int, expanded: *mut GHashTable, cancellable: *mut c_void) -> *mut DirScanNode {
    let node = glib::g_malloc0(std::mem::size_of::<DirScanNode>()).cast::<DirScanNode>();
    let n = &mut *node;
    // Canonical once here: an entry's path is then dirname/name as it is
    n.dirname = glib::g_canonicalize_filename(dirname, null());
    let dirname = n.dirname;
    n.entries = glib::g_array_new(0, 0, std::mem::size_of::<DirScanEntry>() as u32);
    n.children = g_ptr_array_new();
    let show_hidden = show_hidden != 0;
    let mut read = false;
    if vfs_is_remote(crate::glib::cstr(dirname).unwrap_or_default()) {
        read = read_remote(n, show_hidden, cancellable);
    }
    if !read && n.unreadable == 0 && !read_local(n, show_hidden, cancellable) {
        return node; // cancelled: partial
    }
    if n.unreadable != 0 {
        glib::g_array_unref(n.entries);
        n.entries = null_mut();
        glib::g_ptr_array_unref(n.children);
        n.children = null_mut();
        return node;
    }

    // Keys made once: a comparison is then a strcmp (no collation per call)
    let a = &*n.entries;
    let entries = std::slice::from_raw_parts_mut(a.data.cast::<DirScanEntry>(), a.len as usize);
    for e in entries.iter_mut() {
        e.name_key = g_utf8_collate_key(e.name, -1);
        if sort == SORT_EXT {
            e.ext_key = ext_key_of(e.name);
        }
    }
    // stable, as g_array_sort_with_data()
    entries.sort_by(|a, b| compare(a, b, sort).cmp(&0));

    for e in entries.iter() {
        let mut child = null_mut();
        if e.is_dir != 0 && !expanded.is_null() {
            let full = build(dirname, e.name);
            if g_hash_table_contains(expanded, full.cast()) != 0 {
                child = dir_scan_read(full, show_hidden as Gboolean, sort, expanded, cancellable);
            }
            glib::g_free(full.cast());
        }
        glib::g_ptr_array_add(n.children, child.cast());
    }
    node
}

/// # Safety
/// `name` is NULL or a C string
pub unsafe extern "C" fn dir_scan_is_self(name: *const c_char) -> Gboolean {
    (cstr(name) == Some(SELF.to_bytes())) as Gboolean
}

/// # Safety
/// `node` is NULL or a node of dir_scan_read()
pub unsafe extern "C" fn dir_scan_add_self(node: *mut DirScanNode) {
    if node.is_null() {
        return;
    }
    let n = &mut *node;
    if n.unreadable != 0 || n.entries.is_null() {
        return;
    }
    if let Some(first) = glib::array_items::<DirScanEntry>(n.entries).first() {
        if dir_scan_is_self(first.name) != 0 {
            return;
        }
    }
    let e = DirScanEntry {
        name: glib::g_strdup(SELF.as_ptr()),
        is_dir: 1,
        mtime: stat(n.dirname).as_ref().map_or(0, mtime_seconds),
        size: 0,
        name_key: g_utf8_collate_key(SELF.as_ptr(), -1),
        ext_key: null_mut(),
    };
    g_array_insert_vals(n.entries, 0, (&e as *const DirScanEntry).cast(), 1);
    g_ptr_array_insert(n.children, 0, null_mut());
}

/// ReadJob
struct ReadJob {
    dirname: *mut c_char,
    show_hidden: Gboolean,
    sort: c_int,
    expanded: *mut GHashTable,
}

unsafe extern "C" fn read_job_free(data: *mut c_void) {
    let job = Box::from_raw(data.cast::<ReadJob>());
    glib::g_free(job.dirname.cast());
    if !job.expanded.is_null() {
        glib::g_hash_table_destroy(job.expanded);
    }
}

unsafe extern "C" fn node_free(data: *mut c_void) {
    dir_scan_node_free(data.cast());
}

unsafe extern "C" fn read_thread(task: *mut c_void, _source: *mut c_void, data: *mut c_void, cancellable: *mut c_void) {
    let job = &*data.cast::<ReadJob>();
    let node = dir_scan_read(job.dirname, job.show_hidden, job.sort, job.expanded, cancellable);
    g_task_return_pointer(task, node.cast(), Some(node_free));
}

/// # Safety
/// `dirname` is a C string; `expanded` NULL or a set of C strings
pub unsafe extern "C" fn dir_scan_read_async(dirname: *const c_char, show_hidden: Gboolean, sort: c_int, expanded: *mut GHashTable, callback: AsyncReady, user_data: *mut c_void) {
    let mut job = Box::new(ReadJob { dirname: glib::g_strdup(dirname), show_hidden, sort, expanded: null_mut() });
    if !expanded.is_null() {
        job.expanded = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), None);
        let keys = g_hash_table_get_keys_as_ptr_array(expanded);
        for &k in glib::ptr_array_items::<c_char>(keys) {
            g_hash_table_add(job.expanded, glib::g_strdup(k).cast());
        }
        glib::g_ptr_array_unref(keys);
    }
    let task = g_task_new(null_mut(), null_mut(), callback, user_data);
    g_task_set_task_data(task, Box::into_raw(job).cast(), Some(read_job_free));
    g_task_run_in_thread(task, read_thread);
    g_object_unref(task);
}

/// # Safety
/// `result` is the GTask of dir_scan_read_async()
pub unsafe extern "C" fn dir_scan_read_finish(result: *mut c_void) -> *mut DirScanNode {
    g_task_propagate_pointer(result, null_mut()).cast()
}

/// # Safety
/// `base` is a C string; `out` a set of C strings (g_free keys);
/// `cancellable` NULL or a GCancellable
pub unsafe extern "C" fn dir_scan_collect_expand_all(base: *const c_char, show_hidden: Gboolean, max_rows: c_uint, out: *mut GHashTable, cancellable: *mut c_void) {
    let mut queue: VecDeque<*mut c_char> = VecDeque::new();
    queue.push_back(glib::g_strdup(base));
    let mut rows: c_uint = 0;
    while let Some(dirname) = queue.pop_front() {
        let go = rows < max_rows && !cancelled(cancellable);
        let is_remote = vfs_is_remote(crate::glib::cstr(dirname).unwrap_or_default());
        let remote = if go && is_remote { vfs_list(dirname, cancellable, null_mut()) } else { null_mut() };
        let dir = if go && !is_remote { g_dir_open(dirname, 0, null_mut()) } else { null_mut() };
        if !remote.is_null() {
            if rows > 0 {
                g_hash_table_add(out, glib::g_strdup(dirname).cast());
            }
            for &v in glib::ptr_array_items::<VfsEntry>(remote) {
                let v = &*v;
                if show_hidden == 0 && *v.name == b'.' as c_char {
                    continue;
                }
                rows = rows.wrapping_add(1);
                if v.is_dir != 0 && v.is_link == 0 {
                    queue.push_back(build(dirname, v.name));
                }
            }
            glib::g_ptr_array_unref(remote);
        } else if !dir.is_null() {
            if rows > 0 {
                g_hash_table_add(out, glib::g_strdup(dirname).cast()); // not the base folder
            }
            loop {
                let name = g_dir_read_name(dir);
                if name.is_null() {
                    break;
                }
                if show_hidden == 0 && *name == b'.' as c_char {
                    continue;
                }
                rows = rows.wrapping_add(1);
                let full = build(dirname, name);
                // g_lstat(): a link to a folder stays closed
                let is_dir = cstr(full).and_then(|p| std::fs::symlink_metadata(glib::path_from_bytes(p)).ok()).is_some_and(|m| m.is_dir());
                if is_dir {
                    queue.push_back(full);
                } else {
                    glib::g_free(full.cast());
                }
            }
            g_dir_close(dir);
        }
        glib::g_free(dirname.cast());
    }
}
