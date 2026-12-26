//! disk_scan: sizes rolled up, the largest files, links, unreadable
//! folders, exclusions, filters, removals. (The /disk_stats cases of the
//! old test are the suite core/disk_stats.rs.)

use crate::support::{tmp_dir, Suite};
use gtk4::gio::prelude::CancellableExt;
use lookin::core::disk_scan::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::rc::Rc;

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
        ("folder", folder),
        ("links", links),
        ("unreadable", unreadable),
    ],
    ..Suite::BASE
};

// Constants of core/disk_scan.rs
const DISK_SCAN_DIR_FILES: usize = 20;
const DISK_AGE_DAY: usize = 0;
const DISK_SIZE_EMPTY: usize = 0;
const DISK_SIZE_TINY: usize = 1;
const DISK_SIZE_1K: usize = 2;
const DISK_FILTER_KEEP: c_int = 0;
const DISK_FILTER_SKIP: c_int = 1;
const DISK_FILTER_ALL: c_int = 2;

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

fn pb(p: &Path) -> &[u8] {
    ps(p).as_bytes()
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

pub fn new_scan(dir: &Path) -> DiskScan {
    DiskScan::new(pb(dir), true)
}

pub fn scan_dir(dir: &Path) -> DiskScan {
    let mut s = new_scan(dir);
    s.run(None);
    s
}

/// The folder at names below the root
fn child<'a>(s: &'a DiskScan, names: &[&str]) -> Option<&'a DiskNode> {
    names
        .iter()
        .try_fold(DiskTree::ROOT, |id, name| {
            s.tree().children(id).find(|(_, c)| c.name == name.as_bytes()).map(|(id, _)| id)
        })
        .map(|id| s.tree().node(id))
}

/// The names of the folders of the root, in order
fn top_names(s: &DiskScan) -> Vec<&[u8]> {
    s.tree().children(DiskTree::ROOT).map(|(_, c)| &c.name[..]).collect()
}

fn sizes() {
    let t = make_tree();
    let dir = &t.0;
    let s_ = scan_dir(dir);
    let root = s_.tree().root();
    assert_eq!(root.size, 6110);
    assert_eq!(root.n_files, 4);
    assert_eq!(root.n_dirs, 4); // docs, deep, x, empty
    assert_eq!(root.files_size, 110);
    assert_eq!(root.files_count, 2);
    assert!(!s_.cancelled());

    // Folders largest first, files largest first
    assert_eq!(top_names(&s_), [&b"docs"[..], b"empty"]);
    let docs = child(&s_, &["docs"]).unwrap();
    assert_eq!(docs.size, 6000);
    assert_eq!(docs.n_dirs, 2);
    assert_eq!(root.files.iter().map(|f| &f.name[..]).collect::<Vec<_>>(), [b"a.txt", b"b.log"]);

    let x = dir.join("docs").join("deep").join("x");
    let id = s_.find(pb(&x)).expect("x");
    assert_eq!(s_.tree().path(id), pb(&x));

    let st = s_.stats();
    assert_eq!(st.size, 6110);
    assert_eq!(st.n_files, 4);
    assert_eq!(st.n_dirs, 4);
    assert_eq!(st.n_empty_dirs, 1);
    assert_eq!(st.max_depth, 3);
    assert!(st.deepest.as_ref().unwrap().ends_with(b"x"));
    assert_eq!(st.largest.len(), 4);
    assert!(st.largest[0].path.ends_with(b"y.png"));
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
    assert_eq!(st.extensions.len(), 4);
}

fn entries() {
    let t = make_tree();
    let s_ = scan_dir(&t.0);
    let root = s_.tree().root();
    assert_eq!(root.n_files, 4);
    let e = s_.tree().entries(DiskTree::ROOT, 0);
    assert_eq!(e.len(), 3); // docs, a.txt, b.log ("empty" has no size)
    assert_eq!(e[0].dir, s_.find(pb(&t.0.join("docs"))));
    assert_eq!(e[1].file.as_deref(), Some(&b"a.txt"[..]));
    assert_eq!(e[2].size, 10);
    let e = s_.tree().entries(DiskTree::ROOT, 2); // the smallest summed up
    assert_eq!(e.len(), 2);
    assert_eq!(e[1], DiskEntry { size: 110, dir: None, file: None, count: 2 });
}

fn snapshot() {
    let t = make_tree();
    let mut s_ = new_scan(&t.0);
    let progress = s_.progress();
    let snap = progress.snapshot();
    assert!(!snap.done);
    assert!(snap.top.is_empty());
    s_.run(None);
    let snap = progress.snapshot();
    assert!(snap.done);
    assert_eq!(snap.current, None);
    assert_eq!((snap.files, snap.dirs, snap.size), (4, 4, 6110));
    assert_eq!((snap.top_total, snap.top_done), (2, 2));
    assert_eq!(snap.top.len(), 2);
    assert_eq!((snap.root_files_size, snap.root_files_count), (110, 2));
    assert!(snap.top.iter().all(|n| n.children.is_empty() && n.files.is_empty()));
    assert_eq!(snap.top.iter().find(|n| n.name == b"docs").expect("docs").size, 6000);
}

