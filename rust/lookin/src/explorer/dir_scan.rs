//! Directory listings for the explorer tree, read off the UI thread (see
//! explorer/dir_scan.rs)

use crate::core::file_types::ext_of;
use crate::core::vfs::{vfs_is_remote, vfs_list, VfsEntry};
use crate::glib::{self, cstr};
use gtk4::gio;
use gtk4::gio::prelude::CancellableExt;
use std::collections::{HashSet, VecDeque};
use std::ffi::{c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

/// Sort orders of the explorer (AppData sort_mode)
pub const SORT_NAME: c_int = 0;
pub const SORT_DATE: c_int = 1;
pub const SORT_SIZE: c_int = 2;
pub const SORT_EXT: c_int = 3;
pub const SORT_COUNT: c_int = 4;

/// DIR_SCAN_SELF
const SELF: &CStr = c".";

/// The paths of the expanded folders (canonical)
pub type PathSet = HashSet<Vec<u8>>;

/// An entry of a listing
#[derive(Clone, Debug)]
pub struct DirScanEntry {
    pub name: CString,
    pub is_dir: bool,
    pub mtime: i64,
    pub size: i64, // 0 for folders
    // Sort keys made once per entry by dir_scan_read() (None: computed by
    // each comparison)
    pub name_key: Option<Vec<u8>>,
    pub ext_key: Option<Vec<u8>>,
}

impl DirScanEntry {
    pub fn new(name: &[u8], is_dir: bool, mtime: i64, size: i64) -> DirScanEntry {
        DirScanEntry { name: glib::cstring(name), is_dir, mtime, size, name_key: None, ext_key: None }
    }
}

/// A listing: its entries sorted, with the levels of its expanded folders
#[derive(Debug)]
pub struct DirScanNode {
    pub dirname: CString,
    /// the folder cannot be read: no entries
    pub unreadable: bool,
    pub entries: Vec<DirScanEntry>,
    /// the level of each entry, None when not expanded (fewer than the
    /// entries when the read was cancelled)
    pub children: Vec<Option<DirScanNode>>,
}

impl DirScanNode {
    /// The expanded level of entry i, None when not expanded
    pub fn child(&self, i: usize) -> Option<&DirScanNode> {
        self.children.get(i).and_then(Option::as_ref)
    }
}

fn cancelled(cancellable: Option<&gio::Cancellable>) -> bool {
    cancellable.is_some_and(|c| c.is_cancelled())
}

/// Extension sort key: the extension, casefolded
fn ext_key_of(name: &[u8]) -> Vec<u8> {
    glib::casefold(ext_of(name))
}

fn sign(o: std::cmp::Ordering) -> c_int {
    o as c_int
}

fn compare_ext(a: &DirScanEntry, b: &DirScanEntry) -> c_int {
    match (&a.ext_key, &b.ext_key) {
        (Some(x), Some(y)) => sign(x.cmp(y)),
        _ => sign(ext_key_of(a.name.to_bytes()).cmp(&ext_key_of(b.name.to_bytes()))),
    }
}

fn compare_name(a: &DirScanEntry, b: &DirScanEntry) -> c_int {
    match (&a.name_key, &b.name_key) {
        (Some(x), Some(y)) => sign(x.cmp(y)),
        _ => glib::utf8_collate(a.name.to_bytes(), b.name.to_bytes()),
    }
}

/// The order of two entries in a listing sorted by sort (SORT_*): folders
/// first, then by the sort, then by name; < 0 when a comes first
pub fn dir_scan_compare(a: &DirScanEntry, b: &DirScanEntry, sort: c_int) -> c_int {
    if a.is_dir != b.is_dir {
        return if a.is_dir { -1 } else { 1 };
    }
    let res = match sort {
        SORT_DATE => sign(b.mtime.cmp(&a.mtime)),
        SORT_SIZE => sign(b.size.cmp(&a.size)),
        SORT_EXT => compare_ext(a, b),
        _ => 0,
    };
    if res != 0 {
        res
    } else {
        compare_name(a, b)
    }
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
fn stat(path: &[u8]) -> Option<std::fs::Metadata> {
    std::fs::metadata(glib::path_from_bytes(path)).ok()
}

/// The names in folder dir (as g_dir_read_name(): no "." nor ".."), None
/// when it cannot be opened
fn dir_names(dir: &[u8]) -> Option<impl Iterator<Item = Vec<u8>>> {
    let entries = std::fs::read_dir(glib::path_from_bytes(dir)).ok()?;
    Some(entries.map_while(Result::ok).map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned()))
}

/// An entry of a remote listing (vfs.rs)
struct RemoteEntry {
    name: Vec<u8>,
    is_dir: bool,
    is_link: bool,
    mtime: i64,
    size: i64,
}

/// vfs_is_remote()
fn is_remote(path: &CStr) -> bool {
    vfs_is_remote(path.to_bytes())
}

/// vfs_list() of a remote folder: its entries, or the error
fn remote_list(path: &CStr, cancellable: Option<&gio::Cancellable>) -> Result<Vec<RemoteEntry>, Option<gtk4::glib::Error>> {
    use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
    let mut error: *mut c_void = null_mut();
    let cancel: *mut gio::ffi::GCancellable = cancellable.to_glib_none().0;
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
                RemoteEntry { name: cstr(v.name).unwrap_or_default().to_vec(), is_dir: v.is_dir != 0, is_link: v.is_link != 0, mtime: v.mtime, size: v.size }
            })
            .collect();
        glib::g_ptr_array_unref(list);
        Ok(out)
    }
}

