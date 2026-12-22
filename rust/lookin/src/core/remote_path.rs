//! Paths of connected remote machines as "<machine>:<remote path>"
//! (core/remote_path.rs): the map functions are pure, the others look
//! at the connected machines of app.

use crate::core::app_events::notice;
use crate::core::app_types::{app_static, App, AppData};
use crate::core::ssh_session::SshTarget;
use crate::core::vfs::vfs_is_remote;
use crate::explorer::remote_store::{active_machine, remote_machines, MachineRef, RemoteMachine};
use crate::glib::{self as g, cstr, Gboolean, FALSE, TRUE};
use std::ffi::c_char;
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

/// map_to_display() on paths with '/' only
fn map_to_display_sep(path: &[u8], mount: &[u8], name: &[u8], root: Option<&[u8]>) -> Option<Vec<u8>> {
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

/// "<name>:<root><rest>" for a path at or under mount, None for a path
/// outside it (or an empty mount)
pub fn map_to_display(path: &[u8], mount: &[u8], name: &[u8], root: Option<&[u8]>) -> Option<Vec<u8>> {
    if mount.is_empty() {
        return None;
    }
    map_to_display_sep(&sep_key(path), &sep_key(mount), name, root)
}

/// The local path of text under mount: Err(()) when text does not name
/// the machine, Ok(None) outside the mounted folder
fn map_from(text: &[u8], mount: &[u8], name: &[u8], root: Option<&[u8]>) -> Result<Option<Vec<u8>>, ()> {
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
    let local = if rel.is_empty() { m.to_vec() } else { g::canonicalize_filename(rel, Some(m)) };
    let local_key = sep_key(&local);
    let m_key = sep_key(m);
    if under_mount(&local_key, &m_key, mount_len(&m_key)) {
        Ok(Some(local))
    } else {
        Ok(None) // "..": out of the mounted folder
    }
}

/// Local path under mount of the text "<name>:<remote path>": None when
/// the text does not start with "<name>:" (or mount or name is empty);
/// Some(None) when the remote path is outside the mounted folder
pub fn map_from_display(text: &[u8], mount: &[u8], name: &[u8], root: Option<&[u8]>) -> Option<Option<Vec<u8>>> {
    if mount.is_empty() || name.is_empty() {
        return None;
    }
    map_from(text, mount, name, root).ok()
}

/// The connected machines of app
fn connected(app: App) -> Vec<MachineRef> {
    remote_machines(app.as_raw()).into_iter().filter(|m| m.borrow().is_connected).collect()
}

/// path written "<machine>:<remote path>" when it is under the mount of a
/// connected machine, else path itself
pub fn display(app: *mut AppData, path: &[u8]) -> Vec<u8> {
    if app.is_null() {
        return path.to_vec();
    }
    for rm in connected(app_static(app)) {
        let m = rm.borrow();
        let Some(label) = m.label() else { continue };
        for (local, root) in m.mounts() {
            if let Some(shown) = map_to_display(path, &local, &label, root.as_deref()) {
                return shown;
            }
        }
    }
    path.to_vec()
}

/// display() of a C string, NULL for NULL. Caller frees.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn remote_path_display(app: *mut AppData, path: *const c_char) -> *mut c_char {
    cstr(path).map_or(null_mut(), |p| g::strdup(&display(app, p)))
}

/// The connected machine path is on, at one of its mounts or below: the
/// machine, whether path is the mount, the mount's index
fn machine_of(app: App, path: &[u8]) -> Option<(MachineRef, bool, usize)> {
    let p = sep_key(path);
    for rm in connected(app) {
        let ms = rm.borrow().mounts();
        for (i, (local, _)) in ms.into_iter().enumerate() {
            let m = sep_key(&local);
            let n = mount_len(&m);
            if under_mount(&p, &m, n) {
                let mut rest = &p[n..];
                while rest.first() == Some(&b'/') {
                    rest = &rest[1..];
                }
                return Some((rm, rest.is_empty(), i));
            }
        }
    }
    None
}

/// The name a folder or file is shown with: its base name, or the machine's
/// name for the folder a machine is mounted at (None: a machine without
/// name nor host)
pub fn display_name(app: *mut AppData, path: &[u8]) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    match machine_of(app_static(app), path) {
        Some((rm, true, 0)) => rm.borrow().label(),
        Some((rm, true, index)) => {
            // a disk: "data" for /mnt/data
            let disk = rm.borrow().mounts().into_iter().nth(index).and_then(|(_, root)| root)?;
            Some(g::basename(&disk).to_vec())
        }
        _ => Some(g::basename(path).to_vec()),
    }
}

/// display_name() of a C string. Caller frees.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn remote_path_display_name(app: *mut AppData, path: *const c_char) -> *mut c_char {
    cstr(path).and_then(|p| display_name(app, p)).map_or(null_mut(), |n| g::strdup(&n))
}

