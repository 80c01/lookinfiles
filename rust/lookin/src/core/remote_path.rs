//! Paths of connected remote machines as "<machine>:<remote path>"
//! (core/remote_path.rs): the map functions are pure, the others look
//! at the connected machines of app.

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_is_remote;
use crate::explorer::remote_store::{active_machine, remote_machines, MachineRef, RemoteMachine};
use crate::core::ssh_session::SshTarget;
use crate::glib::{self as g, cstr, Gboolean, FALSE, TRUE};
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_uint, CStr};
use std::ptr::null_mut;

/// The remote folder mounted, without a trailing '/' ("~" for the home
/// directory, "/" for the root)
fn norm_root(root: Option<&[u8]>) -> Vec<u8> {
    match root {
        None | Some(b"") | Some(b"~") | Some(b"~/") => b"~".to_vec(),
        Some(r) => {
            let mut n = r.len();
            while n > 1 && r[n - 1] == b'/' {
                n -= 1;
            }
            r[..n].to_vec()
        }
    }
}

/// A local path as compared with a mount: on Windows '\\' is a separator too
/// (g_build_filename() makes them), so it becomes '/', and what follows the
/// mount is then the remote path, with '/' (as vfs.c does)
fn sep_key(path: &[u8]) -> Vec<u8> {
    if cfg!(windows) {
        path.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect()
    } else {
        path.to_vec()
    }
}

/// Length of mount without its trailing '/'
fn mount_len(mount: &[u8]) -> usize {
    let mut n = mount.len();
    while n > 1 && mount[n - 1] == b'/' {
        n -= 1;
    }
    n
}

/// path is mount (n bytes) or under it
fn under_mount(path: &[u8], mount: &[u8], n: usize) -> bool {
    path.len() >= n && path[..n] == mount[..n] && (path.len() == n || path[n] == b'/')
}

/// remote_path_map_to_display() on paths with '/' only
fn map_to_display(path: &[u8], mount: &[u8], name: &[u8], root: Option<&[u8]>) -> Option<Vec<u8>> {
    let n = mount_len(mount);
    if !under_mount(path, mount, n) {
        return None;
    }
    let mut rest = &path[n..];
    while rest.len() >= 2 && rest[0] == b'/' && rest[1] == b'/' {
        rest = &rest[1..];
    }
    let r = norm_root(root);
    let mut out = name.to_vec();
    out.push(b':');
    out.extend_from_slice(&r);
    if rest.is_empty() || rest == b"/" {
    } else if r.ends_with(b"/") {
        out.extend_from_slice(&rest[1..]);
    } else {
        out.extend_from_slice(rest);
    }
    Some(out)
}

fn map_to(path: Option<&[u8]>, mount: Option<&[u8]>, name: Option<&[u8]>, root: Option<&[u8]>) -> Option<Vec<u8>> {
    let (path, mount, name) = (path?, mount?, name?);
    if mount.is_empty() {
        return None;
    }
    map_to_display(&sep_key(path), &sep_key(mount), name, root)
}

/// "<name>:<root><rest>" for a path at or under mount, NULL for a path
/// outside it
///
/// # Safety
/// The strings NULL or C strings.
pub unsafe extern "C" fn remote_path_map_to_display(path: *const c_char, mount: *const c_char, name: *const c_char,
                                                    root: *const c_char) -> *mut c_char {
    map_to(cstr(path), cstr(mount), cstr(name), cstr(root)).map_or(null_mut(), |v| g::strdup(&v))
}

/// The local path of text under mount: Err(()) when text does not name
/// the machine, Ok(None) outside the mounted folder
unsafe fn map_from(text: &[u8], mount: &[u8], name: &[u8], root: Option<&[u8]>) -> Result<Option<Vec<u8>>, ()> {
    let t = g::strip(text);
    if !t.starts_with(name) || t.get(name.len()) != Some(&b':') {
        return Err(());
    }
    let after = &t[name.len() + 1..];
    let r = norm_root(root);
    let rel: Option<&[u8]> = if after.is_empty() || after == &r[..] {
        Some(b"")
    } else if r == b"/" && after[0] == b'/' {
        Some(&after[1..])
    } else if after.starts_with(&r) && after.get(r.len()) == Some(&b'/') {
        Some(&after[r.len() + 1..])
    } else if after[0] != b'/' && after[0] != b'~' {
        Some(after)
    } else {
        None
    };
    let Some(rel) = rel else { return Ok(None) };
    let m = &mount[..mount_len(mount)];
    let local = if rel.is_empty() {
        m.to_vec()
    } else {
        let relc = g::cstring(rel);
        let mc = g::cstring(m);
        g::take(gffi::g_canonicalize_filename(relc.as_ptr(), mc.as_ptr())).unwrap_or_default()
    };
    let local_key = sep_key(&local);
    let m_key = sep_key(m);
    if under_mount(&local_key, &m_key, mount_len(&m_key)) {
        Ok(Some(local))
    } else {
        Ok(None) // "..": out of the mounted folder
    }
}

