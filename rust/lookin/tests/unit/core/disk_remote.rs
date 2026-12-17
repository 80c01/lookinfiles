//! disk_remote: find's records kept by folder.

use crate::support::{cstr, owned, Suite};
use glib::ffi::{g_hash_table_lookup, g_hash_table_size, GHashTable};
use lookin::core::disk_remote::{
    disk_remote_command, disk_remote_listing_add, disk_remote_listing_dir, disk_remote_listing_free, disk_remote_listing_new,
    disk_remote_listing_root, DiskRemoteListing,
};
use std::ffi::c_char;

pub const SUITE: Suite = Suite { name: "disk_remote", display: false, cases: &[("listing", listing), ("command", command)], ..Suite::BASE };

/// GStatBuf (struct stat; see disk_remote.rs)
type GStatBuf = libc::stat;

fn add(l: *mut DiskRemoteListing, record: &str, rel: Option<&mut *const c_char>) -> bool {
    let r = cstr(record);
    let out = rel.map_or(std::ptr::null_mut(), |p| p as *mut *const c_char);
    // SAFETY: a live listing, a C string, out NULL or a pointer to fill
    unsafe { disk_remote_listing_add(l, r.as_ptr(), out) != 0 }
}

fn dir(l: *mut DiskRemoteListing, rel: &str) -> *mut GHashTable {
    let r = cstr(rel);
    // SAFETY: a live listing, a C string; the table stays the listing's
    unsafe { disk_remote_listing_dir(l, r.as_ptr()).cast() }
}

fn lookup<'a>(table: *mut GHashTable, name: &str) -> &'a GStatBuf {
    let n = cstr(name);
    // SAFETY: a table of name -> GStatBuf the listing keeps
    let p = unsafe { g_hash_table_lookup(table, n.as_ptr().cast()) } as *const GStatBuf;
    assert!(!p.is_null());
    // SAFETY: a GStatBuf living as long as the listing
    unsafe { &*p }
}

fn is(mode: libc::mode_t, kind: libc::mode_t) -> bool {
    mode & libc::S_IFMT == kind
}

fn listing() {
    let l = disk_remote_listing_new();
    // SAFETY: a live listing
    assert!(unsafe { disk_remote_listing_root(l) }.is_null());
    let mut rel: *const c_char = std::ptr::null();
    assert!(add(l, "d 4096 8 1795343863.2176861390 2049 12 5 .", Some(&mut rel)));
    // SAFETY: a string the listing keeps
    assert_eq!(unsafe { crate::support::borrowed(rel) }, Some("."));
    assert!(add(l, "f 14 8 1795343863.2 2049 13 2 a b.txt", None));
    assert!(add(l, "d 4096 8 1795343800 2049 14 2 src", None));
    assert!(add(l, "l 7 0 1795343800 2049 15 1 src/link", None));
    assert!(add(l, "d 4096 8 1795343800 77 16 2 src/mnt", None));
    assert!(!add(l, "f 14", None));
    assert!(!add(l, "f x 8 1 2 3 4 n", None));
    assert!(!add(l, "", None));

    // SAFETY: a live listing; its root lives as long
    let root = unsafe { disk_remote_listing_root(l) } as *const GStatBuf;
    assert!(!root.is_null());
    // SAFETY: not NULL
    let root = unsafe { &*root };
    assert!(is(root.st_mode, libc::S_IFDIR));
    assert_eq!(root.st_dev as u64, 2049);

    let top = dir(l, "");
    // SAFETY: a live table
    assert_eq!(unsafe { g_hash_table_size(top) }, 2);
    let f = lookup(top, "a b.txt");
    assert!(is(f.st_mode, libc::S_IFREG));
    assert_eq!(f.st_size as i64, 14);
    assert_eq!(f.st_blocks as i64, 8);
    assert_eq!(f.st_mtime as i64, 1795343863);
    assert_eq!(f.st_ino as u64, 13);
    assert_eq!(f.st_nlink as u64, 2);

    let src = dir(l, "src");
    // SAFETY: a live table
    assert_eq!(unsafe { g_hash_table_size(src) }, 2);
    assert!(is(lookup(src, "link").st_mode, libc::S_IFLNK));
    assert_eq!(lookup(src, "mnt").st_dev as u64, 77);
    assert!(dir(l, "src/mnt").is_null());
    // SAFETY: freed once
    unsafe { disk_remote_listing_free(l) };
}

fn command() {
    // SAFETY: strings handed over
    let c = unsafe { owned(disk_remote_command(1)) }.unwrap();
    assert!(c.contains("-maxdepth 0 -printf '%y %s %b %T@ %D %i %n .\\0'"));
    assert!(c.contains("-mindepth 1 -xdev -printf '%y %s %b %T@ %D %i %n %P\\0'"));
    // SAFETY: as above
    let c = unsafe { owned(disk_remote_command(0)) }.unwrap();
    assert!(!c.contains("-xdev"));
}
