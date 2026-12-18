//! The disks of this computer for the Machines view
//! (core/disk_volumes.rs)

use crate::gettext::tr;
use crate::glib::{self, cstring};
use gtk4::gio;
use gtk4::gio::prelude::*;
use std::ffi::{c_char, c_int, CStr, CString};

// DiskVolumeKind
pub const SYSTEM: c_int = 0;
pub const FIXED: c_int = 1;
pub const REMOVABLE: c_int = 2;
pub const OPTICAL: c_int = 3;
pub const NETWORK: c_int = 4;

const VOLUME_IDENTIFIER_KIND_UNIX_DEVICE: &str = "unix-device";

/// A disk: a mount with a local path, or a volume not mounted
#[derive(Clone, Debug)]
pub struct DiskVolume {
    pub id: CString,
    pub name: CString,
    /// where it is mounted, None when it is not
    pub path: Option<CString>,
    pub device: Option<CString>,
    pub kind: c_int,
    pub can_mount: bool,
    pub can_unmount: bool,
    pub can_eject: bool,
    pub mount: Option<gio::Mount>,
    pub volume: Option<gio::Volume>,
}

impl DiskVolume {
    fn new(id: CString, name: CString) -> DiskVolume {
        DiskVolume { id, name, path: None, device: None, kind: FIXED, can_mount: false, can_unmount: false, can_eject: false,
                     mount: None, volume: None }
    }
}

extern "C" {
    fn g_utf8_collate_key_for_filename(s: *const c_char, len: isize) -> *mut c_char;
}

/// path is the Windows system drive ("C:\" for SystemDrive "C:")
#[cfg(windows)]
fn is_system_drive(path: &[u8]) -> bool {
    let sys = std::env::var("SystemDrive").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "C:".into());
    let sys = sys.as_bytes();
    path.len() >= sys.len() && path[..sys.len()].eq_ignore_ascii_case(sys) && matches!(path.get(sys.len()), None | Some(b'\\') | Some(b'/')) && path.len() <= sys.len() + 1
}

#[cfg(not(windows))]
fn is_system_drive(_path: &[u8]) -> bool {
    false
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The kind of a disk from its icon names, its drive being removable and
/// where it is mounted
pub fn disk_volume_kind_guess(names: &[&[u8]], removable: bool, path: Option<&[u8]>) -> c_int {
    if let Some(p) = path {
        if p == b"/" || is_system_drive(p) {
            return SYSTEM;
        }
    }
    for n in names {
        if contains(n, b"optical") {
            return OPTICAL;
        }
        if contains(n, b"remote") || contains(n, b"network") || contains(n, b"smb") {
            return NETWORK;
        }
    }
    if removable {
        return REMOVABLE;
    }
    if names.iter().any(|n| contains(n, b"removable") || contains(n, b"usb") || contains(n, b"flash")) {
        return REMOVABLE;
    }
    FIXED
}

/// The sort key of a name: case folded, then collated as a file name
fn name_key(name: &[u8]) -> Vec<u8> {
    let folded = glib::cstring(&glib::casefold(name));
    // SAFETY: a C string; the key is copied, then freed
    unsafe { glib::take(g_utf8_collate_key_for_filename(folded.as_ptr(), -1)).unwrap_or_default() }
}

/// The order of two volumes given as (kind, mounted, name): by kind, the
/// mounted ones first, then by name as file names
pub fn volume_order(a: (c_int, bool, &[u8]), b: (c_int, bool, &[u8])) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then_with(|| name_key(a.2).cmp(&name_key(b.2)))
}

/// The order of the list: by kind, the mounted ones first, then by name
pub fn disk_volume_compare(a: &DiskVolume, b: &DiskVolume) -> std::cmp::Ordering {
    volume_order((a.kind, a.path.is_some(), a.name.to_bytes()), (b.kind, b.path.is_some(), b.name.to_bytes()))
}

/// Icon names of a GIcon when it is themed
fn icon_names(icon: &gio::Icon) -> Vec<Vec<u8>> {
    icon.downcast_ref::<gio::ThemedIcon>().map_or_else(Vec::new, |t| t.names().iter().map(|n| n.as_bytes().to_vec()).collect())
}

fn drive_removable(drive: Option<gio::Drive>) -> bool {
    drive.is_some_and(|d| d.is_removable() || d.is_media_removable())
}

