//! The tree of a remote machine's folder for a disk usage scan (see
//! disk_remote.rs): find's records kept by folder as GStatBuf, in GHashTables
//! that disk_scan.c reads.

use crate::glib::{self, GHashTable};
use std::ffi::{c_void, CStr, CString};

extern "C" {
    fn g_hash_table_unref(table: *mut GHashTable);
}

/// GStatBuf: struct stat, or struct _stat64 on 64-bit Windows (the layout of
/// the libc crate's stat there)
type GStatBuf = libc::stat;

#[cfg(all(windows, target_pointer_width = "64"))]
const _: () = assert!(std::mem::size_of::<GStatBuf>() == 56 && std::mem::offset_of!(GStatBuf, st_mtime) == 40);

#[cfg(windows)]
mod modes {
    // <sys/stat.h> of MinGW-w64
    pub const S_IFREG: u16 = 0o10_0000;
    pub const S_IFDIR: u16 = 0o4_0000;
    pub const S_IFIFO: u16 = 0o1_0000;
    pub const S_IFCHR: u16 = 0o2_0000;
    pub const S_IFBLK: u16 = 0o3_0000;
}

/// The mode of find's %y type
#[cfg(not(windows))]
fn mode_of(kind: u8) -> libc::mode_t {
    match kind {
        b'f' => libc::S_IFREG,
        b'd' => libc::S_IFDIR,
        b'l' => libc::S_IFLNK,
        b'p' => libc::S_IFIFO,
        b's' => libc::S_IFSOCK,
        b'b' => libc::S_IFBLK,
        _ => libc::S_IFCHR,
    }
}

/// The mode of find's %y type (no links or sockets in GStatBuf on Windows)
#[cfg(windows)]
fn mode_of(kind: u8) -> u16 {
    match kind {
        b'f' | b'l' => modes::S_IFREG,
        b'd' => modes::S_IFDIR,
        b'p' => modes::S_IFIFO,
        b'b' => modes::S_IFBLK,
        _ => modes::S_IFCHR,
    }
}

/// The records of a listing by folder: rel -> (name -> GStatBuf), in
/// GHashTables (iterated in their order, as the C did)
pub struct DiskRemoteListing {
    dirs: *mut GHashTable, // owned
    root: Option<GStatBuf>,
}

/// The shell command listing the folder, then every entry below it
pub fn disk_remote_command(one_filesystem: bool) -> CString {
    let text = format!(
        "find \"$PWD\" -maxdepth 0 -printf '%y %s %b %T@ %D %i %n .\\0' 2>/dev/null && \
         find \"$PWD\" -mindepth 1{} -printf '%y %s %b %T@ %D %i %n %P\\0' 2>/dev/null; exit 0",
        if one_filesystem { " -xdev" } else { "" }
    );
    glib::cstring(text.as_bytes())
}

unsafe extern "C" fn table_unref(table: *mut c_void) {
    g_hash_table_unref(table.cast());
}

/// A new GHashTable of C strings to g_free() -> values freed by value_free
fn table_new(value_free: gtk4::glib::ffi::GDestroyNotify) -> *mut GHashTable {
    // SAFETY: GLib's string hash and equality, our free functions
    unsafe { glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), value_free) }
}

/// The value of a C string key, NULL when none
fn table_lookup(table: *mut GHashTable, key: &[u8]) -> *mut c_void {
    let key = glib::cstring(key);
    // SAFETY: a live table of ours; a C string
    unsafe { glib::g_hash_table_lookup(table, key.as_ptr().cast()) }
}

impl Drop for DiskRemoteListing {
    fn drop(&mut self) {
        // SAFETY: the listing's own table, unreffed once
        unsafe { g_hash_table_unref(self.dirs) };
    }
}

pub fn disk_remote_listing_new() -> DiskRemoteListing {
    DiskRemoteListing { dirs: table_new(Some(table_unref)), root: None }
}

