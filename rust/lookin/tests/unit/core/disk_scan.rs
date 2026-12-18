//! disk_scan: sizes rolled up, the largest files, links, unreadable
//! folders, exclusions, filters, removals. (The /disk_stats cases of the
//! old test are the suite core/disk_stats.rs.)

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use lookin::core::disk_scan::*;
use lookin::glib::{GArray, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "disk_scan",
    display: false,
    cases: &[
        ("sizes", sizes),
        ("entries", entries),
        ("snapshot", snapshot),
        ("other_files", other_files),
        ("missing_root", missing_root),
        ("cancelled", cancelled),
        ("root_path", root_path),
        ("exclude", exclude),
        ("filter", filter),
        ("remove", remove),
        ("links", links),
        ("unreadable", unreadable),
    ],
    ..Suite::BASE
};

// Constants of src/core/disk_scan.h
const DISK_SCAN_DIR_FILES: u64 = 20;
const DISK_AGE_DAY: usize = 0;
const DISK_SIZE_EMPTY: usize = 0;
const DISK_SIZE_TINY: usize = 1;
const DISK_SIZE_1K: usize = 2;
use lookin::core::disk_scan::DISK_SIZE_COUNT;
const DISK_FILTER_KEEP: c_int = 0;
const DISK_FILTER_SKIP: c_int = 1;
const DISK_FILTER_ALL: c_int = 2;

/// DiskExtension of src/core/disk_stats.h (crate-private in Rust)
#[repr(C)]
struct DiskExtension {
    ext: *const c_char,
    tally: DiskTally,
}

pub fn put(dir: &Path, rel: &str, size: usize) {
    let full = dir.join(rel);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, vec![b'x'; size]).unwrap();
}

fn put_dir(dir: &Path, rel: &str) {
    std::fs::create_dir_all(dir.join(rel)).unwrap();
}

/// A temporary tree removed with it (unreadable folders made readable first)
pub struct TmpTree(pub PathBuf);