/// Where path is, as display() writes it, "" for the folder of a machine
/// itself, None when path is not on a connected machine
pub fn display_parent(app: *mut AppData, path: &[u8]) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    let (_, root, index) = machine_of(app_static(app), path)?;
    if root && index == 0 {
        return Some(Vec::new());
    }
    let mut shown = display(app, path);
    let slash = shown.iter().rposition(|&c| c == b'/');
    let colon = shown.iter().position(|&c| c == b':');
    match (slash, colon) {
        (Some(sl), Some(co)) if sl > co => {
            let cut = if sl == co + 1 { sl + 1 } else { sl }; // "server:/etc" -> "server:/"
            shown.truncate(cut);
        }
        (_, Some(co)) => shown.truncate(co + 1), // "server:~" -> "server:"
        _ => {}
    }
    Some(shown)
}

/// Where a path of a connected machine is (remote_path_locate())
pub struct RemoteLocation {
    /// A copy of the machine (its target() points into it)
    pub machine: RemoteMachine,
    /// The path on the machine
    pub remote: Vec<u8>,
    /// The machine's name
    pub name: Vec<u8>,
}

/// The connected machine with a host path is under, the path on it and
/// the machine's name
fn locate_ref(app: App, path: &[u8]) -> Option<(MachineRef, Vec<u8>, Vec<u8>)> {
    for rm in connected(app) {
        let found = {
            let m = rm.borrow();
            let label = m.label().filter(|_| m.host_bytes().is_some());
            label.and_then(|label| {
                m.mounts().into_iter().find_map(|(local, root)| map_to_display(path, &local, &label, root.as_deref()))
                    .map(|shown| (shown[label.len() + 1..].to_vec(), label)) // after "<name>:"
            })
        };
        if let Some((remote, name)) = found {
            return Some((rm, remote, name));
        }
    }
    None
}

/// Where path is when it is under the mount of a connected machine with a
/// host; None for a local path
pub fn locate(app: *mut AppData, path: &[u8]) -> Option<RemoteLocation> {
    if app.is_null() {
        return None;
    }
    locate_ref(app_static(app), path).map(|(rm, remote, name)| RemoteLocation { machine: rm.borrow().clone(), remote, name })
}

/// locate() with C outputs: the ssh target, the path on the machine and
/// the machine's name. FALSE for a local path.
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string, the outputs
/// NULL or writable. The target's strings belong to the machine in the
/// store: valid until it changes.
pub unsafe extern "C" fn remote_path_locate(app: *mut AppData, path: *const c_char, target: *mut SshTarget,
                                            remote: *mut *mut c_char, machine: *mut *mut c_char) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    if !remote.is_null() {
        *remote = null_mut();
    }
    if !machine.is_null() {
        *machine = null_mut();
    }
    let Some((rm, remote_path, name)) = cstr(path).and_then(|p| locate_ref(app_static(app), p)) else { return FALSE };
    if !target.is_null() {
        // the machine's strings, owned by the store
        *target = rm.borrow().target();
    }
    if !remote.is_null() {
        *remote = g::strdup(&remote_path);
    }
    if !machine.is_null() {
        *machine = g::strdup(&name);
    }
    TRUE
}

/// The connected machine of the current workspace (a copy) and its name
/// (None: no name nor host). None when the workspace is local.
pub fn active(app: *mut AppData) -> Option<(RemoteMachine, Option<Vec<u8>>)> {
    let rm = active_machine(app)?;
    let m = rm.borrow();
    if !m.is_connected || m.host_bytes().is_none_or(|h| h.is_empty()) {
        return None;
    }
    Some((m.clone(), m.label()))
}

/// The local path of text written "<machine>:<remote path>" for a connected
/// machine: None when text names no connected machine, Some(None) when it
/// names one but is outside every mounted folder
pub fn parse(app: *mut AppData, text: &[u8]) -> Option<Option<Vec<u8>>> {
    if app.is_null() {
        return None;
    }
    for rm in connected(app_static(app)) {
        // The machine is named: the first mount whose folder holds the path,
        // else Some(None) (outside every mounted folder)
        let mut named = false;
        let (ms, label) = {
            let m = rm.borrow();
            (m.mounts(), m.label())
        };
        let Some(name) = label.filter(|n| !n.is_empty()) else { continue };
        for (local, root) in ms {
            if local.is_empty() {
                continue;
            }
            if let Ok(found) = map_from(text, &local, &name, root.as_deref()) {
                named = true;
                if found.is_some() {
                    return Some(found);
                }
            }
        }
        if named {
            return Some(None);
        }
    }
    None
}

/// parse() with a C output
///
/// # Safety
/// `app` NULL or the application, `text` NULL or a C string, `out_local`
/// NULL or writable.
pub unsafe extern "C" fn remote_path_parse(app: *mut AppData, text: *const c_char, out_local: *mut *mut c_char)
                                           -> Gboolean {
    if !out_local.is_null() {
        *out_local = null_mut();
    }
    let Some(found) = cstr(text).and_then(|t| parse(app, t)) else { return FALSE };
    if let (Some(found), false) = (found, out_local.is_null()) {
        *out_local = g::strdup(&found);
    }
    TRUE
}

/// true (with message in the status bar) when path is on a remote machine
pub fn refuse(app: *mut AppData, path: &[u8], message: &[u8]) -> bool {
    if !vfs_is_remote(path) {
        return false;
    }
    notice(app, Some(message), false);
    true
}