/// Local path under mount of the text "<name>:<remote path>". FALSE when
/// the text does not start with "<name>:"; TRUE with *out_local NULL when
/// the remote path is outside the mounted folder.
///
/// # Safety
/// The strings NULL or C strings, `out_local` NULL or writable.
pub unsafe extern "C" fn remote_path_map_from_display(text: *const c_char, mount: *const c_char, name: *const c_char,
                                                      root: *const c_char, out_local: *mut *mut c_char) -> Gboolean {
    if !out_local.is_null() {
        *out_local = null_mut();
    }
    let (Some(text), Some(mount), Some(name)) = (cstr(text), cstr(mount), cstr(name)) else { return FALSE };
    if mount.is_empty() || name.is_empty() {
        return FALSE;
    }
    match map_from(text, mount, name, cstr(root)) {
        Err(()) => FALSE,
        Ok(local) => {
            if let (Some(local), false) = (local, out_local.is_null()) {
                *out_local = g::strdup(&local);
            }
            TRUE
        }
    }
}

/// The connected machines of app
fn connected(app: *mut AppData) -> Vec<MachineRef> {
    remote_machines(app).into_iter().filter(|m| m.borrow().is_connected).collect()
}

/// The mounts of a machine: (local, root)
fn mounts(m: &RemoteMachine) -> Vec<(Vec<u8>, Option<Vec<u8>>)> {
    m.mounts()
}

/// path written "<machine>:<remote path>" when it is under the mount of a
/// connected machine, else a copy of path. Caller frees.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn remote_path_display(app: *mut AppData, path: *const c_char) -> *mut c_char {
    let Some(p) = cstr(path) else { return null_mut() };
    for rm in connected(app) {
        let m = rm.borrow();
        let label = m.label();
        for (local, root) in mounts(&m) {
            if let Some(shown) = map_to(Some(p), Some(&local), label.as_deref(), root.as_deref()) {
                return g::strdup(&shown);
            }
        }
    }
    gffi::g_strdup(path)
}

/// The connected machine path is on, at one of its mounts or below: the
/// machine, whether path is the mount, the mount's index
unsafe fn machine_of(app: *mut AppData, path: *const c_char) -> Option<(MachineRef, bool, c_uint)> {
    let p = sep_key(cstr(path)?);
    for rm in connected(app) {
        let ms = mounts(&rm.borrow());
        for (i, (local, _)) in ms.into_iter().enumerate() {
            let m = sep_key(&local);
            let n = mount_len(&m);
            if under_mount(&p, &m, n) {
                let mut rest = &p[n..];
                while rest.first() == Some(&b'/') {
                    rest = &rest[1..];
                }
                return Some((rm, rest.is_empty(), i as c_uint));
            }
        }
    }
    None
}

/// The name a folder or file is shown with: its base name, or the machine's
/// name for the folder a machine is mounted at. Caller frees.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn remote_path_display_name(app: *mut AppData, path: *const c_char) -> *mut c_char {
    if path.is_null() {
        return null_mut();
    }
    match machine_of(app, path) {
        Some((rm, true, 0)) => rm.borrow().label().map_or(null_mut(), |l| g::strdup(&l)),
        Some((rm, true, index)) => {
            let disk = mounts(&rm.borrow()).into_iter().nth(index as usize).and_then(|(_, root)| root);
            let disk = disk.map(|d| g::cstring(&d));
            gffi::g_path_get_basename(disk.as_ref().map_or(std::ptr::null(), |d| d.as_ptr())) // a disk: "data" for /mnt/data
        }
        _ => gffi::g_path_get_basename(path),
    }
}

