//! disk_volumes: the kind of a disk guessed, the order of the list, the
//! volumes of this machine.

use crate::support::{borrowed, cstr, CStrv, Suite};
use glib::ffi::GPtrArray;
use lookin::core::disk_volumes::{
    disk_volume_compare, disk_volume_free, disk_volume_glyph, disk_volume_kind_guess, disk_volume_kind_name, disk_volumes_find,
    disk_volumes_list, DiskVolume, FIXED, NETWORK, OPTICAL, REMOVABLE, SYSTEM,
};
use std::ffi::c_void;

pub const SUITE: Suite = Suite {
    name: "disk_volumes",
    display: false,
    cases: &[("kind_guess", kind_guess), ("compare_and_find", compare_and_find), ("list", list)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    // The in-process Unix monitor: no gvfs daemon needed
    crate::support::setenv("GIO_USE_VOLUME_MONITOR", "unix");
}

extern "C" {
    fn g_ptr_array_sort_values(array: *mut GPtrArray, func: unsafe extern "C" fn(*const DiskVolume, *const DiskVolume) -> i32);
}

fn make(name: &str, path: Option<&str>, kind: i32) -> *mut c_void {
    let dup = |s: &str| {
        let c = cstr(s);
        // SAFETY: a C string
        unsafe { glib::ffi::g_strdup(c.as_ptr()) }
    };
    // SAFETY: a zeroed DiskVolume (g_new0) filled in, freed by disk_volume_free
    unsafe {
        let v = glib::ffi::g_malloc0(std::mem::size_of::<DiskVolume>()) as *mut DiskVolume;
        (*v).id = dup(path.unwrap_or(name));
        (*v).name = dup(name);
        (*v).path = path.map_or(std::ptr::null_mut(), dup);
        (*v).kind = kind;
        v.cast()
    }
}

fn guess(icons: Option<&CStrv>, removable: bool, path: Option<&str>) -> i32 {
    let p = path.map(cstr);
    // SAFETY: NULL or a NULL-terminated array; NULL or a C string
    unsafe {
        disk_volume_kind_guess(icons.map_or(std::ptr::null(), CStrv::as_ptr), removable.into(), p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()))
    }
}

fn volume<'a>(a: *mut GPtrArray, i: usize) -> &'a DiskVolume {
    // SAFETY: a live array of DiskVolume with more than i items
    unsafe { &*(*(*a).pdata.add(i) as *const DiskVolume) }
}

fn name<'a>(v: &'a DiskVolume) -> Option<&'a str> {
    // SAFETY: a string of a live volume
    unsafe { borrowed(v.name) }
}

fn kind_guess() {
    let optical = CStrv::new(&["drive-optical", "media-optical"]);
    let usb = CStrv::new(&["drive-harddisk-usb", "drive-harddisk"]);
    let remote = CStrv::new(&["folder-remote"]);
    let disk = CStrv::new(&["drive-harddisk"]);
    assert_eq!(guess(Some(&disk), false, Some("/")), SYSTEM);
    assert_eq!(guess(Some(&optical), true, Some("/media/cd")), OPTICAL);
    assert_eq!(guess(Some(&usb), false, Some("/media/key")), REMOVABLE);
    assert_eq!(guess(Some(&disk), true, Some("/media/key")), REMOVABLE);
    assert_eq!(guess(Some(&remote), false, Some("/run/user/1000/gvfs/smb")), NETWORK);
    assert_eq!(guess(Some(&disk), false, Some("/data")), FIXED);
    assert_eq!(guess(None, false, None), FIXED);
}

fn compare_and_find() {
    // SAFETY: an array owning its volumes; finds return its items
    unsafe {
        let a = glib::ffi::g_ptr_array_new_with_free_func(Some(disk_volume_free));
        glib::ffi::g_ptr_array_add(a, make("key", Some("/media/key"), REMOVABLE));
        glib::ffi::g_ptr_array_add(a, make("Data10", Some("/data10"), FIXED));
        glib::ffi::g_ptr_array_add(a, make("backup", None, FIXED)); // not mounted
        glib::ffi::g_ptr_array_add(a, make("data2", Some("/data2"), FIXED));
        glib::ffi::g_ptr_array_add(a, make("File System", Some("/"), SYSTEM));
        g_ptr_array_sort_values(a, disk_volume_compare);
        let order = ["File System", "data2", "Data10", "backup", "key"];
        for (i, o) in order.iter().enumerate() {
            assert_eq!(name(volume(a, i)), Some(*o));
        }
        let found = disk_volumes_find(a.cast(), c"/media/key".as_ptr());
        assert!(!found.is_null());
        assert_eq!(name(&*found), Some("key"));
        assert!(disk_volumes_find(a.cast(), c"/nowhere".as_ptr()).is_null());
        assert!(disk_volumes_find(std::ptr::null_mut(), c"/".as_ptr()).is_null());
        glib::ffi::g_ptr_array_unref(a);
    }
}

fn list() {
    // SAFETY: the list handed over, read while alive
    unsafe {
        let list: *mut GPtrArray = disk_volumes_list(std::ptr::null_mut()).cast();
        assert!(!list.is_null());
        #[cfg(not(windows))]
        {
            assert!((*list).len >= 1);
            let root = volume(list, 0);
            assert_eq!(borrowed(root.path), Some("/"));
            assert_eq!(root.kind, SYSTEM);
        }
        for i in 0..(*list).len as usize {
            let v = volume(list, i);
            assert!(!v.id.is_null());
            assert!(!v.name.is_null());
            assert!(v.path.is_null() == v.mount.is_null() || borrowed(v.path) == Some("/"));
            assert!(!disk_volume_glyph(v.kind).is_null());
            assert!(!disk_volume_kind_name(v.kind).is_null());
        }
        glib::ffi::g_ptr_array_unref(list);
    }
}