impl Drop for TmpTree {
    fn drop(&mut self) {
        fn open_up(p: &Path) {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
                if let Ok(rd) = std::fs::read_dir(p) {
                    for e in rd.flatten() {
                        open_up(&e.path());
                    }
                }
            }
        }
        open_up(&self.0);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ps(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// root: a.txt 100, b.log 10, docs/ (r.md 1000, deep/x/y.png 5000), empty/
pub fn make_tree() -> TmpTree {
    let dir = tmp_dir("disk-scan-XXXXXX");
    put(&dir, "a.txt", 100);
    put(&dir, "b.log", 10);
    put(&dir, "docs/r.md", 1000);
    put(&dir, "docs/deep/x/y.png", 5000);
    put_dir(&dir, "empty");
    TmpTree(dir)
}

/// A scan, freed with it
pub struct Scan(pub *mut DiskScan);

impl Drop for Scan {
    fn drop(&mut self) {
        // SAFETY: a scan of ours, freed once
        unsafe { disk_scan_free(self.0) };
    }
}

impl Scan {
    pub fn new(dir: &str) -> Scan {
        let d = cstr(dir);
        // SAFETY: a C string; the scan handed over
        Scan(unsafe { disk_scan_new(d.as_ptr(), 1) })
    }
    pub fn run(&self, cancel: *mut c_void) {
        // SAFETY: a live scan; NULL or a cancellable
        unsafe { disk_scan_run(self.0, cancel) };
    }
    pub fn root<'a>(&self) -> &'a mut DiskNode {
        // SAFETY: the scan's tree
        unsafe { &mut *disk_scan_root(self.0) }
    }
    pub fn stats<'a>(&self) -> &'a DiskStats {
        // SAFETY: the scan's statistics
        unsafe { &*disk_scan_stats(self.0) }
    }
}

pub fn scan_dir(dir: &Path) -> Scan {
    let s = Scan::new(ps(dir));
    s.run(null_mut());
    s
}

fn plen(a: *mut GPtrArray) -> usize {
    // SAFETY: a live array
    unsafe { (*a).len as usize }
}

fn node_at<'a>(a: *mut GPtrArray, i: usize) -> &'a mut DiskNode {
    assert!(i < plen(a));
    // SAFETY: a live array of nodes
    unsafe { &mut *(*(*a).pdata.add(i) as *mut DiskNode) }
}

fn alen(a: *mut GArray) -> usize {
    // SAFETY: a live array
    unsafe { (*a).len as usize }
}

fn aitem<'a, T>(a: *mut GArray, i: usize) -> &'a T {
    assert!(i < alen(a));
    // SAFETY: a live array of T
    unsafe { &*((*a).data as *const T).add(i) }
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string the scan keeps
    unsafe { borrowed(p) }
}

fn child_named<'a>(node: &DiskNode, name: &str) -> Option<&'a mut DiskNode> {
    if node.children.is_null() {
        return None;
    }
    (0..plen(node.children)).map(|i| node_at(node.children, i)).find(|c| s(c.name) == Some(name))
}

fn hash_size(h: *mut lookin::glib::GHashTable) -> u32 {
    // SAFETY: a live hash table
    unsafe { glib::ffi::g_hash_table_size(h.cast()) }
}

fn sizes() {
    let t = make_tree();
    let dir = &t.0;
    let s_ = scan_dir(dir);
    let root = s_.root();
    assert_eq!(root.size, 6110);
    assert_eq!(root.n_files, 4);
    assert_eq!(root.n_dirs, 4); // docs, deep, x, empty
    assert_eq!(root.files_size, 110);
    assert_eq!(root.files_count, 2);
    // SAFETY: a live scan
    assert!(unsafe { disk_scan_cancelled(s_.0) } == 0);

    // Folders largest first, files largest first
    assert_eq!(plen(root.children), 2);
    let docs = node_at(root.children, 0);
    assert_eq!(s(docs.name), Some("docs"));
    assert_eq!(docs.size, 6000);
    assert_eq!(docs.n_dirs, 2);
    assert_eq!(s(node_at(root.children, 1).name), Some("empty"));
    assert_eq!(s(aitem::<DiskFile>(root.files, 0).name), Some("a.txt"));
    assert_eq!(s(aitem::<DiskFile>(root.files, 1).name), Some("b.log"));

    let x = child_named(child_named(docs, "deep").unwrap(), "x").expect("x");
    // SAFETY: a node of the scan; the path handed over
    let path = unsafe { owned(disk_node_path(x)) };
    assert_eq!(path.as_deref(), Some(ps(&dir.join("docs").join("deep").join("x"))));

    let st = s_.stats();
    assert_eq!(st.size, 6110);
    assert_eq!(st.n_files, 4);
    assert_eq!(st.n_dirs, 4);
    assert_eq!(st.n_empty_dirs, 1);
    assert_eq!(st.max_depth, 3);
    assert!(s(st.deepest).unwrap().ends_with('x'));
    assert_eq!(alen(st.largest), 4);
    assert!(s(aitem::<DiskBigFile>(st.largest, 0).path).unwrap().ends_with("y.png"));
    assert_eq!(st.ages[DISK_AGE_DAY].count, 4);
    assert_eq!(st.sizes[DISK_SIZE_TINY].count, 3); // 100, 10, 1000 bytes
    assert_eq!(st.sizes[DISK_SIZE_TINY].size, 1110);
    assert_eq!(st.sizes[DISK_SIZE_1K].count, 1);
    assert_eq!(st.sizes[DISK_SIZE_1K].size, 5000);
    assert_eq!(st.sizes[DISK_SIZE_EMPTY].count, 0);
    // Each folder keeps the groups of its subtree
    for g in 0..DISK_SIZE_COUNT {
        assert_eq!(root.sizes[g].count, st.sizes[g].count);
        assert_eq!(root.sizes[g].size, st.sizes[g].size);
    }
    assert_eq!(root.ages[DISK_AGE_DAY].count, 4);
    assert_eq!(docs.sizes[DISK_SIZE_TINY].count, 1); // r.md
    assert_eq!(docs.sizes[DISK_SIZE_1K].count, 1); // deep/x/y.png
    assert_eq!(docs.sizes[DISK_SIZE_1K].size, 5000);
    assert_eq!(docs.ages[DISK_AGE_DAY].count, 2);
    assert_eq!(hash_size(st.extensions), 4);
}

/// disk_node_entries(), unreffed with it
struct Entries(*mut GArray);

impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: our reference
        unsafe { glib::ffi::g_array_unref(self.0.cast()) };
    }
}