/// Add one record: "<type> <size> <blocks> <mtime> <dev> <inode> <links>
/// <path>" (cut at a NUL); its path when it is one
pub fn disk_remote_listing_add<'a>(l: &mut DiskRemoteListing, record: &'a [u8]) -> Option<&'a [u8]> {
    let record = glib::until_nul(record);
    if record.get(1) != Some(&b' ') {
        return None;
    }
    let mut p = 2;
    let mut v = [0u64; 6];
    for (i, slot) in v.iter_mut().enumerate() {
        let (value, read) = glib::ascii_strtoull(&record[p..], 10);
        if read == 0 {
            return None;
        }
        *slot = value;
        let mut end = p + read;
        if i == 2 && record.get(end) == Some(&b'.') {
            // the date's fraction
            while end < record.len() && record[end] != b' ' {
                end += 1;
            }
        }
        if record.get(end) != Some(&b' ') {
            return None;
        }
        p = end + 1;
    }
    if p >= record.len() {
        return None;
    }
    let path = &record[p..];
    let (dir, name) = match path.iter().rposition(|&c| c == b'/') {
        Some(slash) => (&path[..slash], &path[slash + 1..]),
        None => (&b""[..], path),
    };
    // SAFETY: plain data, zeroes valid; our tables, whose keys and values
    // are new copies they own
    unsafe {
        let mut st: GStatBuf = std::mem::zeroed();
        st.st_mode = mode_of(record[0]);
        st.st_size = v[0] as _;
        #[cfg(not(windows))]
        {
            st.st_blocks = v[1] as _;
        }
        st.st_mtime = v[2] as _;
        st.st_dev = v[3] as _;
        st.st_ino = v[4] as _;
        #[cfg(not(windows))]
        {
            st.st_nlink = v[5] as _;
        }
        #[cfg(windows)]
        {
            st.st_nlink = v[5].min(i16::MAX as u64) as i16;
        }
        if path == b"." {
            l.root = Some(st);
            return Some(path);
        }
        let mut entries = table_lookup(l.dirs, dir).cast::<GHashTable>();
        if entries.is_null() {
            entries = table_new(Some(glib::g_free));
            glib::g_hash_table_insert(l.dirs, glib::strdup(dir).cast(), entries.cast());
        }
        let copy = glib::g_malloc(std::mem::size_of::<GStatBuf>()).cast::<GStatBuf>();
        copy.write(st);
        glib::g_hash_table_replace(entries, glib::strdup(name).cast(), copy.cast());
    }
    Some(path)
}

/// The folder itself, None if "." was not listed
pub fn disk_remote_listing_root(l: &DiskRemoteListing) -> Option<&GStatBuf> {
    l.root.as_ref()
}

/// The entries of the folder rel (name, its stat) in the table's order,
/// None when none
pub fn disk_remote_listing_dir<'a>(l: &'a DiskRemoteListing, rel: &[u8]) -> Option<Vec<(&'a CStr, &'a GStatBuf)>> {
    let entries = table_lookup(l.dirs, rel).cast::<GHashTable>();
    if entries.is_null() {
        return None;
    }
    // SAFETY: a table of the listing: C string keys, GStatBuf values, all
    // kept as long as the listing is not changed (borrowed here)
    unsafe {
        let pairs = glib::hash_table_pairs(entries);
        Some(pairs.into_iter().map(|(k, v)| (CStr::from_ptr(k.cast()), &*v.cast::<GStatBuf>())).collect())
    }
}

/// The stat of name in the folder rel
pub fn disk_remote_listing_find<'a>(l: &'a DiskRemoteListing, rel: &[u8], name: &[u8]) -> Option<&'a GStatBuf> {
    let entries = table_lookup(l.dirs, rel).cast::<GHashTable>();
    if entries.is_null() {
        return None;
    }
    let found = table_lookup(entries, name).cast::<GStatBuf>();
    // SAFETY: NULL or a GStatBuf the listing keeps while borrowed
    unsafe { found.as_ref() }
}
