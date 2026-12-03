//! The disks of a remote machine for the Machines view
//! (src/core/remote_disks.h)

use crate::capi::disk_volumes::{disk_volume_compare, DiskVolume, FIXED, NETWORK, OPTICAL, REMOVABLE, SYSTEM};
use crate::gettext::tr;
use crate::glib::{self, cstr, strdup, GPtrArray, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};

/// RemoteDisk: allocated with g_malloc0, freed by remote_disk_free()
#[repr(C)]
pub struct RemoteDisk {
    pub target: *mut c_char,
    pub name: *mut c_char,
    pub source: *mut c_char,
    pub fstype: *mut c_char,
    pub size: u64,
    pub avail: u64,
    pub kind: c_int,
}

/// A disk as read
#[derive(Debug, PartialEq)]
pub struct Disk {
    pub target: Vec<u8>,
    pub name: Vec<u8>,
    pub source: Vec<u8>,
    pub fstype: Vec<u8>,
    pub size: u64,
    pub avail: u64,
    pub kind: c_int,
}

const NETWORK_FS: [&str; 13] =
    ["nfs", "nfs4", "cifs", "smb3", "smbfs", "afpfs", "fuse.sshfs", "sshfs", "fuse.rclone", "9p", "ceph", "glusterfs", "davfs"];
const POOL_FS: [&str; 4] = ["zfs", "btrfs", "apfs", "hfs"];

fn in_list(s: Option<&[u8]>, list: &[&str]) -> bool {
    s.is_some_and(|s| list.iter().any(|l| l.as_bytes() == s))
}

/// path is dir or below it
fn under(path: &[u8], dir: &str) -> bool {
    path.strip_prefix(dir.as_bytes()).is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
}

fn network_source(source: Option<&[u8]>) -> bool {
    source.is_some_and(|s| s.starts_with(b"//") || (s.first() != Some(&b'/') && s.windows(2).any(|w| w == b":/")))
}

pub fn keep(target: Option<&[u8]>, source: Option<&[u8]>, fstype: Option<&[u8]>) -> bool {
    let Some(target) = target.filter(|t| t.first() == Some(&b'/')) else { return false };
    if target != b"/" {
        const HIDDEN: [&str; 10] = ["/proc", "/sys", "/dev", "/snap", "/boot", "/var/lib/docker", "/var/lib/containers", "/var/snap", "/System", "/private"];
        if HIDDEN.iter().any(|h| under(target, h)) || (under(target, "/run") && !under(target, "/run/media")) {
            return false;
        }
    }
    let device = source.is_some_and(|s| s.starts_with(b"/dev/") && !s.starts_with(b"/dev/loop"));
    if fstype.map_or(true, <[u8]>::is_empty) {
        return device || network_source(source); // df: the source only
    }
    in_list(fstype, &NETWORK_FS) || device || in_list(fstype, &POOL_FS)
}

pub fn kind(target: Option<&[u8]>, source: Option<&[u8]>, fstype: Option<&[u8]>) -> c_int {
    if target == Some(b"/") {
        return SYSTEM;
    }
    if in_list(fstype, &NETWORK_FS) || network_source(source) {
        return NETWORK;
    }
    if fstype == Some(b"iso9660") || fstype == Some(b"udf") {
        return OPTICAL;
    }
    if target.is_some_and(|t| under(t, "/media") || under(t, "/run/media") || under(t, "/Volumes")) {
        return REMOVABLE;
    }
    FIXED
}

