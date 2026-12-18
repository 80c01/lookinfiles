//! module_path: the module lookup.

use crate::support::{setenv, tmp_dir, unsetenv, Suite};
use lookin::core::module_path;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "module_path",
    display: false,
    cases: &[("order", order), ("exe_dir", exe_dir)],
    init: Some(init),
    fini: Some(fini),
};

const FILE_NAME: &str = "lookinfiles-test.so";

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    ROOT.set(Some(tmp_dir("test_module_path_XXXXXX")));
}

fn fini() {
    if let Some(root) = ROOT.take() {
        if std::fs::remove_dir_all(&root).is_err() {
            eprintln!("cannot remove {}", root.display());
        }
    }
}

fn root() -> PathBuf {
    ROOT.with_borrow(|r| r.clone().unwrap())
}

/// An empty file at root/rel/FILE_NAME; returns its path
fn touch(rel: &str) -> String {
    let dir = root().join(rel);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(FILE_NAME);
    std::fs::write(&path, "").unwrap();
    path.to_str().unwrap().to_string()
}

fn find(exe_dir: Option<&Path>, fallback_dir: Option<&Path>, file: Option<&str>) -> Option<String> {
    let found = module_path::find(exe_dir, fallback_dir, Path::new(file.unwrap_or_default()));
    found.map(|p| p.to_str().unwrap().to_string())
}

fn order() {
    unsetenv("LOOKINFILES_MODULEDIR");
    let bin = root().join("app").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fallback_dir = root().join("fallback");
    let (b, fd) = (Some(bin.as_path()), Some(fallback_dir.as_path()));

    // Nothing anywhere
    assert!(find(b, fd, Some(FILE_NAME)).is_none());
    assert!(find(None, None, Some(FILE_NAME)).is_none());
    assert!(find(b, fd, None).is_none());

    // Each candidate wins over the ones after it
    let fallback = touch("fallback");
    assert_eq!(find(b, fd, Some(FILE_NAME)), Some(fallback.clone()));

    let relocated = touch("app/lib/lookinfiles");
    let found = find(b, fd, Some(FILE_NAME));
    assert!(found.is_some());
    assert!(found.unwrap().ends_with(&format!("bin/../lib/lookinfiles/{FILE_NAME}")));

    let tree = touch("app/bin/build");
    assert_eq!(find(b, fd, Some(FILE_NAME)), Some(tree.clone()));

    let beside = touch("app/bin");
    assert_eq!(find(b, fd, Some(FILE_NAME)), Some(beside.clone()));

    let env_file = touch("env");
    let env_dir = root().join("env");
    setenv("LOOKINFILES_MODULEDIR", env_dir.to_str().unwrap());
    assert_eq!(find(b, fd, Some(FILE_NAME)), Some(env_file.clone()));
    unsetenv("LOOKINFILES_MODULEDIR");

    // Without the program's directory: the fallback
    assert_eq!(find(None, fd, Some(FILE_NAME)), Some(fallback.clone()));

    for f in [fallback, relocated, tree, beside, env_file] {
        let _ = std::fs::remove_file(f);
    }
}

fn exe_dir() {
    #[cfg(target_os = "linux")]
    {
        let dir = module_path::exe_dir();
        assert!(dir.is_some());
        assert!(Path::new(&dir.unwrap()).is_dir());
    }
}
