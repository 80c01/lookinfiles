//! dir_scan: explorer listings (sorting, hidden entries, expanded folders,
//! unreadable folders, expand all).

use crate::support::Suite;
use lookin::explorer::dir_scan::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::Path;
use std::rc::Rc;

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

// DirScanSort (explorer/dir_scan.rs)
const DIR_SCAN_SORT_NAME: c_int = 0;
const DIR_SCAN_SORT_DATE: c_int = 1;
const DIR_SCAN_SORT_SIZE: c_int = 2;
const DIR_SCAN_SORT_EXT: c_int = 3;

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

fn read(
    dir: &str,
    hidden: bool,
    sort: c_int,
    expanded: Option<&PathSet>,
    cancel: Option<&gio::Cancellable>,
) -> DirScanNode {
    dir_scan_read(dir.as_bytes(), hidden, sort, expanded, cancel)
}

fn name_at(node: &DirScanNode, i: usize) -> Option<&str> {
    node.entries[i].name.to_str().ok()
}

fn sorted_folders_first() {
    let dir = fixture_dir();
    put(&dir, "b.txt", Some("bb"));
    put(&dir, "zdir", None);
    put(&dir, "a.md", Some("aaaa"));
    put(&dir, "adir", None);
    put(&dir, ".hidden", Some("h"));

    let node = read(&dir, false, DIR_SCAN_SORT_NAME, None, None);
    assert!(!node.unreadable);
    assert_eq!(node.entries.len(), 4);
    assert_eq!(name_at(&node, 0), Some("adir"));
    assert_eq!(name_at(&node, 1), Some("zdir"));
    assert_eq!(name_at(&node, 2), Some("a.md"));
    assert_eq!(name_at(&node, 3), Some("b.txt"));
    assert!(node.entries[0].is_dir);
    assert_eq!(node.entries[2].size, 4);
    assert_eq!(node.entries[0].size, 0);
    assert_eq!(node.children.len(), 4);
    assert!(node.children[0].is_none()); // not expanded

    let node = read(&dir, true, DIR_SCAN_SORT_SIZE, None, None);
    assert_eq!(node.entries.len(), 5);
    assert_eq!(name_at(&node, 2), Some("a.md")); // largest file first, after the folders
    assert_eq!(name_at(&node, 3), Some("b.txt"));

    remove_tree(&dir);
}

fn entry(name: &std::ffi::CStr, is_dir: bool, mtime: i64, size: i64) -> DirScanEntry {
    DirScanEntry::new(name.to_bytes(), is_dir, mtime, size)
}

fn compare(a: &DirScanEntry, b: &DirScanEntry, sort: c_int) -> c_int {
    dir_scan_compare(a, b, sort)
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
    let node = read(&odd, false, DIR_SCAN_SORT_EXT, None, None);
    assert_eq!(node.dirname.to_str().ok(), Some(dir.as_str())); // canonical
    assert_eq!(node.entries.len(), 4);
    assert_eq!(name_at(&node, 0), Some("A.c"));
    assert_eq!(name_at(&node, 1), Some("c.c"));
    assert_eq!(name_at(&node, 2), Some("b.TXT"));
    assert_eq!(name_at(&node, 3), Some("a.zip"));
    let e = node.entries;
    for i in 0..e.len() - 1 {
        let (x, y) = (&e[i], &e[i + 1]);
        assert!(x.name_key.is_some());
        let x = DirScanEntry { name_key: None, ext_key: None, ..x.clone() };
        let y = DirScanEntry { name_key: None, ext_key: None, ..y.clone() };
        assert!(compare(&x, &y, DIR_SCAN_SORT_EXT) < 0);
    }
    remove_tree(&dir);
}

fn path_set(paths: &[String]) -> PathSet {
    paths.iter().map(|p| p.as_bytes().to_vec()).collect()
}

