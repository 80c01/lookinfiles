//! dir_scan: explorer listings (sorting, hidden entries, expanded folders,
//! unreadable folders, expand all).

use crate::support::{borrowed, cstr, Suite};
use lookin::explorer::dir_scan::*;
use lookin::glib::{array_items, ptr_array_items};
use std::ffi::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "dir_scan",
    display: false,
    cases: &[
        ("sorted_folders_first", sorted_folders_first),
        ("compare_modes", compare_modes),
        ("sort_keys", sort_keys),
        ("read_async", read_async),
        ("expanded_and_unreadable", expanded_and_unreadable),
        ("add_self", add_self),
        ("cancelled", cancelled),
        ("expand_all", expand_all),
    ],
    ..Suite::BASE
};

// DirScanSort (src/explorer/dir_scan.h)
const DIR_SCAN_SORT_NAME: c_int = 0;
const DIR_SCAN_SORT_DATE: c_int = 1;
const DIR_SCAN_SORT_SIZE: c_int = 2;
const DIR_SCAN_SORT_EXT: c_int = 3;

type Table = *mut glib::ffi::GHashTable;

fn fixture_dir() -> String {
    crate::support::tmp_dir("dir-scan-XXXXXX").to_str().unwrap().to_owned()
}

fn join(dir: &str, rel: &str) -> String {
    Path::new(dir).join(rel).to_str().unwrap().to_owned()
}

fn put(dir: &str, rel: &str, contents: Option<&str>) {
    let full = join(dir, rel);
    match contents {
        None => std::fs::create_dir_all(&full).unwrap(),
        Some(c) => std::fs::write(&full, c).unwrap(),
    }
}

fn remove_tree(path: &str) {
    let _ = std::fs::remove_dir_all(path);
}

fn read(dir: &str, hidden: bool, sort: c_int, expanded: Table, cancel: *mut c_void) -> *mut DirScanNode {
    let d = cstr(dir);
    // SAFETY: a C string, NULL or a set of paths, NULL or a GCancellable
    let node = unsafe { dir_scan_read(d.as_ptr(), hidden.into(), sort, expanded.cast(), cancel) };
    assert!(!node.is_null());
    node
}

fn free(node: *mut DirScanNode) {
    // SAFETY: a node of dir_scan_read()
    unsafe { dir_scan_node_free(node) };
}

fn n(node: *const DirScanNode) -> &'static DirScanNode {
    // SAFETY: a live node, read while it lives
    unsafe { &*node }
}

fn entries(node: *const DirScanNode) -> &'static [DirScanEntry] {
    // SAFETY: the GArray of DirScanEntry of a live node
    unsafe { array_items(n(node).entries) }
}

fn children(node: *const DirScanNode) -> &'static [*mut DirScanNode] {
    // SAFETY: the GPtrArray of nodes of a live node
    unsafe { ptr_array_items(n(node).children) }
}

fn name_at(node: *const DirScanNode, i: usize) -> Option<&'static str> {
    // SAFETY: an entry name of a live node
    unsafe { borrowed(entries(node)[i].name) }
}