/// The entries of node.dirname read from the disk (or the mount); false
/// when cancelled
fn read_local(node: &mut DirScanNode, show_hidden: bool, cancellable: Option<&gio::Cancellable>) -> bool {
    let Some(names) = dir_names(node.dirname.to_bytes()) else {
        node.unreadable = true;
        return true;
    };
    for name in names {
        if cancelled(cancellable) {
            return false;
        }
        if !show_hidden && name.first() == Some(&b'.') {
            continue;
        }
        let meta = stat(&glib::build_filename(node.dirname.to_bytes(), &name));
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size = match &meta {
            Some(m) if !is_dir => m.len() as i64,
            _ => 0,
        };
        node.entries.push(DirScanEntry::new(&name, is_dir, meta.as_ref().map_or(0, mtime_seconds), size));
    }
    true
}

/// The entries of a remote folder over SFTP (vfs.rs); unreadable when the
/// SFTP session cannot serve them (not open, lost). Always true.
fn read_remote(node: &mut DirScanNode, show_hidden: bool, cancellable: Option<&gio::Cancellable>) -> bool {
    match remote_list(&node.dirname, cancellable) {
        Ok(list) => {
            for v in list {
                if !show_hidden && v.name.first() == Some(&b'.') {
                    continue;
                }
                node.entries.push(DirScanEntry::new(&v.name, v.is_dir, v.mtime, if v.is_dir { 0 } else { v.size }));
            }
        }
        Err(error) => {
            if let Some(e) = error.filter(|e| !e.matches(gio::IOErrorEnum::Cancelled)) {
                gtk4::glib::g_log!(gtk4::glib::LogLevel::Debug, "SFTP listing of {}: {}", node.dirname.to_string_lossy(), e.message());
            }
            node.unreadable = true; // never the empty local folder it is seen at
        }
    }
    true
}