/// dir_scan_read() on a worker thread, the result back in the main context
fn read_async() {
    let dir = fixture_dir();
    put(&dir, "sub", None);
    put(&dir, "sub/in.txt", Some("x"));
    put(&dir, "b.txt", Some("x"));
    let expanded = path_set(&[join(&dir, "sub")]);
    let got: Rc<RefCell<Option<DirScanNode>>> = Rc::default();
    let into = got.clone();
    dir_scan_read_async(
        dir.as_bytes(),
        false,
        DIR_SCAN_SORT_NAME,
        Some(expanded),
        Box::new(move |n| *into.borrow_mut() = n),
    );
    crate::support::wait_until(|| got.borrow().is_some());
    let node = got.borrow_mut().take().unwrap();
    assert_eq!(node.entries.len(), 2);
    assert_eq!(name_at(&node, 0), Some("sub"));
    assert_eq!(name_at(&node, 1), Some("b.txt"));
    let sub = node.child(0).expect("expanded");
    assert_eq!(name_at(sub, 0), Some("in.txt"));
    remove_tree(&dir);
}

fn expanded_and_unreadable() {
    let dir = fixture_dir();
    put(&dir, "open/inner", None);
    put(&dir, "open/inner/deep.txt", Some("x"));
    put(&dir, "closed", None);
    put(&dir, "closed/file.txt", Some("f"));
    put(&dir, "top.txt", Some("t"));

    let expanded = path_set(&[join(&dir, "open"), join(&dir, "open/inner")]);
    let node = read(&dir, false, DIR_SCAN_SORT_NAME, Some(&expanded), None);
    assert_eq!(name_at(&node, 0), Some("closed"));
    assert_eq!(name_at(&node, 1), Some("open"));
    assert!(node.child(0).is_none());
    let open = node.child(1).expect("expanded");
    assert_eq!(name_at(open, 0), Some("inner"));
    let inner = open.child(0).expect("expanded");
    assert_eq!(name_at(inner, 0), Some("deep.txt"));

    let missing = join(&dir, "missing");
    let node = read(&missing, false, DIR_SCAN_SORT_NAME, None, None);
    assert!(node.unreadable);
    assert!(node.entries.is_empty());

    remove_tree(&dir);
}

fn add_self() {
    let dir = fixture_dir();
    put(&dir, "adir", None);
    put(&dir, "a.txt", Some("a"));

    let mut node = read(&dir, true, DIR_SCAN_SORT_NAME, None, None);
    dir_scan_add_self(&mut node);
    dir_scan_add_self(&mut node); // once only
    assert_eq!(node.entries.len(), 3);
    assert_eq!(node.children.len(), 3);
    assert!(dir_scan_is_self(node.entries[0].name.to_bytes()));
    assert!(node.entries[0].is_dir);
    assert!(node.children[0].is_none());
    assert_eq!(name_at(&node, 1), Some("adir"));
    assert_eq!(name_at(&node, 2), Some("a.txt"));

    let missing = join(&dir, "missing");
    let mut node = read(&missing, true, DIR_SCAN_SORT_NAME, None, None);
    dir_scan_add_self(&mut node);
    assert!(node.entries.is_empty());

    remove_tree(&dir);
}

fn cancelled() {
    let dir = fixture_dir();
    put(&dir, "a.txt", Some("a"));
    let cancel = gio::Cancellable::new();
    gio::prelude::CancellableExt::cancel(&cancel);
    let node = read(&dir, false, DIR_SCAN_SORT_NAME, None, Some(&cancel));
    assert_eq!(node.entries.len(), 0);
    remove_tree(&dir);
}

fn collect(dir: &str, max_rows: u32, out: &mut PathSet) {
    dir_scan_collect_expand_all(dir.as_bytes(), false, max_rows, out, None);
}

fn expand_all() {
    let dir = fixture_dir();
    put(&dir, "a/b/c", None);
    put(&dir, "d", None);
    put(&dir, ".h/x", None);
    let mut out = PathSet::new();
    collect(&dir, 1000, &mut out);
    let a = join(&dir, "a");
    let c = join(&dir, "a/b/c");
    let h = join(&dir, ".h");
    assert!(out.contains(a.as_bytes()));
    assert!(out.contains(c.as_bytes()));
    assert!(!out.contains(h.as_bytes()));
    assert!(!out.contains(dir.as_bytes()));
    assert_eq!(out.len(), 4); // a, a/b, a/b/c, d
    out.clear();

    // The row budget stops at the first level
    collect(&dir, 1, &mut out);
    assert_eq!(out.len(), 0);
    remove_tree(&dir);
}
