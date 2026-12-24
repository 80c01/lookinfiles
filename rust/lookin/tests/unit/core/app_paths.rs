//! app_paths: per-user directories named after the application.

use crate::support::{tmp_dir, Suite};
use lookin::core::app_paths::{app_cache_path, app_config_path, app_is_note, app_notes_path};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "app_paths",
    display: false,
    cases: &[
        ("dirs_use_app_name", dirs_use_app_name),
        ("runtime_dir_xdg", runtime_dir_xdg),
        ("runtime_dir_fallback", runtime_dir_fallback),
        ("runtime_dir_unsafe", runtime_dir_unsafe),
        ("notes", notes),
    ],
    ..Suite::BASE
};

fn base_name(p: &str) -> String {
    Path::new(p).file_name().unwrap().to_str().unwrap().to_string()
}

fn runtime_dir_for(xdg: Option<&str>, tmp: &str) -> Option<String> {
    let dir = lookin::core::app_paths::runtime_dir_for(xdg.map(Path::new), Some(Path::new(tmp)));
    dir.map(|d| d.to_str().unwrap().to_string())
}

fn uid() -> u32 {
    // SAFETY: no arguments
    unsafe { libc::getuid() }
}

fn dirs_use_app_name() {
    let (cfg, cache) = (app_config_path(), app_cache_path());
    let (cfg, cache) = (cfg.to_str().unwrap(), cache.to_str().unwrap());
    assert_eq!(base_name(cfg), "lookinfiles");
    assert_eq!(base_name(cache), "lookinfiles");
}

/// $XDG_RUNTIME_DIR set: a private lookinfiles folder inside it
fn runtime_dir_xdg() {
    let base = tmp_dir("app_paths_XXXXXX");
    let dir = runtime_dir_for(Some(base.to_str().unwrap()), "/nonexistent");
    let want = base.join("lookinfiles");
    assert_eq!(dir.as_deref(), Some(want.to_str().unwrap()));
    let st = std::fs::symlink_metadata(dir.as_ref().unwrap()).unwrap();
    assert!(st.is_dir());
    assert_eq!(st.permissions().mode() & 0o77, 0);
    std::fs::remove_dir(dir.unwrap()).unwrap();
    std::fs::remove_dir(&base).unwrap();
}

/// Unset (or relative): lookinfiles-<uid> in the temporary folder, never the cache
fn runtime_dir_fallback() {
    let tmp = tmp_dir("app_paths_XXXXXX");
    let want = tmp.join(format!("lookinfiles-{}", uid()));
    let t = tmp.to_str().unwrap();
    assert_eq!(runtime_dir_for(None, t).as_deref(), Some(want.to_str().unwrap()));
    assert_eq!(runtime_dir_for(Some("relative/run"), t).as_deref(), Some(want.to_str().unwrap()));
    std::fs::remove_dir(&want).unwrap();
    std::fs::remove_dir(&tmp).unwrap();
}

/// Only the files inside the folder of the notes are notes
fn notes() {
    let root = app_notes_path().to_str().unwrap().to_string();
    assert!(app_is_note(format!("{root}/General/a.md").as_bytes()));
    assert!(!app_is_note(root.as_bytes()));
    assert!(!app_is_note(format!("{root}-old/a.md").as_bytes()));
    assert!(!app_is_note(app_config_path().join("vimrc").to_str().unwrap().as_bytes()));
}

/// A fallback folder that is a symlink or open to others is refused
fn runtime_dir_unsafe() {
    let tmp = tmp_dir("app_paths_XXXXXX");
    let path = tmp.join(format!("lookinfiles-{}", uid()));
    let target = tmp.join("elsewhere");
    let mkdir = |p: &Path| std::fs::DirBuilder::new().mode(0o700).create(p);
    use std::os::unix::fs::DirBuilderExt;
    mkdir(&target).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(runtime_dir_for(None, tmp.to_str().unwrap()).is_none());
    std::fs::remove_file(&path).unwrap();
    mkdir(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(runtime_dir_for(None, tmp.to_str().unwrap()).is_none());
    std::fs::remove_dir(&path).unwrap();
    std::fs::remove_dir(&target).unwrap();
    std::fs::remove_dir(&tmp).unwrap();
}
