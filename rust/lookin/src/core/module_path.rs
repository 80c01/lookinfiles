//! Where the optional modules loaded at run time are (src/core/module_path.h)

use crate::glib::{cstr, path_bytes, path_from_bytes, strdup};
use std::ffi::c_char;
use std::path::{Path, PathBuf};

/// The first of the candidate paths of file that is a regular file
pub fn find(exe_dir: Option<&Path>, fallback_dir: Option<&Path>, file: &Path) -> Option<PathBuf> {
    if file.as_os_str().is_empty() {
        return None;
    }
    let mut candidates = Vec::new();
    if let Some(env) = std::env::var_os("LOOKINFILES_MODULEDIR").filter(|e| !e.is_empty()) {
        candidates.push(Path::new(&env).join(file));
    }
    if let Some(dir) = exe_dir {
        candidates.push(dir.join(file));
        candidates.push(dir.join("build").join(file));
        candidates.push(dir.join("..").join("lib").join("lookinfiles").join(file));
    }
    if let Some(dir) = fallback_dir {
        candidates.push(dir.join(file));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn module_path_find(exe_dir: *const c_char, fallback_dir: *const c_char, file: *const c_char) -> *mut c_char {
    let Some(file) = cstr(file) else { return std::ptr::null_mut() };
    let exe_dir = cstr(exe_dir).map(path_from_bytes);
    let fallback_dir = cstr(fallback_dir).map(path_from_bytes);
    match find(exe_dir.as_deref(), fallback_dir.as_deref(), &path_from_bytes(file)) {
        Some(p) => strdup(&path_bytes(&p)),
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn module_path_exe_dir() -> *mut c_char {
    match std::fs::read_link("/proc/self/exe") {
        Ok(exe) => strdup(&path_bytes(exe.parent().unwrap_or(Path::new(".")))),
        Err(_) => std::ptr::null_mut(),
    }
}