/// Only the largest files of a folder are listed, the rest summed up
fn other_files() {
    let dir = TmpTree(tmp_dir("disk-scan-XXXXXX"));
    let mut total = 0u64;
    for i in 1..=DISK_SCAN_DIR_FILES + 5 {
        put(&dir.0, &format!("f{i:02}.bin"), i);
        total += i as u64;
    }
    let s_ = scan_dir(&dir.0);
    let root = s_.tree().root();
    assert_eq!(root.files.len(), DISK_SCAN_DIR_FILES);
    assert_eq!(root.files[0].size, DISK_SCAN_DIR_FILES as u64 + 5);
    assert_eq!(root.other_files_count(), 5);
    assert_eq!(root.other_files_size(), 1 + 2 + 3 + 4 + 5);
    assert_eq!(root.size, total);
    let ext = lookin::core::disk_stats::disk_stats_top_extensions(s_.stats(), 10);
    assert_eq!(ext.len(), 1);
    assert_eq!(ext[0].0, b"bin");
    assert_eq!(ext[0].1.count, DISK_SCAN_DIR_FILES as u64 + 5);
}

fn missing_root() {
    let s_ = scan_dir(Path::new("/nonexistent/disk-scan-test"));
    assert!(s_.tree().root().unreadable);
    assert_eq!(s_.stats().n_errors, 1);
    assert!(!s_.stats().errors[0].message.is_empty());
    assert_eq!(s_.tree().root().size, 0);
    // A file is no folder to scan
    let t = make_tree();
    assert!(scan_dir(&t.0.join("a.txt")).tree().root().unreadable);
}

fn cancelled() {
    let t = make_tree();
    let cancel = gtk4::gio::Cancellable::new();
    cancel.cancel();
    let mut s_ = new_scan(&t.0);
    s_.run(Some(&cancel));
    assert!(s_.cancelled());
    assert_eq!(s_.tree().root().n_files, 0);
}

/// A trailing separator is dropped, a filesystem root keeps its own
fn root_path() {
    let t = make_tree();
    assert_eq!(DiskScan::new(format!("{}//", ps(&t.0)).as_bytes(), true).root_path(), pb(&t.0));
    assert_eq!(DiskScan::new(b"/", true).root_path(), b"/");
    assert_eq!(DiskScan::new(b"", true).root_path(), b".");
}

/// Left out of the reading: a folder and a file
fn exclude() {
    let t = make_tree();
    let mut s_ = new_scan(&t.0);
    s_.exclude(pb(&t.0.join("docs").join("deep")));
    s_.exclude(pb(&t.0.join("a.txt")));
    assert!(s_.is_excluded(pb(&t.0.join("a.txt"))) && !s_.is_excluded(pb(&t.0)));
    s_.run(None);
    let root = s_.tree().root();
    assert_eq!(root.size, 1010);
    assert_eq!(root.n_files, 2);
    assert_eq!(root.n_dirs, 2); // docs, empty
    assert!(child(&s_, &["docs", "deep"]).is_none());
    let st = s_.stats();
    assert_eq!(st.n_excluded, 2);
    assert_eq!(st.size, 1010);
    assert_eq!(st.largest.len(), 2);
    assert_eq!(st.extensions.len(), 2);
}

/// docs kept and filtered, docs/deep read whole, empty and a.txt and
/// docs/r.md left out
fn verdict(rel: &str) -> c_int {
    match rel {
        "docs/deep" => DISK_FILTER_ALL,
        "empty" | "a.txt" | "docs/r.md" => DISK_FILTER_SKIP,
        _ => DISK_FILTER_KEEP,
    }
}

fn filter() {
    let t = make_tree();
    let mut s_ = new_scan(&t.0);
    let (tx, seen) = std::sync::mpsc::channel();
    s_.set_filter(Some(Box::new(move |rel, dir| {
        let rel = String::from_utf8(rel.to_vec()).unwrap();
        let v = verdict(&rel.replace(std::path::MAIN_SEPARATOR, "/"));
        tx.send((rel, dir)).unwrap();
        v
    })));
    s_.run(None);
    let root = s_.tree().root();
    assert_eq!(root.size, 5010);
    assert_eq!(root.n_files, 2);
    assert_eq!(root.n_dirs, 3); // docs, deep, x
    assert!(child(&s_, &["empty"]).is_none());
    // a.txt b.log docs/ empty/ docs/r.md docs/deep/: not below deep
    let mut seen: Vec<(String, bool)> = seen.try_iter().collect();
    seen.sort();
    let expected = [
        ("a.txt", false),
        ("b.log", false),
        ("docs", true),
        ("docs/deep", true),
        ("docs/r.md", false),
        ("empty", true),
    ];
    assert_eq!(seen, expected.map(|(n, d)| (n.to_string(), d)));
}

