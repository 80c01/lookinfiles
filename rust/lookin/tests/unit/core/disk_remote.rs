//! disk_remote: find's records kept by folder.

use crate::support::Suite;
use lookin::core::disk_remote::{
    disk_remote_command, disk_remote_listing_add, disk_remote_listing_dir, disk_remote_listing_find, disk_remote_listing_new,
    disk_remote_listing_root, DiskRemoteListing,
};

pub const SUITE: Suite = Suite { name: "disk_remote", display: false, cases: &[("listing", listing), ("command", command)], ..Suite::BASE };

/// GStatBuf (struct stat; see disk_remote.rs)
type GStatBuf = libc::stat;

fn add(l: &mut DiskRemoteListing, record: &str) -> bool {
    disk_remote_listing_add(l, record.as_bytes()).is_some()
}

/// The number of entries of a folder (None: no such folder)
fn dir_len(l: &DiskRemoteListing, rel: &str) -> Option<usize> {
    disk_remote_listing_dir(l, rel.as_bytes()).map(|e| e.len())
}

fn lookup<'a>(l: &'a DiskRemoteListing, rel: &str, name: &str) -> &'a GStatBuf {
    let found = disk_remote_listing_find(l, rel.as_bytes(), name.as_bytes());
    // The same as the folder's entries give
    let listed = disk_remote_listing_dir(l, rel.as_bytes()).and_then(|e| e.into_iter().find(|(n, _)| n.to_bytes() == name.as_bytes()));
    assert_eq!(found.map(|f| f as *const GStatBuf), listed.map(|(_, f)| f as *const GStatBuf));
    found.expect(name)
}

fn is(mode: libc::mode_t, kind: libc::mode_t) -> bool {
    mode & libc::S_IFMT == kind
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
    assert!(is(root.st_mode, libc::S_IFDIR));
    assert_eq!(root.st_dev as u64, 2049);

    assert_eq!(dir_len(&l, ""), Some(2));
    let f = lookup(&l, "", "a b.txt");
    assert!(is(f.st_mode, libc::S_IFREG));
    assert_eq!(f.st_size as i64, 14);
    assert_eq!(f.st_blocks as i64, 8);
    assert_eq!(f.st_mtime as i64, 1795343863);
    assert_eq!(f.st_ino as u64, 13);
    assert_eq!(f.st_nlink as u64, 2);

    assert_eq!(dir_len(&l, "src"), Some(2));
    assert!(is(lookup(&l, "src", "link").st_mode, libc::S_IFLNK));
    assert_eq!(lookup(&l, "src", "mnt").st_dev as u64, 77);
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
