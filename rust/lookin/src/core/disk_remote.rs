//! The tree of a remote machine's folder for a disk usage scan (see
//! disk_remote.h): find's records kept by folder as GStatBuf, in GHashTables
//! that disk_scan.c reads.

use crate::glib::{self, GHashTable, Gboolean};
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

extern "C" {
    fn g_ascii_strtoull(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> u64;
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

#[repr(C)]
pub struct DiskRemoteListing {
    dirs: *mut GHashTable, // folder rel -> (name -> GStatBuf*)
    root: GStatBuf,
    has_root: bool,
}

/// The shell command listing the folder, then every entry below it
#[no_mangle]
pub extern "C" fn disk_remote_command(one_filesystem: Gboolean) -> *mut c_char {
    let text = format!(
        "find \"$PWD\" -maxdepth 0 -printf '%y %s %b %T@ %D %i %n .\\0' 2>/dev/null && \
         find \"$PWD\" -mindepth 1{} -printf '%y %s %b %T@ %D %i %n %P\\0' 2>/dev/null; exit 0",
        if one_filesystem != 0 { " -xdev" } else { "" }
    );
    glib::strdup(text.as_bytes())
}

unsafe extern "C" fn table_unref(table: *mut c_void) {
    g_hash_table_unref(table.cast());
}

unsafe extern "C" fn free(p: *mut c_void) {
    glib::g_free(p);
}

#[no_mangle]
pub extern "C" fn disk_remote_listing_new() -> *mut DiskRemoteListing {
    // SAFETY: GLib calls; the listing is freed by disk_remote_listing_free()
    unsafe {
        let dirs = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(free), Some(table_unref));
        Box::into_raw(Box::new(DiskRemoteListing { dirs, root: std::mem::zeroed(), has_root: false }))
    }
}

/// # Safety
/// `l` is NULL or from disk_remote_listing_new()
#[no_mangle]
pub unsafe extern "C" fn disk_remote_listing_free(l: *mut DiskRemoteListing) {
    if l.is_null() {
        return;
    }
    let l = Box::from_raw(l);
    g_hash_table_unref(l.dirs);
}

/// Add one record: "<type> <size> <blocks> <mtime> <dev> <inode> <links> <path>"
///
/// # Safety
/// `l` is a listing, `record` NULL or a C string, `rel_out` NULL or writable
#[no_mangle]
pub unsafe extern "C" fn disk_remote_listing_add(l: *mut DiskRemoteListing, record: *const c_char, rel_out: *mut *const c_char) -> Gboolean {
    if record.is_null() || *record == 0 || *record.add(1) != b' ' as c_char {
        return 0;
    }
    let mut st: GStatBuf = std::mem::zeroed();
    st.st_mode = mode_of(*record as u8);
    let mut p = record.add(2);
    let mut v = [0u64; 6];
    for (i, slot) in v.iter_mut().enumerate() {
        let mut end: *mut c_char = null_mut();
        *slot = g_ascii_strtoull(p, &mut end, 10);
        if end.is_null() || end.cast_const() == p {
            return 0;
        }
        if i == 2 && *end == b'.' as c_char {
            // the date's fraction
            while *end != 0 && *end != b' ' as c_char {
                end = end.add(1);
            }
        }
        if *end != b' ' as c_char {
            return 0;
        }
        p = end.add(1);
    }
    if *p == 0 {
        return 0;
    }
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
    if !rel_out.is_null() {
        *rel_out = p;
    }
    let l = &mut *l;
    let path = CStr::from_ptr(p).to_bytes();
    if path == b"." {
        l.root = st;
        l.has_root = true;
        return 1;
    }
    let (dir, name) = match path.iter().rposition(|&c| c == b'/') {
        Some(slash) => (&path[..slash], &path[slash + 1..]),
        None => (&b""[..], path),
    };
    let dir = glib::strdup(dir);
    let mut entries = glib::g_hash_table_lookup(l.dirs, dir.cast()).cast::<GHashTable>();
    if entries.is_null() {
        entries = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(free), Some(free));
        glib::g_hash_table_insert(l.dirs, dir.cast(), entries.cast());
    } else {
        glib::g_free(dir.cast());
    }
    let copy = glib::g_malloc(std::mem::size_of::<GStatBuf>()).cast::<GStatBuf>();
    copy.write(st);
    glib::g_hash_table_replace(entries, glib::strdup(name).cast(), copy.cast());
    1
}

/// The folder itself, NULL if "." was not listed
///
/// # Safety
/// `l` is NULL or a listing
#[no_mangle]
pub unsafe extern "C" fn disk_remote_listing_root(l: *const DiskRemoteListing) -> *const GStatBuf {
    if !l.is_null() && (*l).has_root {
        &(*l).root
    } else {
        null()
    }
}

/// The entries of the folder rel (name -> GStatBuf*), NULL when none
///
/// # Safety
/// `l` is NULL or a listing, `rel` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn disk_remote_listing_dir(l: *const DiskRemoteListing, rel: *const c_char) -> *mut GHashTable {
    if l.is_null() {
        return null_mut();
    }
    let rel = if rel.is_null() { c"".as_ptr() } else { rel };
    glib::g_hash_table_lookup((*l).dirs, rel.cast()).cast()
}
