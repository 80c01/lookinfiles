//! The tree read by a disk scan, once read: finding and removing folders,
//! the entries of a folder (see src/core/disk_scan.h)

use super::{
    disk_age_of, disk_size_of, is_sep, sort_children, tally_add, trimmed_path, DiskBigFile, DiskError, DiskFile, DiskNode, DiskScan, DiskTally, Work, AGE_COUNT,
    SEP, SIZE_COUNT,
};
use crate::glib::{self, cstr, GArray, GPtrArray, Gboolean};
use std::ffi::{c_char, c_uint, c_void};
use std::ptr::null_mut;

extern "C" {
    fn g_array_remove_index(array: *mut GArray, index: c_uint) -> *mut GArray;
    fn g_ptr_array_remove_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
    fn g_build_filenamev(args: *mut *mut c_char) -> *mut c_char;
}

/// DiskEntry
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskEntry {
    pub size: u64,
    pub dir: *mut DiskNode,
    pub file: *const c_char,
    pub count: u64,
}

/// The part of path below the root, None when it is not below it
fn below_root<'a>(w: &Work, path: &'a [u8]) -> Option<&'a [u8]> {
    let root = &w.root;
    let len = root.len();
    if !path.starts_with(root) {
        return None;
    }
    if path.len() > len && !is_sep(path[len]) && !is_sep(root[len - 1]) {
        return None;
    }
    let mut i = len;
    while i < path.len() && is_sep(path[i]) {
        i += 1;
    }
    Some(&path[i..])
}

/// g_strsplit(rel, G_DIR_SEPARATOR_S, -1): no part for ""
fn split(rel: &[u8]) -> Vec<&[u8]> {
    if rel.is_empty() {
        Vec::new()
    } else {
        rel.split(|&c| c == SEP).collect()
    }
}

unsafe fn child_named(node: *mut DiskNode, name: &[u8]) -> Option<(usize, *mut DiskNode)> {
    glib::ptr_array_items::<DiskNode>((*node).children).iter().enumerate().find(|(_, &c)| cstr((*c).name) == Some(name)).map(|(i, &c)| (i, c))
}

/// The folder at parts below the root, NULL if none
unsafe fn walk(w: &Work, parts: &[&[u8]]) -> *mut DiskNode {
    let mut node = w.tree;
    for part in parts {
        if node.is_null() {
            break;
        }
        if part.is_empty() {
            continue;
        }
        node = child_named(node, part).map_or(null_mut(), |(_, c)| c);
    }
    node
}

/// # Safety
/// `s` is NULL or a scan; `path` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn disk_scan_find(s: *mut DiskScan, path: *const c_char) -> *mut DiskNode {
    let (Some(s), Some(path)) = (s.as_ref(), cstr(path)) else { return null_mut() };
    let w = &*s.work.get();
    let clean = trimmed_path(path);
    match below_root(w, &clean) {
        Some(rel) => walk(w, &split(rel)),
        None => null_mut(),
    }
}

/// Is path at or below the folder dir?
fn path_inside(path: &[u8], dir: &[u8]) -> bool {
    path.starts_with(dir) && (path.len() == dir.len() || is_sep(path[dir.len()]))
}

/// Drop the largest files and the unreadable entries at or below path
unsafe fn drop_stats_below(w: &mut Work, path: &[u8]) {
    let st = &mut w.stats;
    for i in (0..(*st.largest).len).rev() {
        let f = &glib::array_items::<DiskBigFile>(st.largest)[i as usize];
        if !path_inside(cstr(f.path).unwrap_or_default(), path) {
            continue;
        }
        glib::g_free(f.path.cast());
        g_array_remove_index(st.largest, i);
    }
    for i in (0..(*st.errors).len).rev() {
        let e = &glib::array_items::<DiskError>(st.errors)[i as usize];
        if !path_inside(cstr(e.path).unwrap_or_default(), path) {
            continue;
        }
        glib::g_free(e.path.cast());
        glib::g_free(e.message.cast());
        g_array_remove_index(st.errors, i);
        if st.n_errors > 0 {
            st.n_errors -= 1;
        }
    }
}

