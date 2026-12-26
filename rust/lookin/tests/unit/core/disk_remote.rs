//! disk_remote: find's records kept by folder.

use crate::support::Suite;
use lookin::core::disk_remote::{
    disk_remote_command, disk_remote_listing_add, disk_remote_listing_dir, disk_remote_listing_find,
    disk_remote_listing_new, disk_remote_listing_root, DiskKind, DiskRemoteListing, DiskStat,
};

pub const SUITE: Suite =
    Suite { name: "disk_remote", display: false, cases: &[("listing", listing), ("command", command)], ..Suite::BASE };

fn add(l: &mut DiskRemoteListing, record: &str) -> bool {
    disk_remote_listing_add(l, record.as_bytes()).is_some()
}

/// The number of entries of a folder (None: no such folder)
fn dir_len(l: &DiskRemoteListing, rel: &str) -> Option<usize> {
    disk_remote_listing_dir(l, rel.as_bytes()).map(|e| e.len())
}

fn lookup<'a>(l: &'a DiskRemoteListing, rel: &str, name: &str) -> &'a DiskStat {
    let found = disk_remote_listing_find(l, rel.as_bytes(), name.as_bytes());
    // The same as the folder's entries give
    let listed = disk_remote_listing_dir(l, rel.as_bytes()).and_then(|e| e.get(name.as_bytes()));
    assert_eq!(found, listed);
    found.expect(name)
}

fn listing() {
    let mut l = disk_remote_listing_new();
    assert!(disk_remote_listing_root(&l).is_none());
    let rel = disk_remote_listing_add(&mut l, b"d 4096 8 1795343863.2176861390 2049 12 5 .");
    assert_eq!(rel, Some(&b"."[..]));
    assert!(add(&mut l, "f 14 8 1795343863.2 2049 13 2 a b.txt"));
    assert!(add(&mut l, "d 4096 8 1795343800 2049 14 2 src"));
    assert!(add(&mut l, "l 7 0 1795343800 2049 15 1 src/link"));
    assert!(add(&mut l, "d 4096 8 1795343800 77 16 2 src/mnt"));
    assert!(!add(&mut l, "f 14"));
    assert!(!add(&mut l, "f x 8 1 2 3 4 n"));
    assert!(!add(&mut l, ""));

    let root = disk_remote_listing_root(&l).expect("the root");
    assert_eq!((root.kind, root.dev), (DiskKind::Dir, 2049));

    assert_eq!(dir_len(&l, ""), Some(2));
    let file =
        DiskStat { kind: DiskKind::File, size: 14, disk: 8 * 512, mtime: 1795343863, dev: 2049, ino: 13, nlink: 2 };
    assert_eq!(*lookup(&l, "", "a b.txt"), file);

    assert_eq!(dir_len(&l, "src"), Some(2));
    assert_eq!(lookup(&l, "src", "link").kind, DiskKind::Symlink);
    assert_eq!(lookup(&l, "src", "mnt").dev, 77);
    assert!(dir_len(&l, "src/mnt").is_none());
    assert!(disk_remote_listing_find(&l, b"src", b"none").is_none());
}

fn command() {
    let c = disk_remote_command(true).into_string().unwrap();
    assert!(c.contains("-maxdepth 0 -printf '%y %s %b %T@ %D %i %n .\\0'"));
    assert!(c.contains("-mindepth 1 -xdev -printf '%y %s %b %T@ %D %i %n %P\\0'"));
    let c = disk_remote_command(false).into_string().unwrap();
    assert!(!c.contains("-xdev"));
}
