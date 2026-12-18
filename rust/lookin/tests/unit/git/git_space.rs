//! git_space: the room of a work tree in a disk scan (tracked, untracked,
//! ignored, history, nested repositories). Repositories are made with
//! libgit2 (no git program needed).

use crate::support::git_repo_fixture::{drop_repo, make_repo, put, scan_of, tmp_dir};
use crate::support::{borrowed, cstr, owned, Suite};
use lookin::core::disk_scan::{disk_scan_free, disk_scan_root, DiskNode, DiskScan};
use lookin::core::disk_scan::disk_scan_find;
use lookin::git::git_space::{git_space_compute, git_space_free, GitSpace, GitSpaceEntry};
use lookin::git::git_utils::find_git_root;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "git_space",
    display: false,
    cases: &[("top", top), ("inside", inside), ("excluded", excluded), ("not_a_repo", not_a_repo)],
    init: Some(make_repo),
    fini: Some(drop_repo),
};

fn base(e: &GitSpaceEntry) -> &'static str {
    // SAFETY: the path of a live entry
    let p = unsafe { borrowed(e.path) }.unwrap();
    p.rsplit('/').next().unwrap()
}

/// Entry i of an array of GitSpaceEntry
fn entry(a: *mut lookin::glib::GArray, i: usize) -> &'static GitSpaceEntry {
    // SAFETY: i < len of a live array
    unsafe { &*((*a).data as *const GitSpaceEntry).add(i) }
}

fn len(a: *mut lookin::glib::GArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*a).len }
}

fn compute(scan: *mut DiskScan) -> *mut GitSpace {
    // SAFETY: a scan that ran
    unsafe { git_space_compute(scan, null_mut()) }
}

fn find(scan: *mut DiskScan, path: &std::path::Path) -> *mut DiskNode {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a scan, a C string
    unsafe { disk_scan_find(scan, p.as_ptr()) }
}

fn free(sp: *mut GitSpace, scan: *mut DiskScan) {
    // SAFETY: the space and scan of the case
    unsafe {
        git_space_free(sp);
        disk_scan_free(scan);
    }
}

fn top() {
    let scan = scan_of("repo", &[]);
    let sp = compute(scan);
    assert!(!sp.is_null());
    // SAFETY: a live space and scan
    unsafe {
        let s = &*sp;
        assert!(s.inside == 0);
        assert_eq!(s.tracked.size, 411);
        assert_eq!(s.tracked.count, 3);
        assert_eq!(s.untracked.size, 50);
        assert_eq!(s.untracked.count, 1);
        assert_eq!(s.ignored.size, 1570);
        assert_eq!(s.ignored.count, 3);
        let history = find(scan, &tmp_dir().join("repo").join(".git"));
        assert!(!history.is_null());
        assert_eq!(s.history.size, (*history).size);
        assert!(s.history.size > 0);
        let nested = find(scan, &tmp_dir().join("repo").join("vendor").join("lib"));
        assert!(!nested.is_null());
        assert_eq!(s.nested.size, (*nested).size);
        assert!(s.nested.size >= 40);
        let root = disk_scan_root(scan);
        assert_eq!(s.tracked.size + s.untracked.size + s.ignored.size + s.history.size + s.nested.size, (*root).size);
        // The ignored folder, then the ignored file beside sources
        assert_eq!(len(s.ignored_top), 2);
        let e = entry(s.ignored_top, 0);
        assert_eq!(base(e), "build");
        assert!(e.dir != 0);
        assert_eq!(e.size, 1500);
        assert_eq!(e.count, 2);
        let e = entry(s.ignored_top, 1);
        assert_eq!(base(e), "main.o");
        assert!(e.dir == 0);
        assert_eq!(len(s.tracked_top), 3);
        assert_eq!(base(entry(s.tracked_top, 0)), "big.c");
        assert_eq!(base(entry(s.tracked_top, 1)), "main.c");
        assert_eq!(base(entry(s.tracked_top, 2)), ".gitignore");
    }
    free(sp, scan);
}

fn inside() {
    let scan = scan_of("repo/src", &[]);
    let sp = compute(scan);
    assert!(!sp.is_null());
    // SAFETY: a live space
    unsafe {
        let s = &*sp;
        assert!(s.inside != 0);
        assert_eq!(s.tracked.size, 400);
        assert_eq!(s.tracked.count, 2);
        assert_eq!(s.untracked.size, 50);
        assert_eq!(s.ignored.size, 70);
        assert_eq!(s.ignored.count, 1);
        assert_eq!(s.history.size, 0);
        assert_eq!(s.nested.size, 0);
        assert_eq!(len(s.ignored_top), 1);
    }
    free(sp, scan);
}

fn excluded() {
    let scan = scan_of("repo", &["build", "src/big.c"]);
    let sp = compute(scan);
    assert!(!sp.is_null());
    // SAFETY: a live space
    unsafe {
        let s = &*sp;
        assert_eq!(s.tracked.size, 111);
        assert_eq!(s.tracked.count, 2);
        assert_eq!(s.ignored.size, 70);
        assert_eq!(len(s.ignored_top), 1);
    }
    free(sp, scan);
}

fn not_a_repo() {
    put("plain/a.txt", 10);
    let plain = cstr(tmp_dir().join("plain").to_str().unwrap());
    // SAFETY: a C string; the result is handed over
    let top = unsafe { owned(find_git_root(plain.as_ptr())) };
    let scan = scan_of("plain", &[]);
    let sp = compute(scan);
    // The temporary folder may itself be in a repository on some machines
    if top.is_none() {
        assert!(sp.is_null());
    }
    free(sp, scan);
    // SAFETY: a cancelled cancellable, dropped at the end
    unsafe {
        let cancel = gtk4::gio::ffi::g_cancellable_new();
        gtk4::gio::ffi::g_cancellable_cancel(cancel);
        let scan = scan_of("repo", &[]);
        assert!(git_space_compute(scan, cancel.cast()).is_null());
        disk_scan_free(scan);
        glib::gobject_ffi::g_object_unref(cancel.cast());
    }
}