/// The listing of dirname (made canonical), sorted by sort (SORT_*), with
/// the levels of the folders in expanded read too; partial when cancelled
pub fn dir_scan_read(dirname: &[u8], show_hidden: bool, sort: c_int, expanded: Option<&PathSet>, cancellable: Option<&gio::Cancellable>) -> DirScanNode {
    // Canonical once here: an entry's path is then dirname/name as it is
    let dirname = glib::cstring(&glib::canonicalize_filename(dirname, None));
    let mut n = DirScanNode { dirname, unreadable: false, entries: Vec::new(), children: Vec::new() };
    let mut read = false;
    if is_remote(&n.dirname) {
        read = read_remote(&mut n, show_hidden, cancellable);
    }
    if !read && !n.unreadable && !read_local(&mut n, show_hidden, cancellable) {
        return n; // cancelled: partial
    }
    if n.unreadable {
        n.entries = Vec::new();
        return n;
    }

    // Keys made once: a comparison is then a strcmp (no collation per call)
    for e in &mut n.entries {
        e.name_key = Some(glib::utf8_collate_key(e.name.to_bytes()));
        if sort == SORT_EXT {
            e.ext_key = Some(ext_key_of(e.name.to_bytes()));
        }
    }
    // stable, as g_array_sort_with_data()
    n.entries.sort_by(|a, b| dir_scan_compare(a, b, sort).cmp(&0));

    let dirname = n.dirname.to_bytes();
    let children = n
        .entries
        .iter()
        .map(|e| {
            let set = expanded.filter(|_| e.is_dir)?;
            let full = glib::build_filename(dirname, e.name.to_bytes());
            set.contains(&full).then(|| dir_scan_read(&full, show_hidden, sort, expanded, cancellable))
        })
        .collect();
    n.children = children;
    n
}

/// name is the "." entry (the folder itself)
pub fn dir_scan_is_self(name: &[u8]) -> bool {
    name == SELF.to_bytes()
}

/// A "." entry first in node (once), for the folder itself
pub fn dir_scan_add_self(node: &mut DirScanNode) {
    if node.unreadable || node.entries.first().is_some_and(|e| dir_scan_is_self(e.name.to_bytes())) {
        return;
    }
    let mtime = stat(node.dirname.to_bytes()).as_ref().map_or(0, mtime_seconds);
    let mut e = DirScanEntry::new(SELF.to_bytes(), true, mtime, 0);
    e.name_key = Some(glib::utf8_collate_key(SELF.to_bytes()));
    node.entries.insert(0, e);
    node.children.insert(0, None);
}

/// What dir_scan_read_async() calls back with: the listing (None if the
/// worker failed)
pub type DirScanReady = Box<dyn FnOnce(Option<DirScanNode>)>;

/// dir_scan_read() on a worker thread; ready called in the thread-default
/// main context with the listing
pub fn dir_scan_read_async(dirname: &[u8], show_hidden: bool, sort: c_int, expanded: Option<PathSet>, ready: DirScanReady) {
    let dirname = dirname.to_vec();
    let worker = gio::spawn_blocking(move || dir_scan_read(&dirname, show_hidden, sort, expanded.as_ref(), None));
    gtk4::glib::MainContext::ref_thread_default().spawn_local(async move {
        ready(worker.await.ok());
    });
}

/// Every folder under base (not base itself) added to out, breadth first,
/// until max_rows entries were seen; a link to a folder stays closed
pub fn dir_scan_collect_expand_all(base: &[u8], show_hidden: bool, max_rows: c_uint, out: &mut PathSet, cancellable: Option<&gio::Cancellable>) {
    let mut queue: VecDeque<Vec<u8>> = VecDeque::new();
    queue.push_back(base.to_vec());
    let mut rows: c_uint = 0;
    while let Some(dirname) = queue.pop_front() {
        if rows >= max_rows || cancelled(cancellable) {
            continue;
        }
        let c = glib::cstring(&dirname);
        if is_remote(&c) {
            let Ok(remote) = remote_list(&c, cancellable) else {
                continue;
            };
            if rows > 0 {
                out.insert(dirname.clone());
            }
            for v in remote {
                if !show_hidden && v.name.first() == Some(&b'.') {
                    continue;
                }
                rows = rows.wrapping_add(1);
                if v.is_dir && !v.is_link {
                    queue.push_back(glib::build_filename(&dirname, &v.name));
                }
            }
        } else if let Some(names) = dir_names(&dirname) {
            if rows > 0 {
                out.insert(dirname.clone()); // not the base folder
            }
            for name in names {
                if !show_hidden && name.first() == Some(&b'.') {
                    continue;
                }
                rows = rows.wrapping_add(1);
                let full = glib::build_filename(&dirname, &name);
                // g_lstat(): a link to a folder stays closed
                if std::fs::symlink_metadata(glib::path_from_bytes(&full)).is_ok_and(|m| m.is_dir()) {
                    queue.push_back(full);
                }
            }
        }
    }
}
