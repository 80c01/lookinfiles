//! The disks of this computer for the Machines view
//! (core/disk_volumes.rs)

use crate::gettext::tr_static;
use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

// DiskVolumeKind
pub const SYSTEM: c_int = 0;
pub const FIXED: c_int = 1;
pub const REMOVABLE: c_int = 2;
pub const OPTICAL: c_int = 3;
pub const NETWORK: c_int = 4;

const VOLUME_IDENTIFIER_KIND_UNIX_DEVICE: &std::ffi::CStr = c"unix-device";

/// DiskVolume
#[repr(C)]
pub struct DiskVolume {
    pub id: *mut c_char,
    pub name: *mut c_char,
    pub path: *mut c_char,
    pub device: *mut c_char,
    pub kind: c_int,
    pub can_mount: Gboolean,
    pub can_unmount: Gboolean,
    pub can_eject: Gboolean,
    pub mount: *mut c_void,
    pub volume: *mut c_void,
}

/// GList
#[repr(C)]
struct GList {
    data: *mut c_void,
    next: *mut GList,
    prev: *mut GList,
}

extern "C" {
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
    fn g_list_free_full(list: *mut GList, free_func: unsafe extern "C" fn(*mut c_void));
    fn g_type_check_instance_is_a(instance: *mut c_void, iface_type: usize) -> Gboolean;
    fn g_themed_icon_get_type() -> usize;
    fn g_themed_icon_get_names(icon: *mut c_void) -> *const *const c_char;
    fn g_file_get_path(file: *mut c_void) -> *mut c_char;
    fn g_utf8_collate_key_for_filename(s: *const c_char, len: isize) -> *mut c_char;
    fn g_volume_monitor_get_mounts(monitor: *mut c_void) -> *mut GList;
    fn g_volume_monitor_get_volumes(monitor: *mut c_void) -> *mut GList;
    fn g_mount_is_shadowed(mount: *mut c_void) -> Gboolean;
    fn g_mount_get_root(mount: *mut c_void) -> *mut c_void;
    fn g_mount_get_name(mount: *mut c_void) -> *mut c_char;
    fn g_mount_get_volume(mount: *mut c_void) -> *mut c_void;
    fn g_mount_can_unmount(mount: *mut c_void) -> Gboolean;
    fn g_mount_can_eject(mount: *mut c_void) -> Gboolean;
    fn g_mount_get_drive(mount: *mut c_void) -> *mut c_void;
    fn g_mount_get_icon(mount: *mut c_void) -> *mut c_void;
    fn g_volume_get_identifier(volume: *mut c_void, kind: *const c_char) -> *mut c_char;
    fn g_volume_get_mount(volume: *mut c_void) -> *mut c_void;
    fn g_volume_can_mount(volume: *mut c_void) -> Gboolean;
    fn g_volume_get_uuid(volume: *mut c_void) -> *mut c_char;
    fn g_volume_get_name(volume: *mut c_void) -> *mut c_char;
    fn g_volume_can_eject(volume: *mut c_void) -> Gboolean;
    fn g_volume_get_drive(volume: *mut c_void) -> *mut c_void;
    fn g_volume_get_icon(volume: *mut c_void) -> *mut c_void;
    fn g_drive_is_removable(drive: *mut c_void) -> Gboolean;
    fn g_drive_is_media_removable(drive: *mut c_void) -> Gboolean;
}

unsafe fn clear_object(p: *mut c_void) {
    if !p.is_null() {
        g_object_unref(p);
    }
}