fn entries() {
    let t = make_tree();
    let s_ = scan_dir(&t.0);
    let root = s_.root();
    // SAFETY: the scan's root; the array handed over
    let e = Entries(unsafe { disk_node_entries(root, 0) });
    assert_eq!(alen(e.0), 3); // docs, a.txt, b.log ("empty" has no size)
    assert!(aitem::<DiskEntry>(e.0, 0).dir == child_named(root, "docs").unwrap() as *mut DiskNode);
    assert_eq!(s(aitem::<DiskEntry>(e.0, 1).file), Some("a.txt"));
    assert_eq!(aitem::<DiskEntry>(e.0, 2).size, 10);
    drop(e);
    // SAFETY: as above
    let e = Entries(unsafe { disk_node_entries(root, 2) }); // the smallest summed up
    assert_eq!(alen(e.0), 2);
    let rest = aitem::<DiskEntry>(e.0, 1);
    assert!(rest.dir.is_null());
    assert!(rest.file.is_null());
    assert_eq!(rest.size, 110);
    assert_eq!(rest.count, 2);
}

fn take_snapshot(s_: &Scan) -> DiskScanSnapshot {
    // SAFETY: plain data, filled by the call
    let mut snap: DiskScanSnapshot = unsafe { std::mem::zeroed() };
    // SAFETY: a live scan; a snapshot of ours
    unsafe { disk_scan_snapshot(s_.0, &mut snap) };
    snap
}

fn clear_snapshot(snap: &mut DiskScanSnapshot) {
    // SAFETY: a snapshot of disk_scan_snapshot()
    unsafe { disk_scan_snapshot_clear(snap) };
}

fn snapshot() {
    let t = make_tree();
    let s_ = Scan::new(ps(&t.0));
    let mut snap = take_snapshot(&s_);
    assert_eq!(snap.done, 0);
    assert_eq!(plen(snap.top), 0);
    clear_snapshot(&mut snap);
    s_.run(null_mut());
    let mut snap = take_snapshot(&s_);
    assert!(snap.done != 0);
    assert!(snap.current.is_null());
    assert_eq!(snap.files, 4);
    assert_eq!(snap.dirs, 4);
    assert_eq!(snap.size, 6110);
    assert_eq!(snap.top_total, 2);
    assert_eq!(snap.top_done, 2);
    assert_eq!(plen(snap.top), 2);
    assert_eq!(snap.root_files_size, 110);
    assert_eq!(snap.root_files_count, 2);
    let mut docs = false;
    for i in 0..plen(snap.top) {
        let n = node_at(snap.top, i);
        assert!(n.children.is_null());
        if s(n.name) == Some("docs") {
            docs = true;
            assert_eq!(n.size, 6000);
        }
    }
    assert!(docs);
    clear_snapshot(&mut snap);
}

/// Only the largest files of a folder are listed, the rest summed up
fn other_files() {
    let dir = TmpTree(tmp_dir("disk-scan-XXXXXX"));
    let mut total = 0u64;
    for i in 1..=DISK_SCAN_DIR_FILES + 5 {
        put(&dir.0, &format!("f{i:02}.bin"), i as usize);
        total += i;
    }
    let s_ = scan_dir(&dir.0);
    let root = s_.root();
    assert_eq!(alen(root.files) as u64, DISK_SCAN_DIR_FILES);
    assert_eq!(aitem::<DiskFile>(root.files, 0).size, DISK_SCAN_DIR_FILES + 5);
    // SAFETY: the scan's root
    unsafe {
        assert_eq!(disk_node_other_files_count(root), 5);
        assert_eq!(disk_node_other_files_size(root), 1 + 2 + 3 + 4 + 5);
    }
    assert_eq!(root.size, total);
    // SAFETY: the scan's statistics; the array handed over
    let ext = Entries(unsafe { lookin::core::disk_stats::disk_stats_top_extensions(disk_scan_stats(s_.0), 10) });
    assert_eq!(alen(ext.0), 1);
    assert_eq!(s(aitem::<DiskExtension>(ext.0, 0).ext), Some("bin"));
    assert_eq!(aitem::<DiskExtension>(ext.0, 0).tally.count, DISK_SCAN_DIR_FILES + 5);
}

fn missing_root() {
    let s_ = Scan::new("/nonexistent/disk-scan-test");
    s_.run(null_mut());
    assert!(s_.root().unreadable != 0);
    assert_eq!(s_.stats().n_errors, 1);
    assert_eq!(s_.root().size, 0);
}

