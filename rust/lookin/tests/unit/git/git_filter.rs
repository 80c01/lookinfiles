//! git_filter: a disk scan of the files of the repository only, or of the
//! ignored files only.

use crate::support::git_repo_fixture::{drop_repo, make_repo, tmp_dir};
use crate::support::Suite;
use lookin::core::disk_scan::{DiskNode, DiskScan};
use lookin::git::git_filter::{git_filter_apply, GitFilter};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "git_filter",
    display: false,
    cases: &[("repo_files", repo_files), ("ignored_files", ignored_files), ("inside", inside), ("none", none)],
    init: Some(make_repo),
    fini: Some(drop_repo),
};

// GitFilterMode (git/git_filter.rs)
use lookin::git::git_filter::{GIT_FILTER_IGNORED, GIT_FILTER_NONE, GIT_FILTER_REPO};

/// The folder at names below the root
fn child<'a>(scan: &'a DiskScan, names: &[&str]) -> Option<&'a DiskNode> {
    let path = names.iter().fold(scan.root_path().to_vec(), |p, n| [&p[..], b"/", n.as_bytes()].concat());
    scan.find(&path).map(|id| scan.tree().node(id))
}

/// The folder at names is there and lists the file
fn has_file(scan: &DiskScan, names: &[&str], file: &str) -> bool {
    child(scan, names).is_some_and(|n| n.files.iter().any(|f| f.name == file.as_bytes()))
}

fn filtered_scan(rel: &str, mode: c_int) -> DiskScan {
    let root = tmp_dir().join(rel).to_str().unwrap().to_owned();
    let mut scan = DiskScan::new(root.as_bytes(), true);
    git_filter_apply(GitFilter::new(root.as_bytes(), mode, None).expect("a filter"), &mut scan);
    scan.run(None);
    scan
}

fn repo_files() {
    let scan = filtered_scan("repo", GIT_FILTER_REPO);
    assert!(has_file(&scan, &[], ".gitignore"));
    assert!(["main.c", "big.c", "util.c"].iter().all(|f| has_file(&scan, &["src"], f)));
    assert!(!has_file(&scan, &["src"], "main.o"));
    assert!(child(&scan, &["build"]).is_none());
    assert!(child(&scan, &[".git"]).is_none());
    // The nested repository whole, its history too
    let lib = child(&scan, &["vendor", "lib"]).expect("the nested repository");
    assert!(has_file(&scan, &["vendor", "lib"], "a.txt"));
    assert!(child(&scan, &["vendor", "lib", ".git"]).is_some());
    assert_eq!(scan.tree().root().size, 461 + lib.size);
}

fn ignored_files() {
    let scan = filtered_scan("repo", GIT_FILTER_IGNORED);
    assert_eq!(scan.tree().root().size, 1570);
    assert_eq!(scan.tree().root().n_files, 3);
    assert!(child(&scan, &["build", "x"]).is_some());
    assert!(has_file(&scan, &["src"], "main.o"));
    assert!(!has_file(&scan, &["src"], "main.c"));
    assert!(child(&scan, &[".git"]).is_none());
    assert!(child(&scan, &["vendor", "lib"]).is_none());
}

fn inside() {
    assert_eq!(filtered_scan("repo/src", GIT_FILTER_REPO).tree().root().size, 450);
    assert_eq!(filtered_scan("repo/src", GIT_FILTER_IGNORED).tree().root().size, 70);
}

fn none() {
    let root = tmp_dir().join("repo").to_str().unwrap().to_owned();
    assert!(GitFilter::new(root.as_bytes(), GIT_FILTER_NONE, None).is_none());
    let cancel = gtk4::gio::Cancellable::new();
    gtk4::prelude::CancellableExt::cancel(&cancel);
    assert!(GitFilter::new(root.as_bytes(), GIT_FILTER_REPO, Some(&cancel)).is_none());
}