/// Taken out of the tree read
fn remove() {
    let t = make_tree();
    let dir = pb(&t.0);
    let mut s_ = scan_dir(&t.0);
    let disk = s_.stats().disk;
    let x_disk = child(&s_, &["docs", "deep", "x"]).unwrap().disk;
    assert_eq!(s_.find(dir), Some(DiskTree::ROOT));

    let x = t.0.join("docs").join("deep").join("x");
    let removed = s_.find(pb(&x)).expect("x");
    assert!(s_.remove(pb(&x)));
    assert_eq!(s_.find(pb(&x)), None);
    assert_eq!(s_.tree().path(removed), pb(&x)); // a view still showing it
    assert!(!s_.remove(pb(&x))); // gone
    let root = s_.tree().root();
    let docs = child(&s_, &["docs"]).unwrap();
    assert!(child(&s_, &["docs", "deep"]).unwrap().children.is_empty());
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
    assert_eq!(st.largest.len(), 3);
    assert_eq!(st.n_excluded, 1);
    assert_eq!(docs.sizes[DISK_SIZE_1K].count, 0); // y.png went with x
    assert_eq!(root.sizes[DISK_SIZE_1K].count, 0);
    assert_eq!(st.sizes[DISK_SIZE_1K].count, 0);
    assert_eq!(st.ages[DISK_AGE_DAY].count, 3);

    // A listed file; then the folders are sorted again by size
    let r = t.0.join("docs").join("r.md");
    assert!(s_.remove(pb(&r)));
    let root = s_.tree().root();
    let docs = child(&s_, &["docs"]).unwrap();
    assert_eq!(docs.size, 0);
    assert_eq!(docs.files_count, 0);
    assert!(docs.files.is_empty());
    assert_eq!(root.size, 110);
    let st = s_.stats();
    assert_eq!(st.n_files, 2);
    assert_eq!(st.largest.len(), 2);
    assert_eq!(docs.sizes[DISK_SIZE_TINY].count, 0);
    assert_eq!(root.sizes[DISK_SIZE_TINY].count, 2);
    assert_eq!(root.sizes[DISK_SIZE_TINY].size, 110);
    assert_eq!(st.ages[DISK_AGE_DAY].count, 2);
    assert_eq!(top_names(&s_), [&b"docs"[..], b"empty"]);

    // Not below the root, the root itself
    assert!(!s_.remove(b"/nowhere/at/all"));
    assert!(!s_.remove(dir));
    assert_eq!(s_.find(&[dir, b"x"].concat()), None); // a sibling sharing the prefix
}

/// The handle of the views: it follows the scan it was made from
fn folder() {
    let t = make_tree();
    let scan = Rc::new(RefCell::new(scan_dir(&t.0)));
    let root = DiskFolder::root(&scan);
    assert!(root.parent().is_none());
    assert_eq!(root.path(), pb(&t.0));
    let docs = root.at(root.entries(0)[0].dir.expect("docs"));
    assert_eq!(docs.path(), pb(&t.0.join("docs")));
    assert_eq!((docs.values().size, docs.values().children.len()), (6000, 0));
    assert!(docs.parent() == Some(root.clone()) && docs != root);
    assert!(scan.borrow_mut().remove(pb(&t.0.join("docs").join("r.md"))));
    assert_eq!(docs.read(|_, n| n.size), 5000);
    let other = Rc::new(RefCell::new(scan_dir(&t.0)));
    assert!(DiskFolder::root(&other) != root);
}

fn links() {
    let t = make_tree();
    std::os::unix::fs::symlink(t.0.join("docs"), t.0.join("link-to-docs")).unwrap();
    std::fs::hard_link(t.0.join("a.txt"), t.0.join("empty").join("hard.txt")).unwrap();
    let s_ = scan_dir(&t.0);
    let st = s_.stats();
    // The symbolic link is not followed, the hard link counted once
    assert_eq!(s_.tree().root().size, 6110);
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
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o0)).unwrap();
    let s_ = scan_dir(&t.0);
    let node = child(&s_, &["locked"]).expect("locked");
    assert!(node.unreadable);
    let st = s_.stats();
    assert_eq!(st.n_errors, 1);
    assert_eq!(st.errors[0].path, pb(&locked));
    assert_eq!(s_.tree().root().size, 6110);
}