/// Where path is, as remote_path_display() writes it, "" for the folder of
/// a machine itself, NULL when path is not on a connected machine
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn remote_path_display_parent(app: *mut AppData, path: *const c_char) -> *mut c_char {
    let Some((_, root, index)) = machine_of(app, path) else { return null_mut() };
    if root && index == 0 {
        return g::strdup(b"");
    }
    let shown = remote_path_display(app, path);
    let s = CStr::from_ptr(shown).to_bytes();
    let slash = s.iter().rposition(|&c| c == b'/');
    let colon = s.iter().position(|&c| c == b':');
    match (slash, colon) {
        (Some(sl), Some(co)) if sl > co => {
            let cut = if sl == co + 1 { sl + 1 } else { sl }; // "server:/etc" -> "server:/"
            *shown.add(cut) = 0;
        }
        (_, Some(co)) => *shown.add(co + 1) = 0, // "server:~" -> "server:"
        _ => {}
    }
    shown
}

/// Where path is when it is under the mount of a connected machine: the ssh
/// target, the path on the machine and the machine's name. FALSE for a
/// local path.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string, the outputs
/// NULL or writable.
pub unsafe extern "C" fn remote_path_locate(app: *mut AppData, path: *const c_char, target: *mut SshTarget,
                                            remote: *mut *mut c_char, machine: *mut *mut c_char) -> Gboolean {
    if !remote.is_null() {
        *remote = null_mut();
    }
    if !machine.is_null() {
        *machine = null_mut();
    }
    let Some(p) = cstr(path) else { return FALSE };
    for rm in connected(app) {
        let m = rm.borrow();
        if m.host_bytes().is_none() {
            continue;
        }
        let Some(label) = m.label() else { continue };
        for (local, root) in mounts(&m) {
            let Some(shown) = map_to(Some(p), Some(&local), Some(&label), root.as_deref()) else { continue };
            if !target.is_null() {
                // the machine's strings, owned by the store
                *target = m.target();
            }
            if !remote.is_null() {
                *remote = g::strdup(&shown[label.len() + 1..]); // after "<name>:"
            }
            if !machine.is_null() {
                *machine = g::strdup(&label);
            }
            return TRUE;
        }
    }
    FALSE
}

/// The connected machine of the current workspace: its ssh target and
/// name. FALSE when the workspace is local.
///
/// # Safety
/// `app` NULL or the application, the outputs NULL or writable.
pub unsafe extern "C" fn remote_path_active(app: *mut AppData, target: *mut SshTarget, machine: *mut *mut c_char)
                                            -> Gboolean {
    if !machine.is_null() {
        *machine = null_mut();
    }
    let Some(rm) = active_machine(app) else { return FALSE };
    let m = rm.borrow();
    if !m.is_connected || m.host_bytes().is_none_or(|h| h.is_empty()) {
        return FALSE;
    }
    if !target.is_null() {
        // the machine's strings, owned by the store
        *target = m.target();
    }
    if !machine.is_null() {
        *machine = m.label().map_or(null_mut(), |l| g::strdup(&l));
    }
    TRUE
}

/// The local path of text written "<machine>:<remote path>" for a connected
/// machine; FALSE when text names no connected machine
///
/// # Safety
/// `app` NULL or the application, `text` NULL or a C string, `out_local`
/// NULL or writable.
pub unsafe extern "C" fn remote_path_parse(app: *mut AppData, text: *const c_char, out_local: *mut *mut c_char)
                                           -> Gboolean {
    if !out_local.is_null() {
        *out_local = null_mut();
    }
    for rm in connected(app) {
        // The machine is named: the first mount whose folder holds the path,
        // else TRUE with *out_local NULL (outside every mounted folder)
        let mut named = false;
        let (ms, label) = {
            let m = rm.borrow();
            (mounts(&m), m.label())
        };
        for (local, root) in ms {
            let (Some(t), Some(name)) = (cstr(text), label.as_deref()) else { continue };
            if local.is_empty() || name.is_empty() {
                continue;
            }
            if let Ok(found) = map_from(t, &local, name, root.as_deref()) {
                named = true;
                if let Some(found) = found {
                    if !out_local.is_null() {
                        *out_local = g::strdup(&found);
                    }
                    return TRUE;
                }
            }
        }
        if named {
            return TRUE;
        }
    }
    FALSE
}

/// TRUE (with message in the status bar) when path is on a remote machine
///
/// # Safety
/// `app` NULL or the application, `path` and `message` NULL or C strings.
pub unsafe extern "C" fn remote_path_refuse(app: *mut AppData, path: *const c_char, message: *const c_char) -> Gboolean {
    if path.is_null() || !vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        return FALSE;
    }
    app_notice(app, message, FALSE);
    TRUE
}