fn cancelled() {
    let t = make_tree();
    // SAFETY: a new cancellable, unreffed at the end
    let cancel = unsafe { gio::ffi::g_cancellable_new() };
    // SAFETY: our cancellable
    unsafe { gio::ffi::g_cancellable_cancel(cancel) };
    let s_ = Scan::new(ps(&t.0));
    s_.run(cancel.cast());
    // SAFETY: a live scan
    assert!(unsafe { disk_scan_cancelled(s_.0) } != 0);
    assert_eq!(s_.root().n_files, 0);
    drop(s_);
    // SAFETY: our reference
    unsafe { glib::gobject_ffi::g_object_unref(cancel.cast()) };
}

fn root_path_of(s_: &Scan) -> Option<String> {
    // SAFETY: a live scan; its root path
    unsafe { borrowed(disk_scan_root_path(s_.0)) }.map(String::from)
}

/// A trailing separator is dropped, a filesystem root keeps its own
fn root_path() {
    let t = make_tree();
    let s_ = Scan::new(&format!("{}/", ps(&t.0)));
    assert_eq!(root_path_of(&s_).as_deref(), Some(ps(&t.0)));
    drop(s_);
    let s_ = Scan::new("/");
    assert_eq!(root_path_of(&s_).as_deref(), Some("/"));
}

fn exclude_path(s_: &Scan, p: &Path) {
    let c = cstr(ps(p));
    // SAFETY: a live scan; a C string
    unsafe { disk_scan_exclude(s_.0, c.as_ptr()) };
}

/// Left out of the reading: a folder and a file
fn exclude() {
    let t = make_tree();
    let s_ = Scan::new(ps(&t.0));
    exclude_path(&s_, &t.0.join("docs").join("deep"));
    exclude_path(&s_, &t.0.join("a.txt"));
    s_.run(null_mut());
    let root = s_.root();
    assert_eq!(root.size, 1010);
    assert_eq!(root.n_files, 2);
    assert_eq!(root.n_dirs, 2); // docs, empty
    assert!(child_named(child_named(root, "docs").unwrap(), "deep").is_none());
    let st = s_.stats();
    assert_eq!(st.n_excluded, 2);
    assert_eq!(st.size, 1010);
    assert_eq!(alen(st.largest), 2);
    assert_eq!(hash_size(st.extensions), 2);
}

/// docs kept and filtered, docs/deep read whole, empty and a.txt and
/// docs/r.md left out
unsafe extern "C" fn filter_some(rel: *const c_char, dir: i32, data: *mut c_void) -> c_int {
    // SAFETY: the entry of the call; the list of the case
    let (rel, seen) = unsafe { (borrowed(rel).unwrap(), &*data.cast::<std::sync::Mutex<Vec<String>>>()) };
    seen.lock().unwrap().push(format!("{rel}{}", if dir != 0 { "/" } else { "" }));
    let norm = rel.replace(std::path::MAIN_SEPARATOR, "/");
    if norm == "docs/deep" {
        DISK_FILTER_ALL
    } else if norm == "empty" || norm == "a.txt" || norm == "docs/r.md" {
        DISK_FILTER_SKIP
    } else {
        DISK_FILTER_KEEP
    }
}

fn filter() {
    let t = make_tree();
    let s_ = Scan::new(ps(&t.0));
    let seen = std::sync::Mutex::new(Vec::<String>::new());
    // SAFETY: a live scan; the list outlives the reading
    unsafe { disk_scan_set_filter(s_.0, Some(filter_some), (&seen as *const std::sync::Mutex<Vec<String>>).cast_mut().cast()) };
    s_.run(null_mut());
    let root = s_.root();
    assert_eq!(root.size, 5010);
    assert_eq!(root.n_files, 2);
    assert_eq!(root.n_dirs, 3); // docs, deep, x
    assert!(child_named(root, "empty").is_none());
    assert_eq!(seen.lock().unwrap().len(), 6); // a.txt b.log docs/ empty/ docs/r.md docs/deep/: not below deep
}

fn find(s_: &Scan, p: &str) -> *mut DiskNode {
    let c = cstr(p);
    // SAFETY: a live scan; a C string
    unsafe { disk_scan_find(s_.0, c.as_ptr()) }
}

fn remove_path(s_: &Scan, p: &str) -> bool {
    let c = cstr(p);
    // SAFETY: a live scan; a C string
    unsafe { disk_scan_remove(s_.0, c.as_ptr()) != 0 }
}

