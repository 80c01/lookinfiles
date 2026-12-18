//! The folder a remote machine's files are seen at, and the cleanup of
//! the sshfs mounts of earlier versions (explorer/remote_mounts.rs)

use crate::glib::{self, cstr, cstring, strdup, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

const MOUNTS_FILE: &str = "/proc/self/mounts";
const SEP: &[u8] = if cfg!(windows) { b"\\" } else { b"/" };

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
}

/// g_build_filename(dir, name) as bytes, dir freed (NULL: None)
unsafe fn build_in(dir: *mut c_char, name: &[u8]) -> Option<Vec<u8>> {
    if dir.is_null() {
        return None;
    }
    let n = cstring(name);
    let path = glib::take(g_build_filename(dir, n.as_ptr(), std::ptr::null::<c_char>()));
    glib::g_free(dir.cast());
    path
}

/// path, created (0700), as a new C string; NULL when it cannot be
fn created(path: Option<Vec<u8>>) -> *mut c_char {
    let Some(path) = path else { return null_mut() };
    let c = cstring(&path);
    // SAFETY: a C string
    if unsafe { g_mkdir_with_parents(c.as_ptr(), 0o700) } != 0 {
        return null_mut();
    }
    strdup(&path)
}

pub extern "C" fn remote_mounts_root() -> *mut c_char {
    // SAFETY: a new string or NULL, freed by build_in()
    created(unsafe { build_in(crate::core::app_paths::app_runtime_path().map_or(std::ptr::null_mut(), |p| crate::glib::strdup(&crate::glib::path_bytes(&p))), b"remotes") })
}

/// # Safety
/// `machine_id` is NULL or a C string.
pub unsafe extern "C" fn remote_mounts_dir(machine_id: *const c_char) -> *mut c_char {
    let Some(id) = cstr(machine_id).filter(|i| !i.is_empty()) else { return null_mut() };
    created(build_in(remote_mounts_root(), id))
}

