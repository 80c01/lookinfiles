//! A git repository to scan for the suites of git_space and git_filter:
//! made with git2 in a temporary folder (no git program needed) (the old
//! tests/git_repo_fixture.h).

use lookin::core::disk_scan::DiskScan;
use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    static TMP: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The temporary folder of the repository (make_repo())
pub fn tmp_dir() -> PathBuf {
    TMP.with_borrow(|t| t.clone().expect("make_repo() first"))
}

/// rel (under the temporary folder) made of size 'x' bytes, folders made
pub fn put(rel: &str, size: usize) {
    let full = tmp_dir().join(rel);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, vec![b'x'; size]).unwrap();
}

pub fn put_text(rel: &str, text: &str) {
    std::fs::write(tmp_dir().join(rel), text).unwrap();
}

fn repo_init(rel: &str) -> git2::Repository {
    git2::Repository::init(tmp_dir().join(rel)).unwrap()
}

fn repo_add(repo: &git2::Repository, rel: &str) {
    let mut index = repo.index().unwrap();
    index.add_path(std::path::Path::new(rel)).unwrap();
    index.write().unwrap();
}

/// repo/: .gitignore (11) src/main.c (100) src/big.c (300) tracked,
/// src/util.c (50) untracked, src/main.o (70) build/out.bin (1000)
/// build/x/y.bin (500) ignored, vendor/lib/ a repository of its own
pub fn make_repo() {
    TMP.set(Some(super::tmp_dir("git-space-XXXXXX")));
    let repo = repo_init("repo");
    put_text("repo/.gitignore", "build/\n*.o\n");
    put("repo/src/main.c", 100);
    put("repo/src/big.c", 300);
    repo_add(&repo, ".gitignore");
    repo_add(&repo, "src/main.c");
    repo_add(&repo, "src/big.c");
    put("repo/src/util.c", 50);
    put("repo/src/main.o", 70);
    put("repo/build/out.bin", 1000);
    put("repo/build/x/y.bin", 500);
    drop(repo);
    let lib = repo_init("repo/vendor/lib");
    put("repo/vendor/lib/a.txt", 40);
    drop(lib);
}

/// A scan of rel run, the paths excluded under it left out
pub fn scan_of(rel: &str, excluded: &[&str]) -> DiskScan {
    let root = tmp_dir().join(rel);
    let mut scan = DiskScan::new(root.to_str().unwrap().as_bytes(), true);
    for e in excluded {
        scan.exclude(root.join(e).to_str().unwrap().as_bytes());
    }
    scan.run(None);
    scan
}

pub fn drop_repo() {
    if let Some(t) = TMP.take() {
        let _ = std::fs::remove_dir_all(t);
    }
}