/// # Safety
/// `s` is NULL or a scan, not running; `path` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn disk_scan_remove(s: *mut DiskScan, path: *const c_char) -> Gboolean {
    let (Some(s), Some(path)) = (s.as_ref(), cstr(path)) else { return 0 };
    let w = &mut *s.work.get();
    let clean = trimmed_path(path);
    let parts = match below_root(w, &clean) {
        Some(rel) if !rel.is_empty() => split(rel),
        _ => Vec::new(),
    };
    let n = parts.len();
    let parent = if n > 0 { walk(w, &parts[..n - 1]) } else { null_mut() };
    if parent.is_null() {
        return 0;
    }
    let name = parts[n - 1];
    let (size, disk, files, dirs);
    let mut sizes = [DiskTally::default(); SIZE_COUNT];
    let mut ages = [DiskTally::default(); AGE_COUNT];
    if let Some((index, folder)) = child_named(parent, name) {
        let f = &*folder;
        size = f.size;
        disk = f.disk;
        files = f.n_files;
        dirs = f.n_dirs.wrapping_add(1);
        sizes = f.sizes;
        ages = f.ages;
        g_ptr_array_remove_index((*parent).children, index as c_uint); // frees it
        if (*(*parent).children).len == 0 {
            glib::g_ptr_array_unref((*parent).children);
            (*parent).children = null_mut();
        }
    } else {
        let listed = glib::array_items::<DiskFile>((*parent).files);
        let Some(i) = listed.iter().position(|f| cstr(f.name) == Some(name)) else { return 0 };
        let f = &listed[i];
        size = f.size;
        disk = f.disk;
        files = 1;
        dirs = 0;
        let one = DiskTally { size: f.size, count: 1 };
        sizes[disk_size_of(f.size) as usize] = one;
        ages[disk_age_of(f.mtime, w.stats.now) as usize] = one;
        let p = &mut *parent;
        p.files_size = p.files_size.saturating_sub(f.size);
        if p.files_count > 0 {
            p.files_count -= 1;
        }
        glib::g_free(f.name.cast());
        g_array_remove_index(p.files, i as c_uint);
        if (*p.files).len == 0 {
            glib::g_array_unref(p.files);
            p.files = null_mut();
        }
    }
    let mut a = parent;
    while !a.is_null() {
        let n = &mut *a;
        n.size = n.size.saturating_sub(size);
        n.disk = n.disk.saturating_sub(disk);
        n.n_files = n.n_files.saturating_sub(files);
        n.n_dirs = n.n_dirs.saturating_sub(dirs);
        tally_add(&mut n.sizes, &sizes, false);
        tally_add(&mut n.ages, &ages, false);
        if !n.parent.is_null() {
            sort_children((*n.parent).children);
        }
        a = n.parent;
    }
    let st = &mut w.stats;
    st.size = st.size.saturating_sub(size);
    st.disk = st.disk.saturating_sub(disk);
    st.n_files = st.n_files.saturating_sub(files);
    st.n_dirs = st.n_dirs.saturating_sub(dirs);
    tally_add(&mut st.sizes, &sizes, false);
    tally_add(&mut st.ages, &ages, false);
    st.n_excluded += 1;
    drop_stats_below(w, &clean);
    1
}

/// # Safety
/// `node` is NULL or a node of a tree
#[no_mangle]
pub unsafe extern "C" fn disk_node_path(node: *const DiskNode) -> *mut c_char {
    if node.is_null() {
        return null_mut();
    }
    let mut parts: Vec<*mut c_char> = Vec::new();
    let mut n = node;
    while !n.is_null() {
        parts.push((*n).name);
        n = (*n).parent;
    }
    parts.reverse();
    parts.push(null_mut());
    g_build_filenamev(parts.as_mut_ptr())
}

/// # Safety
/// `node` is NULL or a node
#[no_mangle]
pub unsafe extern "C" fn disk_node_other_files_size(node: *const DiskNode) -> u64 {
    let Some(n) = node.as_ref() else { return 0 };
    let listed = glib::array_items::<DiskFile>(n.files).iter().fold(0u64, |a, f| a.wrapping_add(f.size));
    n.files_size.saturating_sub(listed)
}

/// # Safety
/// `node` is NULL or a node
#[no_mangle]
pub unsafe extern "C" fn disk_node_other_files_count(node: *const DiskNode) -> u64 {
    let Some(n) = node.as_ref() else { return 0 };
    let listed = if n.files.is_null() { 0 } else { (*n.files).len as u64 };
    n.files_count.saturating_sub(listed)
}

/// # Safety
/// `node` is NULL or a node
#[no_mangle]
pub unsafe extern "C" fn disk_node_entries(node: *mut DiskNode, max: c_uint) -> *mut GArray {
    let mut entries: Vec<DiskEntry> = Vec::new();
    if !node.is_null() {
        for &c in glib::ptr_array_items::<DiskNode>((*node).children) {
            if (*c).size > 0 {
                entries.push(DiskEntry { size: (*c).size, dir: c, file: std::ptr::null(), count: 0 });
            }
        }
        for f in glib::array_items::<DiskFile>((*node).files) {
            if f.size > 0 {
                entries.push(DiskEntry { size: f.size, dir: null_mut(), file: f.name, count: 0 });
            }
        }
        let other = DiskEntry { size: disk_node_other_files_size(node), dir: null_mut(), file: std::ptr::null(), count: disk_node_other_files_count(node) };
        if other.size > 0 {
            entries.push(other);
        }
        entries.sort_by(|a, b| b.size.cmp(&a.size));
        let max = max as usize;
        if max > 0 && entries.len() > max {
            let mut rest = DiskEntry { size: 0, dir: null_mut(), file: std::ptr::null(), count: 0 };
            for e in &entries[max - 1..] {
                rest.size = rest.size.wrapping_add(e.size);
                rest.count = rest.count.wrapping_add(if e.count > 0 { e.count } else { 1 });
            }
            entries.truncate(max - 1);
            entries.push(rest);
        }
    }
    glib::array_from(&entries)
}