/// A field of /proc/self/mounts with its octal escapes (\040 for a space) decoded
fn decode_field(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        let digit = |k: usize, max: u8| field.get(i + k).is_some_and(|c| (b'0'..=max).contains(c));
        if field[i] == b'\\' && digit(1, b'3') && digit(2, b'7') && digit(3, b'7') {
            out.push(((field[i + 1] - b'0') << 6) | ((field[i + 2] - b'0') << 3) | (field[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(field[i]);
            i += 1;
        }
    }
    out
}

/// Mount points of the sshfs mounts of mounts_text inside root
pub fn parse(mounts_text: &[u8], root: &[u8]) -> Vec<Vec<u8>> {
    if root.is_empty() {
        return Vec::new();
    }
    let prefix = if root.ends_with(SEP) { root.to_vec() } else { [root, SEP].concat() };
    let mut found = Vec::new();
    for line in mounts_text.split(|&c| c == b'\n') {
        let fields: Vec<&[u8]> = line.splitn(4, |&c| c == b' ' || c == b'\t').collect();
        if fields.len() >= 3 && fields[2] == b"fuse.sshfs" {
            let point = decode_field(fields[1]);
            if point.len() > prefix.len() && point.starts_with(&prefix) {
                found.push(point);
            }
        }
    }
    found
}

/// # Safety
/// `mounts_text` and `root` are NULL or C strings.
pub unsafe extern "C" fn remote_mounts_parse(mounts_text: *const c_char, root: *const c_char) -> *mut GPtrArray {
    let found = match (cstr(mounts_text), cstr(root)) {
        (Some(text), Some(root)) => parse(text, root),
        _ => Vec::new(),
    };
    let items: Vec<*mut c_char> = found.iter().map(|p| strdup(p)).collect();
    glib::ptr_array_from(&items, glib::g_free)
}

/// sshfs mount points under root, now
fn mounted_under(root: &[u8]) -> Vec<Vec<u8>> {
    let text = std::fs::read(MOUNTS_FILE).unwrap_or_default();
    parse(glib::until_nul(&text), root)
}

fn is_mounted(path: &[u8]) -> bool {
    mounted_under(&glib::dirname(path)).iter().any(|p| p == path)
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn remote_mounts_is_mounted(path: *const c_char) -> Gboolean {
    cstr(path).is_some_and(is_mounted) as Gboolean
}

fn owner_file(path: &[u8]) -> std::path::PathBuf {
    glib::path_from_bytes(&[path, b".owner"].concat())
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn remote_mounts_claim(path: *const c_char) {
    if cfg!(unix) {
        if let Some(path) = cstr(path) {
            let _ = std::fs::write(owner_file(path), format!("{}\n", std::process::id()));
        }
    }
}

fn owner(path: &[u8]) -> c_int {
    match std::fs::read(owner_file(path)) {
        Ok(text) => {
            let v = glib::ascii_strtoll(glib::until_nul(&text)).0;
            if v > 0 && v <= c_int::MAX as i64 {
                v as c_int
            } else {
                0
            }
        }
        Err(_) => 0,
    }
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn remote_mounts_owner(path: *const c_char) -> c_int {
    cstr(path).map_or(0, owner)
}

/// Run an unmount command quietly; TRUE when it succeeded
fn run_quiet(argv: &[&[u8]]) -> bool {
    use std::process::{Command, Stdio};
    let arg = |a: &[u8]| glib::path_from_bytes(a).into_os_string();
    Command::new(arg(argv[0]))
        .args(argv[1..].iter().map(|a| arg(a)))
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn unmount(path: &[u8]) -> bool {
    if is_mounted(path) {
        let tries: [&[&[u8]]; 5] = [
            &[b"fusermount3", b"-u", path],
            &[b"fusermount", b"-u", path],
            &[b"umount", path],
            // Busy (a shell inside it): detach now, the kernel frees it later
            &[b"fusermount3", b"-uz", path],
            &[b"fusermount", b"-uz", path],
        ];
        for t in tries {
            if !is_mounted(path) {
                break;
            }
            run_quiet(t);
        }
        if is_mounted(path) {
            return false;
        }
    }
    let _ = std::fs::remove_file(owner_file(path));
    let _ = std::fs::remove_dir(glib::path_from_bytes(path)); // only when empty: never deletes anything else
    true
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn remote_mounts_unmount(path: *const c_char) -> Gboolean {
    cstr(path).map_or(true, unmount) as Gboolean
}

#[cfg(unix)]
fn process_alive(pid: c_int) -> bool {
    extern "C" {
        fn kill(pid: c_int, sig: c_int) -> c_int;
    }
    const EPERM: i32 = 1;
    // SAFETY: signal 0 only checks that the process exists
    pid > 0 && (unsafe { kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(EPERM))
}

/// Unmount the mounts under root; with owners, keep those of a running instance
fn cleanup_root(root: &[u8], owners: bool) -> c_uint {
    let mut count = 0;
    for point in mounted_under(root) {
        #[cfg(unix)]
        {
            let pid = if owners { owner(&point) } else { 0 };
            if pid != 0 && pid as u32 != std::process::id() && process_alive(pid) {
                continue;
            }
        }
        #[cfg(not(unix))]
        let _ = owners;
        if unmount(&point) {
            count += 1;
        }
    }
    count
}

pub extern "C" fn remote_mounts_cleanup_stale() -> c_uint {
    let mut count = 0;
    let root = remote_mounts_root();
    // SAFETY: NULL or a new string, freed here; the cache folder likewise
    unsafe {
        if let Some(r) = cstr(root) {
            count += cleanup_root(r, true);
        }
        glib::g_free(root.cast::<c_void>());
        let legacy = build_in(crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_cache_path())), b"remotes").unwrap_or_default();
        count += cleanup_root(&legacy, false);
    }
    count
}