/// A value of findmnt -P with its \xHH escapes decoded, and the bytes
/// read (past the closing quote)
fn read_value(s: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() && s[i] != b'"' {
        let hex = |k: usize| s.get(k).and_then(|&c| (c as char).to_digit(16));
        if s[i] == b'\\' && s.get(i + 1) == Some(&b'x') && hex(i + 2).is_some() && hex(i + 3).is_some() {
            out.push((hex(i + 2).unwrap_or(0) * 16 + hex(i + 3).unwrap_or(0)) as u8);
            i += 4;
        } else if s[i] == b'\\' && i + 1 < s.len() {
            out.push(s[i + 1]);
            i += 2;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    if i < s.len() {
        i += 1;
    }
    (out, i)
}

/// KEY="value" pairs of a findmnt -P line
fn read_pairs(line: &[u8]) -> HashMap<Vec<u8>, Vec<u8>> {
    let mut pairs = HashMap::new();
    let mut p = 0;
    while p < line.len() {
        while matches!(line.get(p), Some(b' ' | b'\t')) {
            p += 1;
        }
        let Some(eq) = line[p..].windows(2).position(|w| w == b"=\"") else { break };
        let key = line[p..p + eq].to_vec();
        let (value, n) = read_value(&line[p + eq + 2..]);
        pairs.insert(key, value);
        p += eq + 2 + n;
    }
    pairs
}

fn to_u64(s: Option<&[u8]>) -> u64 {
    match s {
        Some(s) if s.first().is_some_and(u8::is_ascii_digit) => glib::ascii_strtoull(s, 10).0,
        _ => 0,
    }
}

fn add_disk(out: &mut Vec<Disk>, target: Option<&[u8]>, source: Option<&[u8]>, fstype: Option<&[u8]>, size: u64, avail: u64) {
    if !keep(target, source, fstype) {
        return;
    }
    let target = target.unwrap_or_default();
    if out.iter().any(|d| d.target == target) {
        return; // the same folder mounted over: the first one
    }
    let name = if target == b"/" { tr("File System").into_bytes() } else { glib::basename(target).to_vec() };
    out.push(Disk {
        target: target.to_vec(),
        name,
        source: source.unwrap_or_default().to_vec(),
        fstype: fstype.unwrap_or_default().to_vec(),
        size,
        avail,
        kind: kind(Some(target), source, fstype),
    });
}

/// A df -P line: Filesystem, 1024-blocks, Used, Available, Capacity,
/// Mounted on (the rest of the line, spaces included)
fn add_df_line(out: &mut Vec<Disk>, line: &[u8]) {
    let mut p = 0;
    let mut fields: Vec<&[u8]> = Vec::with_capacity(5);
    let blank = |c: u8| c == b' ' || c == b'\t';
    for _ in 0..5 {
        while p < line.len() && blank(line[p]) {
            p += 1;
        }
        let start = p;
        while p < line.len() && !blank(line[p]) {
            p += 1;
        }
        fields.push(&line[start..p]);
    }
    while p < line.len() && blank(line[p]) {
        p += 1;
    }
    if line.get(p) == Some(&b'/') && fields[1].first().is_some_and(u8::is_ascii_digit) {
        let (size, avail) = (to_u64(Some(fields[1])).wrapping_mul(1024), to_u64(Some(fields[3])).wrapping_mul(1024));
        add_disk(out, Some(&line[p..]), Some(fields[0]), None, size, avail);
    }
}

fn compare(a: &Disk, b: &Disk) -> std::cmp::Ordering {
    let (an, at) = (CString::new(a.name.clone()).unwrap_or_default(), CString::new(a.target.clone()).unwrap_or_default());
    let (bn, bt) = (CString::new(b.name.clone()).unwrap_or_default(), CString::new(b.target.clone()).unwrap_or_default());
    let volume = |name: &CString, path: &CString, kind: c_int| DiskVolume {
        id: std::ptr::null_mut(),
        name: name.as_ptr() as *mut c_char,
        path: path.as_ptr() as *mut c_char,
        device: std::ptr::null_mut(),
        kind,
        can_mount: 0,
        can_unmount: 0,
        can_eject: 0,
        mount: std::ptr::null_mut(),
        volume: std::ptr::null_mut(),
    };
    let (va, vb) = (volume(&an, &at, a.kind), volume(&bn, &bt, b.kind));
    // SAFETY: two DiskVolumes whose strings live for the call
    unsafe { disk_volume_compare(&va, &vb) }.cmp(&0)
}

pub fn parse(output: &[u8]) -> Vec<Disk> {
    let mut out = Vec::new();
    for raw in output.split(|&c| c == b'\n') {
        let line = &raw[..raw.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |e| e + 1)];
        if line.starts_with(b"TARGET=\"") {
            let pairs = read_pairs(line);
            let get = |k: &[u8]| pairs.get(k).map(Vec::as_slice);
            add_disk(&mut out, get(b"TARGET"), get(b"SOURCE"), get(b"FSTYPE"), to_u64(get(b"SIZE")), to_u64(get(b"AVAIL")));
        } else if !line.is_empty() && !line.starts_with(b"Filesystem") {
            add_df_line(&mut out, line);
        }
    }
    out.sort_by(compare);
    out
}

/// # Safety
/// `data` is NULL or a RemoteDisk of remote_disks_parse().
#[no_mangle]
pub unsafe extern "C" fn remote_disk_free(data: *mut c_void) {
    let d = data as *mut RemoteDisk;
    if d.is_null() {
        return;
    }
    glib::g_free((*d).target.cast());
    glib::g_free((*d).name.cast());
    glib::g_free((*d).source.cast());
    glib::g_free((*d).fstype.cast());
    glib::g_free(d.cast());
}

/// # Safety
/// `output` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn remote_disks_parse(output: *const c_char) -> *mut GPtrArray {
    let items: Vec<*mut RemoteDisk> = cstr(output)
        .map(parse)
        .unwrap_or_default()
        .iter()
        .map(|d| {
            let p = glib::g_malloc0(std::mem::size_of::<RemoteDisk>()) as *mut RemoteDisk;
            *p = RemoteDisk {
                target: strdup(&d.target),
                name: strdup(&d.name),
                source: strdup(&d.source),
                fstype: strdup(&d.fstype),
                size: d.size,
                avail: d.avail,
                kind: d.kind,
            };
            p
        })
        .collect();
    glib::ptr_array_from(&items, remote_disk_free)
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn remote_disks_keep(target: *const c_char, source: *const c_char, fstype: *const c_char) -> Gboolean {
    keep(cstr(target), cstr(source), cstr(fstype)) as Gboolean
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn remote_disk_kind(target: *const c_char, source: *const c_char, fstype: *const c_char) -> c_int {
    kind(cstr(target), cstr(source), cstr(fstype))
}