fn sorted_folders_first() {
    let dir = fixture_dir();
    put(&dir, "b.txt", Some("bb"));
    put(&dir, "zdir", None);
    put(&dir, "a.md", Some("aaaa"));
    put(&dir, "adir", None);
    put(&dir, ".hidden", Some("h"));

    let node = read(&dir, false, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
    assert!(n(node).unreadable == 0);
    assert_eq!(entries(node).len(), 4);
    assert_eq!(name_at(node, 0), Some("adir"));
    assert_eq!(name_at(node, 1), Some("zdir"));
    assert_eq!(name_at(node, 2), Some("a.md"));
    assert_eq!(name_at(node, 3), Some("b.txt"));
    assert!(entries(node)[0].is_dir != 0);
    assert_eq!(entries(node)[2].size, 4);
    assert_eq!(entries(node)[0].size, 0);
    assert_eq!(children(node).len(), 4);
    assert!(children(node)[0].is_null()); // not expanded
    free(node);

    let node = read(&dir, true, DIR_SCAN_SORT_SIZE, null_mut(), null_mut());
    assert_eq!(entries(node).len(), 5);
    assert_eq!(name_at(node, 2), Some("a.md")); // largest file first, after the folders
    assert_eq!(name_at(node, 3), Some("b.txt"));
    free(node);

    remove_tree(&dir);
}

fn entry(name: &std::ffi::CStr, is_dir: bool, mtime: i64, size: i64) -> DirScanEntry {
    DirScanEntry { name: name.as_ptr() as *mut c_char, is_dir: is_dir.into(), mtime, size, name_key: null_mut(), ext_key: null_mut() }
}

fn compare(a: &DirScanEntry, b: &DirScanEntry, sort: c_int) -> c_int {
    // SAFETY: two entries
    unsafe { dir_scan_compare(a, b, sort) }
}

fn compare_modes() {
    let a = entry(c"a.zip", false, 10, 5);
    let b = entry(c"b.c", false, 20, 1);
    let d = entry(c"z", true, 0, 0);
    assert!(compare(&a, &b, DIR_SCAN_SORT_NAME) < 0);
    assert!(compare(&a, &b, DIR_SCAN_SORT_DATE) > 0); // newest first
    assert!(compare(&a, &b, DIR_SCAN_SORT_SIZE) < 0); // largest first
    assert!(compare(&a, &b, DIR_SCAN_SORT_EXT) > 0); // "c" before "zip"
    assert!(compare(&d, &a, DIR_SCAN_SORT_SIZE) < 0); // folders first
}

/// A listing sorted by extension: the keys made once give the order of
/// dir_scan_compare() without keys
fn sort_keys() {
    let dir = fixture_dir();
    put(&dir, "b.TXT", Some("x"));
    put(&dir, "a.zip", Some("x"));
    put(&dir, "c.c", Some("x"));
    put(&dir, "A.c", Some("x"));
    let odd = format!("{dir}/./");
    let node = read(&odd, false, DIR_SCAN_SORT_EXT, null_mut(), null_mut());
    // SAFETY: the dirname of a live node
    assert_eq!(unsafe { borrowed(n(node).dirname) }, Some(dir.as_str())); // canonical
    assert_eq!(entries(node).len(), 4);
    assert_eq!(name_at(node, 0), Some("A.c"));
    assert_eq!(name_at(node, 1), Some("c.c"));
    assert_eq!(name_at(node, 2), Some("b.TXT"));
    assert_eq!(name_at(node, 3), Some("a.zip"));
    let e = entries(node);
    for i in 0..e.len() - 1 {
        let (x, y) = (&e[i], &e[i + 1]);
        assert!(!x.name_key.is_null());
        let x = DirScanEntry { name_key: null_mut(), ext_key: null_mut(), ..*x };
        let y = DirScanEntry { name_key: null_mut(), ext_key: null_mut(), ..*y };
        assert!(compare(&x, &y, DIR_SCAN_SORT_EXT) < 0);
    }
    free(node);
    remove_tree(&dir);
}

unsafe extern "C" fn on_read(_source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    *data.cast::<*mut DirScanNode>() = dir_scan_read_finish(res);
}

/// A set of paths (g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL))
fn path_set() -> Table {
    // SAFETY: a new table owning its keys
    unsafe { glib::ffi::g_hash_table_new_full(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal), Some(glib::ffi::g_free), None) }
}

fn set_add(set: Table, path: &str) {
    let p = cstr(path);
    // SAFETY: a set owning its keys: a g_malloc'd copy
    unsafe { glib::ffi::g_hash_table_add(set, glib::ffi::g_strdup(p.as_ptr()).cast()) };
}

fn set_has(set: Table, path: &str) -> bool {
    let p = cstr(path);
    // SAFETY: a live set, a C string
    unsafe { glib::ffi::g_hash_table_contains(set, p.as_ptr().cast()) != 0 }
}

fn set_size(set: Table) -> u32 {
    // SAFETY: a live set
    unsafe { glib::ffi::g_hash_table_size(set) }
}

fn destroy(set: Table) {
    // SAFETY: a set of path_set()
    unsafe { glib::ffi::g_hash_table_destroy(set) };
}

/// dir_scan_read() on a worker thread, the result back in the main context
fn read_async() {
    let dir = fixture_dir();
    put(&dir, "sub", None);
    put(&dir, "sub/in.txt", Some("x"));
    put(&dir, "b.txt", Some("x"));
    let expanded = path_set();
    set_add(expanded, &join(&dir, "sub"));
    let mut node: *mut DirScanNode = null_mut();
    let d = cstr(&dir);
    // SAFETY: a C string, a set (copied), a callback writing to node,
    // which outlives the wait below
    unsafe {
        dir_scan_read_async(d.as_ptr(), 0, DIR_SCAN_SORT_NAME, expanded.cast(), Some(on_read),
                            (&mut node as *mut *mut DirScanNode).cast())
    };
    destroy(expanded); // copied
    // SAFETY: node is written by the callback in this thread
    crate::support::wait_until(|| !unsafe { std::ptr::read_volatile(&node) }.is_null());
    assert_eq!(entries(node).len(), 2);
    assert_eq!(name_at(node, 0), Some("sub"));
    assert_eq!(name_at(node, 1), Some("b.txt"));
    let sub = children(node)[0];
    assert!(!sub.is_null());
    assert_eq!(name_at(sub, 0), Some("in.txt"));
    free(node);
    remove_tree(&dir);
}

