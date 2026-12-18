//! Application name and its per-user directories (src/core/app_paths.h)

use crate::glib::{self, cstr, path_bytes, path_from_bytes, strdup};
use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};

pub const APP_NAME: &CStr = c"LookinFiles";

/// Application ID: names the .desktop file, the metainfo and the icon (data/)
pub const APP_ID: &CStr = c"io.github._80c01.LookinFiles";

/// APP_DIR_NAME
pub const APP_DIR_NAME: &str = "lookinfiles";

fn under(base: *const c_char) -> *mut c_char {
    let dir = path_from_bytes(&glib::static_str(base)).join(APP_DIR_NAME);
    strdup(&path_bytes(&dir))
}

#[no_mangle]
pub extern "C" fn app_config_dir() -> *mut c_char {
    // SAFETY: GLib getters without arguments
    under(unsafe { glib::g_get_user_config_dir() })
}

#[no_mangle]
pub extern "C" fn app_cache_dir() -> *mut c_char {
    // SAFETY: as above
    under(unsafe { glib::g_get_user_cache_dir() })
}

/// app_cache_dir() as a path
pub fn app_cache_path() -> std::path::PathBuf {
    gtk4::glib::user_cache_dir().join(APP_DIR_NAME)
}

#[cfg(unix)]
extern "C" {
    fn getuid() -> u32;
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
    // SAFETY: getuid() cannot fail
    let uid = unsafe { getuid() };
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
}

/// The runtime directory from $XDG_RUNTIME_DIR (None: unset) and the
/// temporary directory; None when it cannot be made private
#[cfg(unix)]
pub fn runtime_dir_for(xdg_runtime_dir: Option<&Path>, tmp_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = match (xdg_runtime_dir, tmp_dir) {
        (Some(x), _) if x.is_absolute() && x.is_dir() => x.join(APP_DIR_NAME),
        // Not g_get_user_runtime_dir(): its fallback is the cache directory
        // SAFETY: getuid() cannot fail
        (_, Some(t)) if t.is_absolute() => t.join(format!("{APP_DIR_NAME}-{}", unsafe { getuid() })),
        _ => return None,
    };
    private_dir(&dir).then_some(dir)
}

#[cfg(not(unix))]
pub fn runtime_dir_for(_xdg_runtime_dir: Option<&Path>, _tmp_dir: Option<&Path>) -> Option<PathBuf> {
    // SAFETY: a GLib getter without arguments
    let base = glib::static_str(unsafe { glib::g_get_user_runtime_dir() });
    let dir = path_from_bytes(&base).join(APP_DIR_NAME);
    let _ = std::fs::create_dir_all(&dir);
    Some(dir)
}

fn to_c(dir: Option<PathBuf>) -> *mut c_char {
    dir.map_or(std::ptr::null_mut(), |d| strdup(&path_bytes(&d)))
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn app_runtime_dir_for(xdg_runtime_dir: *const c_char, tmp_dir: *const c_char) -> *mut c_char {
    let x = cstr(xdg_runtime_dir).map(path_from_bytes);
    let t = cstr(tmp_dir).map(path_from_bytes);
    to_c(runtime_dir_for(x.as_deref(), t.as_deref()))
}

#[no_mangle]
pub extern "C" fn app_runtime_dir() -> *mut c_char {
    let x = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    // SAFETY: a GLib getter without arguments
    let t = path_from_bytes(&glib::static_str(unsafe { glib::g_get_tmp_dir() }));
    to_c(runtime_dir_for(x.as_deref(), Some(&t)))
}
