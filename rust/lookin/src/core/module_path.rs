//! Where the optional modules loaded at run time are (core/module_path.rs)

#![forbid(unsafe_code)]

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

/// The directory of the running program (Linux: /proc/self/exe)
pub fn exe_dir() -> Option<PathBuf> {
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    Some(exe.parent().unwrap_or(Path::new(".")).to_path_buf())
}
