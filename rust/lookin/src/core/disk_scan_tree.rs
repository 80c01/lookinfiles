//! The tree read by a disk scan, once read: finding and removing folders,
//! the entries of a folder (see core/disk_scan.rs)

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

/// The index of the sub-folder of node named name
fn child_index(node: &DiskNode, name: &[u8]) -> Option<usize> {
    node.child_nodes().position(|c| c.name_bytes() == name)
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
        node = child_index(&*node, part).map_or(null_mut(), |i| glib::ptr_array_items::<DiskNode>((*node).children)[i]);
    }
    node
}

/// # Safety
/// `s` is NULL or a scan; `path` NULL or a C string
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
    if let Some(index) = child_index(&*parent, name) {
        let f = &*glib::ptr_array_items::<DiskNode>((*parent).children)[index];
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

impl DiskNode {
    /// The node's name (the root's: its whole path)
    pub fn name_bytes(&self) -> &[u8] {
        // SAFETY: name is NULL or a C string owned by the node
        unsafe { cstr(self.name) }.unwrap_or_default()
    }

    /// The folder holding this one, None for the root
    pub fn parent_node(&self) -> Option<&DiskNode> {
        // SAFETY: parent is NULL or the live node owning this one
        unsafe { self.parent.as_ref() }
    }

    /// The sub-folders, largest first
    pub fn child_nodes(&self) -> impl Iterator<Item = &DiskNode> {
        // SAFETY: children is NULL or an array of live nodes owned by this one
        unsafe { glib::ptr_array_items::<DiskNode>(self.children) }.iter().map(|&c| {
            // SAFETY: as above, never NULL
            unsafe { &*c }
        })
    }

    /// The files listed (the largest), largest first
    pub fn listed_files(&self) -> &[DiskFile] {
        // SAFETY: files is NULL or an array of DiskFile owned by the node
        unsafe { glib::array_items::<DiskFile>(self.files) }
    }
}

/// The path of a node: its parents' names joined
pub fn node_path(node: &DiskNode) -> Vec<u8> {
    let mut names = vec![node.name_bytes()];
    let mut n = node;
    while let Some(p) = n.parent_node() {
        names.push(p.name_bytes());
        n = p;
    }
    let mut path = Vec::new();
    for name in names.iter().rev() {
        path = if path.is_empty() { name.to_vec() } else { glib::build_filename(&path, name) };
    }
    path
}


/// The size of the files of node not listed
pub fn other_files_size(n: &DiskNode) -> u64 {
    let listed = n.listed_files().iter().fold(0u64, |a, f| a.wrapping_add(f.size));
    n.files_size.saturating_sub(listed)
}

/// The number of files of node not listed
pub fn other_files_count(n: &DiskNode) -> u64 {
    n.files_count.saturating_sub(n.listed_files().len() as u64)
}



/// The entries of node, largest first: its folders, its listed files and
/// the others; past max (0: no limit), the smallest summed up in one
pub fn node_entries(node: &DiskNode, max: usize) -> Vec<DiskEntry> {
    let mut entries: Vec<DiskEntry> = Vec::new();
    for c in node.child_nodes().filter(|c| c.size > 0) {
        entries.push(DiskEntry { size: c.size, dir: (c as *const DiskNode).cast_mut(), file: std::ptr::null(), count: 0 });
    }
    for f in node.listed_files().iter().filter(|f| f.size > 0) {
        entries.push(DiskEntry { size: f.size, dir: null_mut(), file: f.name, count: 0 });
    }
    let other = DiskEntry { size: other_files_size(node), dir: null_mut(), file: std::ptr::null(), count: other_files_count(node) };
    if other.size > 0 {
        entries.push(other);
    }
    entries.sort_by(|a, b| b.size.cmp(&a.size));
    if max > 0 && entries.len() > max {
        let mut rest = DiskEntry { size: 0, dir: null_mut(), file: std::ptr::null(), count: 0 };
        for e in &entries[max - 1..] {
            rest.size = rest.size.wrapping_add(e.size);
            rest.count = rest.count.wrapping_add(if e.count > 0 { e.count } else { 1 });
        }
        entries.truncate(max - 1);
        entries.push(rest);
    }
    entries
}

