//! disk_volumes: the kind of a disk guessed, the order of the list, the
//! volumes of this machine.

use crate::support::Suite;
use lookin::core::disk_volumes::VolumeKind;
use lookin::core::disk_volumes::{
    disk_volume_compare, disk_volume_glyph, disk_volume_kind_guess, disk_volume_kind_name, disk_volumes_find,
    disk_volumes_list, DiskVolume,
};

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

fn make(name: &str, path: Option<&str>, kind: VolumeKind) -> DiskVolume {
    DiskVolume {
        id: path.unwrap_or(name).into(),
        name: String::from(name),
        path: path.map(Vec::from),
        device: None,
        kind,
        can_mount: false,
        can_unmount: false,
        can_eject: false,
        mount: None,
        volume: None,
    }
}

fn guess(icons: Option<&[&str]>, removable: bool, path: Option<&str>) -> VolumeKind {
    let names: Vec<&[u8]> = icons.unwrap_or_default().iter().map(|n| n.as_bytes()).collect();
    disk_volume_kind_guess(&names, removable, path.map(str::as_bytes))
}

fn name(v: &DiskVolume) -> Option<&str> {
    Some(&v.name)
}

fn kind_guess() {
    let optical: &[&str] = &["drive-optical", "media-optical"];
    let usb: &[&str] = &["drive-harddisk-usb", "drive-harddisk"];
    let remote: &[&str] = &["folder-remote"];
    let disk: &[&str] = &["drive-harddisk"];
    assert_eq!(guess(Some(disk), false, Some("/")), VolumeKind::System);
    assert_eq!(guess(Some(optical), true, Some("/media/cd")), VolumeKind::Optical);
    assert_eq!(guess(Some(usb), false, Some("/media/key")), VolumeKind::Removable);
    assert_eq!(guess(Some(disk), true, Some("/media/key")), VolumeKind::Removable);
    assert_eq!(guess(Some(remote), false, Some("/run/user/1000/gvfs/smb")), VolumeKind::Network);
    assert_eq!(guess(Some(disk), false, Some("/data")), VolumeKind::Fixed);
    assert_eq!(guess(None, false, None), VolumeKind::Fixed);
}

fn compare_and_find() {
    let mut a = vec![
        make("key", Some("/media/key"), VolumeKind::Removable),
        make("Data10", Some("/data10"), VolumeKind::Fixed),
        make("backup", None, VolumeKind::Fixed), // not mounted
        make("data2", Some("/data2"), VolumeKind::Fixed),
        make("File System", Some("/"), VolumeKind::System),
    ];
    a.sort_by(disk_volume_compare);
    let order = ["File System", "data2", "Data10", "backup", "key"];
    for (i, o) in order.iter().enumerate() {
        assert_eq!(name(&a[i]), Some(*o));
    }
    let found = disk_volumes_find(&a, b"/media/key");
    assert_eq!(found.and_then(name), Some("key"));
    assert!(disk_volumes_find(&a, b"/nowhere").is_none());
    assert!(disk_volumes_find(&[], b"/").is_none());
}

fn list() {
    let list = disk_volumes_list(None);
    #[cfg(not(windows))]
    {
        assert!(!list.is_empty());
        let root = &list[0];
        assert_eq!(root.path.as_deref(), Some(&b"/"[..]));
        assert_eq!(root.kind, VolumeKind::System);
    }
    for v in &list {
        assert!(v.path.is_none() == v.mount.is_none() || v.path.as_deref() == Some(b"/"));
        assert!(!disk_volume_glyph(v.kind).is_empty());
        assert!(!disk_volume_kind_name(v.kind).is_empty());
    }
}
