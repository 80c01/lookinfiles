//! Application name and its per-user directories (src/core/app_paths.h)

use crate::glib::{path_bytes, strdup};
use gtk4::glib;
use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};

pub const APP_NAME: &CStr = c"LookinFiles";

/// Application ID: names the .desktop file, the metainfo and the icon (data/)
pub const APP_ID: &CStr = c"io.github._80c01.LookinFiles";

/// APP_DIR_NAME
pub const APP_DIR_NAME: &str = "lookinfiles";

/// ~/.config/lookinfiles ($XDG_CONFIG_HOME honoured), not created
pub fn app_config_path() -> PathBuf {
    glib::user_config_dir().join(APP_DIR_NAME)
}

/// The folder of the notes, not created
pub fn app_notes_path() -> PathBuf {
    app_config_path().join("notes")
}

/// Whether path is a file of the notes: the only files the editor saves by
/// itself
pub fn app_is_note(path: &[u8]) -> bool {
    path.strip_prefix(&*path_bytes(&app_notes_path()))
        .is_some_and(|rest| rest.starts_with(b"/") || rest.starts_with(b"\\"))
}

/// ~/.cache/lookinfiles ($XDG_CACHE_HOME honoured), not created
pub fn app_cache_path() -> PathBuf {
    glib::user_cache_dir().join(APP_DIR_NAME)
}

/// app_cache_path() for web_engine_win.c (the C of the WebView2 engine)
#[no_mangle]
pub extern "C" fn app_cache_dir() -> *mut c_char {
    strdup(&path_bytes(&app_cache_path()))
}

#[cfg(unix)]
fn getuid() -> u32 {
    nix::unistd::getuid().as_raw()
}

/// dir exists (created 0700 if missing), is a real directory, ours, and
/// closed to the other users
#[cfg(unix)]
fn private_dir(dir: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(dir) {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return false;
        }
    }
    let uid = getuid();
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}

/// The runtime directory from $XDG_RUNTIME_DIR (None: unset) and the
/// temporary directory; None when it cannot be made private
#[cfg(unix)]
pub fn runtime_dir_for(xdg_runtime_dir: Option<&Path>, tmp_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = match (xdg_runtime_dir, tmp_dir) {
        (Some(x), _) if x.is_absolute() && x.is_dir() => x.join(APP_DIR_NAME),
        // Not g_get_user_runtime_dir(): its fallback is the cache directory
        (_, Some(t)) if t.is_absolute() => t.join(format!("{APP_DIR_NAME}-{}", getuid())),
        _ => return None,
    };
    private_dir(&dir).then_some(dir)
}

#[cfg(not(unix))]
pub fn runtime_dir_for(_xdg_runtime_dir: Option<&Path>, _tmp_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = glib::user_runtime_dir().join(APP_DIR_NAME);
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

/// Per-session directory for live state such as mount points, never
/// cleaned by cache cleaners: $XDG_RUNTIME_DIR/lookinfiles, or
/// <tmp>/lookinfiles-<uid> without $XDG_RUNTIME_DIR. Created 0700; None
/// when it cannot be made private (not ours, a symlink, open to others)
pub fn app_runtime_path() -> Option<PathBuf> {
    let x = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    runtime_dir_for(x.as_deref(), Some(&glib::tmp_dir()))
}
