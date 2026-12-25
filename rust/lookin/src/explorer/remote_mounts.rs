//! The folder a remote machine's files are seen at, and the cleanup of
//! the sshfs mounts of earlier versions (explorer/remote_mounts.rs)

#![forbid(unsafe_code)]

use crate::core::app_paths::{app_cache_path, app_runtime_path};
use crate::glib::{self, path_bytes};
use std::ffi::c_int;

const MOUNTS_FILE: &str = "/proc/self/mounts";
const SEP: &[u8] = if cfg!(windows) { b"\\" } else { b"/" };

/// g_build_filename(dir, name): the separators between them collapsed
fn build_in(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let sep = |c: &u8| SEP.contains(c) || *c == b'/';
    let mut d = dir.len();
    while d > 1 && sep(&dir[d - 1]) {
        d -= 1;
    }
    let n = name.iter().position(|c| !sep(c)).unwrap_or(name.len());
    [&dir[..d], SEP, &name[n..]].concat()
}

/// path, created (0700) with its parents; None when it cannot be
fn created(path: Vec<u8>) -> Option<Vec<u8>> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(glib::path_from_bytes(&path)).ok()?;
    Some(path)
}

/// The folder the remote folders are seen in, created; None when it cannot be
pub fn remote_mounts_root() -> Option<Vec<u8>> {
    created(build_in(&path_bytes(&app_runtime_path()?), b"remotes"))
}

/// The folder of a machine, created; None for no id, or when it cannot be
pub fn remote_mounts_dir(machine_id: &[u8]) -> Option<Vec<u8>> {
    if machine_id.is_empty() {
        return None;
    }
    created(build_in(&remote_mounts_root()?, machine_id))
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
pub fn remote_mounts_parse(mounts_text: &[u8], root: &[u8]) -> Vec<Vec<u8>> {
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

/// sshfs mount points under root, now
fn mounted_under(root: &[u8]) -> Vec<Vec<u8>> {
    let text = std::fs::read(MOUNTS_FILE).unwrap_or_default();
    remote_mounts_parse(glib::until_nul(&text), root)
}

/// Whether an sshfs file system is mounted at path
pub fn remote_mounts_is_mounted(path: &[u8]) -> bool {
    mounted_under(&glib::dirname(path)).iter().any(|p| p == path)
}

fn owner_file(path: &[u8]) -> std::path::PathBuf {
    glib::path_from_bytes(&[path, b".owner"].concat())
}

/// Mark the mount at path as this process's
pub fn remote_mounts_claim(path: &[u8]) {
    if cfg!(unix) {
        let _ = std::fs::write(owner_file(path), format!("{}\n", std::process::id()));
    }
}

/// The process that claimed the mount at path, 0 for none
pub fn remote_mounts_owner(path: &[u8]) -> c_int {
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

/// Unmount path, then remove its owner file and the folder when empty;
/// false when it stays mounted
pub fn remote_mounts_unmount(path: &[u8]) -> bool {
    if remote_mounts_is_mounted(path) {
        let tries: [&[&[u8]]; 5] = [
            &[b"fusermount3", b"-u", path],
            &[b"fusermount", b"-u", path],
            &[b"umount", path],
            // Busy (a shell inside it): detach now, the kernel frees it later
            &[b"fusermount3", b"-uz", path],
            &[b"fusermount", b"-uz", path],
        ];
        for t in tries {
            if !remote_mounts_is_mounted(path) {
                break;
            }
            run_quiet(t);
        }
        if remote_mounts_is_mounted(path) {
            return false;
        }
    }
    let _ = std::fs::remove_file(owner_file(path));
    let _ = std::fs::remove_dir(glib::path_from_bytes(path)); // only when empty: never deletes anything else
    true
}

#[cfg(unix)]
fn process_alive(pid: c_int) -> bool {
    // no signal: only checks that the process exists
    pid > 0
        && matches!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
            Ok(()) | Err(nix::errno::Errno::EPERM)
        )
}

/// Unmount the mounts under root; with owners, keep those of a running instance
fn cleanup_root(root: &[u8], owners: bool) -> u32 {
    let mut count = 0;
    for point in mounted_under(root) {
        #[cfg(unix)]
        {
            let pid = if owners { remote_mounts_owner(&point) } else { 0 };
            if pid != 0 && pid as u32 != std::process::id() && process_alive(pid) {
                continue;
            }
        }
        #[cfg(not(unix))]
        let _ = owners;
        if remote_mounts_unmount(&point) {
            count += 1;
        }
    }
    count
}

/// Unmount the mounts a crashed session left (the sshfs mounts of earlier
/// versions); the number unmounted
pub fn remote_mounts_cleanup_stale() -> u32 {
    let mut count = 0;
    if let Some(r) = remote_mounts_root() {
        count += cleanup_root(&r, true);
    }
    let legacy = build_in(&path_bytes(&app_cache_path()), b"remotes");
    count + cleanup_root(&legacy, false)
}