fn expanded_and_unreadable() {
    let dir = fixture_dir();
    put(&dir, "open/inner", None);
    put(&dir, "open/inner/deep.txt", Some("x"));
    put(&dir, "closed", None);
    put(&dir, "closed/file.txt", Some("f"));
    put(&dir, "top.txt", Some("t"));

    let expanded = path_set();
    set_add(expanded, &join(&dir, "open"));
    set_add(expanded, &join(&dir, "open/inner"));
    let node = read(&dir, false, DIR_SCAN_SORT_NAME, expanded, null_mut());
    assert_eq!(name_at(node, 0), Some("closed"));
    assert_eq!(name_at(node, 1), Some("open"));
    assert!(children(node)[0].is_null());
    let open = children(node)[1];
    assert!(!open.is_null());
    assert_eq!(name_at(open, 0), Some("inner"));
    let inner = children(open)[0];
    assert!(!inner.is_null());
    assert_eq!(name_at(inner, 0), Some("deep.txt"));
    free(node);
    destroy(expanded);

    let missing = join(&dir, "missing");
    let node = read(&missing, false, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
    assert!(n(node).unreadable != 0);
    assert!(n(node).entries.is_null());
    free(node);

    remove_tree(&dir);
}

fn add_self_to(node: *mut DirScanNode) {
    // SAFETY: a live node
    unsafe { dir_scan_add_self(node) };
}

fn add_self() {
    let dir = fixture_dir();
    put(&dir, "adir", None);
    put(&dir, "a.txt", Some("a"));

    let node = read(&dir, true, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
    add_self_to(node);
    add_self_to(node); // once only
    assert_eq!(entries(node).len(), 3);
    assert_eq!(children(node).len(), 3);
    // SAFETY: an entry name of a live node
    assert!(unsafe { dir_scan_is_self(entries(node)[0].name) } != 0);
    assert!(entries(node)[0].is_dir != 0);
    assert!(children(node)[0].is_null());
    assert_eq!(name_at(node, 1), Some("adir"));
    assert_eq!(name_at(node, 2), Some("a.txt"));
    free(node);

    let missing = join(&dir, "missing");
    let node = read(&missing, true, DIR_SCAN_SORT_NAME, null_mut(), null_mut());
    add_self_to(node);
    assert!(n(node).entries.is_null());
    free(node);

    remove_tree(&dir);
}

fn cancelled() {
    let dir = fixture_dir();
    put(&dir, "a.txt", Some("a"));
    // SAFETY: a new cancellable, unreferenced at the end
    let cancel = unsafe { gio::ffi::g_cancellable_new() };
    // SAFETY: as above
    unsafe { gio::ffi::g_cancellable_cancel(cancel) };
    let node = read(&dir, false, DIR_SCAN_SORT_NAME, null_mut(), cancel.cast());
    assert_eq!(entries(node).len(), 0);
    free(node);
    // SAFETY: the cancellable made above
    unsafe { glib::gobject_ffi::g_object_unref(cancel.cast()) };
    remove_tree(&dir);
}

fn collect(dir: &str, max_rows: u32, out: Table) {
    let d = cstr(dir);
    // SAFETY: a C string and a set owning its keys
    unsafe { dir_scan_collect_expand_all(d.as_ptr(), 0, max_rows, out.cast(), null_mut()) };
}

fn expand_all() {
    let dir = fixture_dir();
    put(&dir, "a/b/c", None);
    put(&dir, "d", None);
    put(&dir, ".h/x", None);
    let out = path_set();
    collect(&dir, 1000, out);
    let a = join(&dir, "a");
    let c = join(&dir, "a/b/c");
    let h = join(&dir, ".h");
    assert!(set_has(out, &a));
    assert!(set_has(out, &c));
    assert!(!set_has(out, &h));
    assert!(!set_has(out, &dir));
    assert_eq!(set_size(out), 4); // a, a/b, a/b/c, d
    // SAFETY: a live set
    unsafe { glib::ffi::g_hash_table_remove_all(out) };

    // The row budget stops at the first level
    collect(&dir, 1, out);
    assert_eq!(set_size(out), 0);

    destroy(out);
    remove_tree(&dir);
}