fn guess(icon: &gio::Icon, drive: Option<gio::Drive>, path: Option<&[u8]>) -> c_int {
    let names = icon_names(icon);
    let names: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    disk_volume_kind_guess(&names, drive_removable(drive), path)
}

fn gcstring(s: impl AsRef<str>) -> CString {
    cstring(s.as_ref().as_bytes())
}

fn add_mount(out: &mut Vec<DiskVolume>, mount: &gio::Mount) {
    if mount.is_shadowed() {
        return;
    }
    // Without a local path the explorer cannot browse it; "/" is added apart
    let Some(path) = mount.root().path() else { return };
    let path = cstring(&glib::path_bytes(&path));
    if disk_volumes_find(out, path.to_bytes()).is_some() {
        return;
    }
    let mut v = DiskVolume::new(path.clone(), gcstring(mount.name()));
    v.mount = Some(mount.clone());
    v.volume = mount.volume();
    v.device = v.volume.as_ref().and_then(|vol| vol.identifier(VOLUME_IDENTIFIER_KIND_UNIX_DEVICE)).map(gcstring);
    v.can_unmount = mount.can_unmount();
    v.can_eject = mount.can_eject();
    v.kind = guess(&mount.icon(), mount.drive(), Some(path.to_bytes()));
    v.path = Some(path);
    out.push(v);
}

fn add_unmounted_volume(out: &mut Vec<DiskVolume>, volume: &gio::Volume) {
    if volume.get_mount().is_some() || !volume.can_mount() {
        return;
    }
    let uuid = volume.uuid();
    let device = volume.identifier(VOLUME_IDENTIFIER_KIND_UNIX_DEVICE);
    let name = volume.name();
    let key = uuid.as_deref().or(device.as_deref()).unwrap_or(name.as_str());
    let id = cstring(&[&b"volume:"[..], key.as_bytes()].concat());
    if disk_volumes_find(out, id.to_bytes()).is_some() {
        return;
    }
    let mut v = DiskVolume::new(id, gcstring(&name));
    v.device = device.map(gcstring);
    v.volume = Some(volume.clone());
    v.can_mount = true;
    v.can_eject = volume.can_eject();
    v.kind = guess(&volume.icon(), volume.drive(), None);
    out.push(v);
}

/// The disks of this computer: "/" first (not on Windows), the mounts with
/// a local path, the volumes not mounted; sorted. monitor: None for the
/// default one
pub fn disk_volumes_list(monitor: Option<&gio::VolumeMonitor>) -> Vec<DiskVolume> {
    let mut out = Vec::new();
    #[cfg(not(windows))]
    {
        let mut root = DiskVolume::new(c"/".into(), tr("File System"));
        root.path = Some(c"/".into());
        root.kind = SYSTEM;
        out.push(root);
    }
    let own;
    let monitor = match monitor {
        Some(m) => m,
        None => {
            // SAFETY: a new reference to a GVolumeMonitor, taken
            own = unsafe { gtk4::glib::translate::from_glib_full::<_, gio::VolumeMonitor>(crate::test_hooks::g_volume_monitor_get().cast::<gio::ffi::GVolumeMonitor>()) };
            &own
        }
    };
    for m in monitor.mounts() {
        add_mount(&mut out, &m);
    }
    for v in monitor.volumes() {
        add_unmounted_volume(&mut out, &v);
    }
    // stable, as g_ptr_array_sort()
    out.sort_by(disk_volume_compare);
    out
}

/// The volume of volumes whose id is id
pub fn disk_volumes_find<'a>(volumes: &'a [DiskVolume], id: &[u8]) -> Option<&'a DiskVolume> {
    volumes.iter().find(|v| v.id.to_bytes() == id)
}

/// The glyph of a kind of disk
pub fn disk_volume_glyph(kind: c_int) -> &'static CStr {
    match kind {
        REMOVABLE => c"drive-removable",
        OPTICAL => c"drive-optical",
        NETWORK => c"folder-remote",
        _ => c"root",
    }
}

/// The name of a kind of disk, translated
pub fn disk_volume_kind_name(kind: c_int) -> CString {
    match kind {
        SYSTEM => tr("System disk"),
        REMOVABLE => tr("Removable disk"),
        OPTICAL => tr("Optical disc"),
        NETWORK => tr("Network folder"),
        _ => tr("Disk"),
    }
}