/// # Safety
/// `data` is NULL or a DiskVolume.
pub unsafe extern "C" fn disk_volume_free(data: *mut c_void) {
    let Some(v) = (data as *mut DiskVolume).as_ref() else { return };
    for p in [v.id, v.name, v.path, v.device] {
        glib::g_free(p.cast());
    }
    clear_object(v.mount);
    clear_object(v.volume);
    glib::g_free(data);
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

/// # Safety
/// `icon_names` is NULL or a NULL-ended array of C strings; `path` NULL or
/// a C string.
pub unsafe extern "C" fn disk_volume_kind_guess(icon_names: *const *const c_char, removable: Gboolean, path: *const c_char) -> c_int {
    if let Some(p) = cstr(path) {
        if p == b"/" || is_system_drive(p) {
            return SYSTEM;
        }
    }
    let mut names: Vec<&[u8]> = Vec::new();
    if !icon_names.is_null() {
        let mut i = 0;
        while !(*icon_names.add(i)).is_null() {
            names.push(cstr(*icon_names.add(i)).unwrap_or_default());
            i += 1;
        }
    }
    for n in &names {
        if contains(n, b"optical") {
            return OPTICAL;
        }
        if contains(n, b"remote") || contains(n, b"network") || contains(n, b"smb") {
            return NETWORK;
        }
    }
    if removable != 0 {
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

/// # Safety
/// `a` and `b` point to DiskVolumes.
pub unsafe extern "C" fn disk_volume_compare(a: *const DiskVolume, b: *const DiskVolume) -> c_int {
    let (a, b) = (&*a, &*b);
    let key = |v: &DiskVolume| (v.kind, !v.path.is_null(), cstr(v.name).unwrap_or_default());
    match volume_order(key(a), key(b)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// Icon names of a GIcon when it is themed, else NULL
unsafe fn icon_names(icon: *mut c_void) -> *const *const c_char {
    if !icon.is_null() && g_type_check_instance_is_a(icon, g_themed_icon_get_type()) != 0 {
        g_themed_icon_get_names(icon)
    } else {
        std::ptr::null()
    }
}

unsafe fn drive_removable(drive: *mut c_void) -> Gboolean {
    (!drive.is_null() && (g_drive_is_removable(drive) != 0 || g_drive_is_media_removable(drive) != 0)) as Gboolean
}

unsafe fn new_volume() -> *mut DiskVolume {
    glib::g_malloc0(std::mem::size_of::<DiskVolume>()) as *mut DiskVolume
}

unsafe fn add_mount(out: *mut GPtrArray, mount: *mut c_void) {
    if g_mount_is_shadowed(mount) != 0 {
        return;
    }
    let root = g_mount_get_root(mount);
    let path = if root.is_null() { null_mut() } else { g_file_get_path(root) };
    clear_object(root);
    // Without a local path the explorer cannot browse it; "/" is added apart
    if path.is_null() || !disk_volumes_find(out, path).is_null() {
        glib::g_free(path.cast());
        return;
    }
    let v = &mut *new_volume();
    v.id = glib::g_strdup(path);
    v.path = path;
    v.name = g_mount_get_name(mount);
    v.mount = g_object_ref(mount);
    v.volume = g_mount_get_volume(mount);
    if !v.volume.is_null() {
        v.device = g_volume_get_identifier(v.volume, VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_ptr());
    }
    v.can_unmount = g_mount_can_unmount(mount);
    v.can_eject = g_mount_can_eject(mount);
    let drive = g_mount_get_drive(mount);
    let icon = g_mount_get_icon(mount);
    v.kind = disk_volume_kind_guess(icon_names(icon), drive_removable(drive), path);
    clear_object(icon);
    clear_object(drive);
    glib::g_ptr_array_add(out, (v as *mut DiskVolume).cast());
}

unsafe fn add_unmounted_volume(out: *mut GPtrArray, volume: *mut c_void) {
    let mount = g_volume_get_mount(volume);
    if !mount.is_null() {
        g_object_unref(mount);
        return;
    }
    if g_volume_can_mount(volume) == 0 {
        return;
    }
    let uuid = glib::take(g_volume_get_uuid(volume));
    let device = g_volume_get_identifier(volume, VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_ptr());
    let name = g_volume_get_name(volume);
    let key = uuid.or_else(|| cstr(if device.is_null() { name } else { device }).map(<[u8]>::to_vec));
    let id = strdup(&[&b"volume:"[..], key.as_deref().unwrap_or_default()].concat());
    if !disk_volumes_find(out, id).is_null() {
        glib::g_free(id.cast());
        glib::g_free(device.cast());
        glib::g_free(name.cast());
        return;
    }
    let v = &mut *new_volume();
    v.id = id;
    v.name = if !name.is_null() {
        name
    } else if !device.is_null() {
        glib::g_strdup(device)
    } else {
        strdup(b"")
    };
    v.device = device;
    v.volume = g_object_ref(volume);
    v.can_mount = 1;
    v.can_eject = g_volume_can_eject(volume);
    let drive = g_volume_get_drive(volume);
    let icon = g_volume_get_icon(volume);
    v.kind = disk_volume_kind_guess(icon_names(icon), drive_removable(drive), std::ptr::null());
    clear_object(icon);
    clear_object(drive);
    glib::g_ptr_array_add(out, (v as *mut DiskVolume).cast());
}

/// The items of a GList
unsafe fn list_items(mut l: *mut GList) -> Vec<*mut c_void> {
    let mut out = Vec::new();
    while let Some(node) = l.as_ref() {
        out.push(node.data);
        l = node.next;
    }
    out
}

/// # Safety
/// `monitor` is NULL or a GVolumeMonitor.
pub unsafe extern "C" fn disk_volumes_list(monitor: *mut c_void) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(disk_volume_free));
    #[cfg(not(windows))]
    {
        let root = &mut *new_volume();
        root.id = strdup(b"/");
        root.path = strdup(b"/");
        root.name = glib::g_strdup(tr_static("File System"));
        root.kind = SYSTEM;
        glib::g_ptr_array_add(out, (root as *mut DiskVolume).cast());
    }
    let own = if monitor.is_null() { crate::test_hooks::g_volume_monitor_get() } else { null_mut() };
    let monitor = if monitor.is_null() { own } else { monitor };
    let mounts = g_volume_monitor_get_mounts(monitor);
    for m in list_items(mounts) {
        add_mount(out, m);
    }
    g_list_free_full(mounts, g_object_unref);
    let volumes = g_volume_monitor_get_volumes(monitor);
    for v in list_items(volumes) {
        add_unmounted_volume(out, v);
    }
    g_list_free_full(volumes, g_object_unref);
    clear_object(own);
    // g_ptr_array_sort() is stable, as sort_by()
    let a = &*out;
    if a.len > 0 {
        let items = std::slice::from_raw_parts_mut(a.pdata as *mut *const DiskVolume, a.len as usize);
        items.sort_by(|&x, &y| disk_volume_compare(x, y).cmp(&0));
    }
    out
}

/// # Safety
/// `volumes` is NULL or an array of DiskVolume*; `id` NULL or a C string.
pub unsafe extern "C" fn disk_volumes_find(volumes: *mut GPtrArray, id: *const c_char) -> *mut DiskVolume {
    let Some(id) = cstr(id) else { return null_mut() };
    glib::ptr_array_items::<DiskVolume>(volumes).iter().copied().find(|&v| cstr((*v).id) == Some(id)).unwrap_or(null_mut())
}

pub extern "C" fn disk_volume_glyph(kind: c_int) -> *const c_char {
    match kind {
        REMOVABLE => c"drive-removable".as_ptr(),
        OPTICAL => c"drive-optical".as_ptr(),
        NETWORK => c"folder-remote".as_ptr(),
        _ => c"root".as_ptr(),
    }
}

pub extern "C" fn disk_volume_kind_name(kind: c_int) -> *const c_char {
    match kind {
        SYSTEM => tr_static("System disk"),
        REMOVABLE => tr_static("Removable disk"),
        OPTICAL => tr_static("Optical disc"),
        NETWORK => tr_static("Network folder"),
        _ => tr_static("Disk"),
    }
}