/// Taken out of the tree read
fn remove() {
    let t = make_tree();
    let dir = ps(&t.0).to_string();
    let s_ = scan_dir(&t.0);
    let root = s_.root();
    let st = s_.stats();
    let disk = st.disk;
    let x_disk = child_named(child_named(child_named(root, "docs").unwrap(), "deep").unwrap(), "x").unwrap().disk;
    assert!(find(&s_, &dir) == root as *mut DiskNode);

    let x = ps(&t.0.join("docs").join("deep").join("x")).to_string();
    let deep = ps(&t.0.join("docs").join("deep")).to_string();
    assert!(!find(&s_, &x).is_null());
    assert!(remove_path(&s_, &x));
    assert!(find(&s_, &x).is_null());
    assert!(!remove_path(&s_, &x)); // gone
    let root = s_.root();
    let docs = child_named(root, "docs").unwrap();
    assert!(find(&s_, &deep) == child_named(docs, "deep").unwrap() as *mut DiskNode);
    assert!(child_named(docs, "deep").unwrap().children.is_null());
    assert_eq!(docs.size, 1000);
    assert_eq!(docs.n_files, 1);
    assert_eq!(docs.n_dirs, 1);
    assert_eq!(root.size, 1110);
    assert_eq!(root.n_files, 3);
    assert_eq!(root.n_dirs, 3);
    let st = s_.stats();
    assert_eq!(st.size, 1110);
    assert_eq!(st.disk, disk - x_disk);
    assert_eq!(st.n_files, 3);
    assert_eq!(st.n_dirs, 3);
    assert_eq!(alen(st.largest), 3);
    assert_eq!(st.n_excluded, 1);
    assert_eq!(docs.sizes[DISK_SIZE_1K].count, 0); // y.png went with x
    assert_eq!(root.sizes[DISK_SIZE_1K].count, 0);
    assert_eq!(st.sizes[DISK_SIZE_1K].count, 0);
    assert_eq!(st.ages[DISK_AGE_DAY].count, 3);

    // A listed file; then the folders are sorted again by size
    let r = ps(&t.0.join("docs").join("r.md")).to_string();
    assert!(remove_path(&s_, &r));
    let root = s_.root();
    let docs = child_named(root, "docs").unwrap();
    assert_eq!(docs.size, 0);
    assert_eq!(docs.files_count, 0);
    assert!(docs.files.is_null());
    assert_eq!(root.size, 110);
    let st = s_.stats();
    assert_eq!(st.n_files, 2);
    assert_eq!(alen(st.largest), 2);
    assert_eq!(docs.sizes[DISK_SIZE_TINY].count, 0);
    assert_eq!(root.sizes[DISK_SIZE_TINY].count, 2);
    assert_eq!(root.sizes[DISK_SIZE_TINY].size, 110);
    assert_eq!(st.ages[DISK_AGE_DAY].count, 2);
    assert_eq!(s(node_at(root.children, 0).name), Some("docs"));

    // Not below the root, the root itself
    assert!(!remove_path(&s_, "/nowhere/at/all"));
    assert!(!remove_path(&s_, &dir));
    assert!(find(&s_, &format!("{dir}x")).is_null()); // a sibling sharing the prefix
}

fn links() {
    let t = make_tree();
    std::os::unix::fs::symlink(t.0.join("docs"), t.0.join("link-to-docs")).unwrap();
    std::fs::hard_link(t.0.join("a.txt"), t.0.join("empty").join("hard.txt")).unwrap();
    let s_ = scan_dir(&t.0);
    let st = s_.stats();
    // The symbolic link is not followed, the hard link counted once
    assert_eq!(s_.root().size, 6110);
    assert_eq!(st.n_symlinks, 1);
    assert_eq!(st.n_hardlinks, 1);
    assert_eq!(st.n_files, 4);
    assert_eq!(st.n_empty_dirs, 0);
}

fn unreadable() {
    // SAFETY: plain call
    if unsafe { libc::geteuid() } == 0 {
        crate::support::skip("root reads every folder");
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let t = make_tree();
    put(&t.0, "locked/secret.bin", 50);
    let locked = t.0.join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0)).unwrap();
    let s_ = scan_dir(&t.0);
    let node = child_named(s_.root(), "locked").expect("locked");
    assert!(node.unreadable != 0);
    let st = s_.stats();
    assert_eq!(st.n_errors, 1);
    assert_eq!(s(aitem::<DiskError>(st.errors, 0).path), Some(ps(&locked)));
    assert_eq!(s_.root().size, 6110);
}
