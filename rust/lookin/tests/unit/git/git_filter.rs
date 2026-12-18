//! git_filter: a disk scan of the files of the repository only, or of the
//! ignored files only.

use crate::support::git_repo_fixture::{drop_repo, make_repo, tmp_dir};
use crate::support::{borrowed, cstr, Suite};
use lookin::core::disk_scan::{disk_scan_free, disk_scan_new, disk_scan_root, disk_scan_run, DiskFile, DiskNode, DiskScan};
use lookin::git::git_filter::{git_filter_apply, git_filter_free, git_filter_new, GitFilter};
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "git_filter",
    display: false,
    cases: &[("repo_files", repo_files), ("ignored_files", ignored_files), ("inside", inside), ("none", none)],
    init: Some(make_repo),
    fini: Some(drop_repo),
};

// GitFilterMode (src/git/git_filter.h)
const GIT_FILTER_NONE: c_int = 0;
const GIT_FILTER_REPO: c_int = 1;
const GIT_FILTER_IGNORED: c_int = 2;

fn child_named(node: *mut DiskNode, name: &str) -> *mut DiskNode {
    // SAFETY: node is NULL or a node of a live scan
    unsafe {
        if node.is_null() || (*node).children.is_null() {
            return null_mut();
        }
        let a = (*node).children;
        for i in 0..(*a).len as usize {
            let c = *(*a).pdata.add(i) as *mut DiskNode;
            if borrowed((*c).name) == Some(name) {
                return c;
            }
        }
    }
    null_mut()
}

fn has_file(node: *mut DiskNode, name: &str) -> bool {
    // SAFETY: node is NULL or a node of a live scan
    unsafe {
        if node.is_null() || (*node).files.is_null() {
            return false;
        }
        let a = (*node).files;
        let files = std::slice::from_raw_parts((*a).data as *const DiskFile, (*a).len as usize);
        files.iter().any(|f| borrowed(f.name) == Some(name))
    }
}

fn filtered_scan(rel: &str, mode: c_int) -> (*mut DiskScan, *mut GitFilter) {
    let root = cstr(tmp_dir().join(rel).to_str().unwrap());
    // SAFETY: C strings; the scan and filter are the caller's
    unsafe {
        let f = git_filter_new(root.as_ptr(), mode, null_mut());
        assert!(!f.is_null());
        let scan = disk_scan_new(root.as_ptr(), 1);
        git_filter_apply(f, scan.cast());
        disk_scan_run(scan, null_mut());
        (scan, f)
    }
}

fn free(scan: *mut DiskScan, f: *mut GitFilter) {
    // SAFETY: the scan and filter of filtered_scan()
    unsafe {
        disk_scan_free(scan);
        git_filter_free(f);
    }
}

fn root_of(scan: *mut DiskScan) -> *mut DiskNode {
    // SAFETY: a live scan
    unsafe { disk_scan_root(scan) }
}

fn repo_files() {
    let (scan, f) = filtered_scan("repo", GIT_FILTER_REPO);
    let root = root_of(scan);
    let src = child_named(root, "src");
    assert!(has_file(root, ".gitignore"));
    assert!(has_file(src, "main.c") && has_file(src, "big.c") && has_file(src, "util.c"));
    assert!(!has_file(src, "main.o"));
    assert!(child_named(root, "build").is_null());
    assert!(child_named(root, ".git").is_null());
    // The nested repository whole, its history too
    let lib = child_named(child_named(root, "vendor"), "lib");
    assert!(!lib.is_null());
    assert!(has_file(lib, "a.txt"));
    assert!(!child_named(lib, ".git").is_null());
    // SAFETY: live nodes
    unsafe { assert_eq!((*root).size, 461 + (*lib).size) };
    free(scan, f);
}

fn ignored_files() {
    let (scan, f) = filtered_scan("repo", GIT_FILTER_IGNORED);
    let root = root_of(scan);
    // SAFETY: a live node
    unsafe {
        assert_eq!((*root).size, 1570);
        assert_eq!((*root).n_files, 3);
    }
    assert!(!child_named(child_named(root, "build"), "x").is_null());
    let src = child_named(root, "src");
    assert!(has_file(src, "main.o"));
    assert!(!has_file(src, "main.c"));
    assert!(child_named(root, ".git").is_null());
    assert!(child_named(child_named(root, "vendor"), "lib").is_null());
    free(scan, f);
}

fn inside() {
    let (scan, f) = filtered_scan("repo/src", GIT_FILTER_REPO);
    // SAFETY: a live node
    assert_eq!(unsafe { (*root_of(scan)).size }, 450);
    free(scan, f);
    let (scan, f) = filtered_scan("repo/src", GIT_FILTER_IGNORED);
    // SAFETY: a live node
    assert_eq!(unsafe { (*root_of(scan)).size }, 70);
    free(scan, f);
}

fn none() {
    let root = cstr(tmp_dir().join("repo").to_str().unwrap());
    // SAFETY: a C string; the cancellable is dropped at the end
    unsafe {
        assert!(git_filter_new(root.as_ptr(), GIT_FILTER_NONE, null_mut()).is_null());
        let cancel = gtk4::gio::ffi::g_cancellable_new();
        gtk4::gio::ffi::g_cancellable_cancel(cancel);
        assert!(git_filter_new(root.as_ptr(), GIT_FILTER_REPO, cancel.cast()).is_null());
        glib::gobject_ffi::g_object_unref(cancel.cast());
    }
}
