//! The tree read by a disk scan: its folders, finding and removing them,
//! the entries of a folder (see core/disk_scan.rs)

use super::{
    disk_age_of, disk_size_of, is_sep, tally_add, trimmed_path, DiskFile, DiskScan, DiskTally, AGE_COUNT, SEP,
    SIZE_COUNT,
};
use crate::glib;
use std::cell::RefCell;
use std::rc::Rc;

/// A folder in its tree: valid as long as the tree, even once the folder is
/// removed from it
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(u32);

/// A folder of the tree; its sizes count all that is below it
#[derive(Clone, Debug, Default)]
pub struct DiskNode {
    /// Its name (the root's: its whole path)
    pub name: Vec<u8>,
    /// The folder holding it, None for the root
    pub parent: Option<NodeId>,
    /// Its folders, largest first
    pub children: Vec<NodeId>,
    /// The largest files directly in it, largest first
    pub files: Vec<DiskFile>,
    pub size: u64,
    pub disk: u64,
    /// The files directly in it, listed or not
    pub files_size: u64,
    pub files_count: u64,
    pub n_files: u64,
    pub n_dirs: u64,
    pub mtime: i64,
    pub unreadable: bool,
    pub sizes: [DiskTally; SIZE_COUNT],
    pub ages: [DiskTally; AGE_COUNT],
}

impl DiskNode {
    /// A copy of the node's own values, without its folders and files
    pub(super) fn flat(&self) -> DiskNode {
        DiskNode { name: self.name.clone(), parent: None, children: Vec::new(), files: Vec::new(), ..*self }
    }

    /// The size of the files of the folder not listed
    pub fn other_files_size(&self) -> u64 {
        let listed = self.files.iter().fold(0u64, |a, f| a.wrapping_add(f.size));
        self.files_size.saturating_sub(listed)
    }

    /// The number of files of the folder not listed
    pub fn other_files_count(&self) -> u64 {
        self.files_count.saturating_sub(self.files.len() as u64)
    }
}

/// What a folder holds, as the charts draw it: a folder (dir), a file, or
/// several entries summed up (neither: count of them)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskEntry {
    pub size: u64,
    pub dir: Option<NodeId>,
    pub file: Option<Vec<u8>>,
    pub count: u64,
}

pub struct DiskTree {
    nodes: Vec<DiskNode>,
}

/// g_strsplit(rel, G_DIR_SEPARATOR_S, -1): no part for ""
fn split(rel: &[u8]) -> Vec<&[u8]> {
    if rel.is_empty() {
        Vec::new()
    } else {
        rel.split(|&c| c == SEP).collect()
    }
}

/// Is path at or below the folder dir?
fn path_inside(path: &[u8], dir: &[u8]) -> bool {
    path.starts_with(dir) && (path.len() == dir.len() || is_sep(path[dir.len()]))
}

impl DiskTree {
    pub const ROOT: NodeId = NodeId(0);

    /// A tree with its root only (its name: its path)
    pub fn new(root: &[u8]) -> DiskTree {
        DiskTree { nodes: vec![DiskNode { name: root.to_vec(), ..DiskNode::default() }] }
    }

    pub fn node(&self, id: NodeId) -> &DiskNode {
        &self.nodes[id.0 as usize]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut DiskNode {
        &mut self.nodes[id.0 as usize]
    }

    pub fn root(&self) -> &DiskNode {
        self.node(Self::ROOT)
    }

    /// A new empty folder, the last one of parent
    pub fn add(&mut self, parent: NodeId, name: &[u8]) -> NodeId {
        let id = NodeId(u32::try_from(self.nodes.len()).expect("fewer than 2^32 folders"));
        self.nodes.push(DiskNode { name: name.to_vec(), parent: Some(parent), ..DiskNode::default() });
        self.node_mut(parent).children.push(id);
        id
    }

    /// The folders of a folder, largest first
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = (NodeId, &DiskNode)> {
        self.node(id).children.iter().map(|&c| (c, self.node(c)))
    }

    /// Count child, read whole, in its parent
    pub(super) fn sum_up(&mut self, parent: NodeId, child: NodeId) {
        let c = self.node(child).flat();
        let n = self.node_mut(parent);
        n.size = n.size.wrapping_add(c.size);
        n.disk = n.disk.wrapping_add(c.disk);
        n.n_files = n.n_files.wrapping_add(c.n_files);
        n.n_dirs = n.n_dirs.wrapping_add(c.n_dirs + 1);
        tally_add(&mut n.sizes, &c.sizes, true);
        tally_add(&mut n.ages, &c.ages, true);
        n.mtime = n.mtime.max(c.mtime);
    }

    /// The folders of a folder: largest first, then by name
    pub(super) fn sort_children(&mut self, id: NodeId) {
        let mut children = std::mem::take(&mut self.node_mut(id).children);
        children.sort_by(|&a, &b| {
            let (a, b) = (self.node(a), self.node(b));
            b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name))
        });
        self.node_mut(id).children = children;
    }

    /// The path of a folder: its parents' names joined
    pub fn path(&self, id: NodeId) -> Vec<u8> {
        let n = self.node(id);
        match n.parent {
            Some(parent) => glib::build_filename(&self.path(parent), &n.name),
            None => n.name.clone(),
        }
    }

    /// The folder at parts below the root
    fn walk(&self, parts: &[&[u8]]) -> Option<NodeId> {
        parts
            .iter()
            .filter(|p| !p.is_empty())
            .try_fold(Self::ROOT, |id, part| self.children(id).find(|(_, c)| c.name == *part).map(|(c, _)| c))
    }

    /// The entries of a folder, largest first: its folders, its listed files
    /// and the others; past max (0: no limit), the smallest summed up in one
    pub fn entries(&self, id: NodeId, max: usize) -> Vec<DiskEntry> {
        let node = self.node(id);
        let folders = self.children(id).map(|(c, n)| DiskEntry { size: n.size, dir: Some(c), ..DiskEntry::default() });
        let files =
            node.files.iter().map(|f| DiskEntry { size: f.size, file: Some(f.name.clone()), ..DiskEntry::default() });
        let other =
            DiskEntry { size: node.other_files_size(), count: node.other_files_count(), ..DiskEntry::default() };
        let mut entries: Vec<DiskEntry> = folders.chain(files).chain([other]).filter(|e| e.size > 0).collect();
        entries.sort_by_key(|a| std::cmp::Reverse(a.size));
        if max > 0 && entries.len() > max {
            let mut rest = DiskEntry::default();
            for e in entries.drain(max - 1..) {
                rest.size = rest.size.wrapping_add(e.size);
                rest.count = rest.count.wrapping_add(e.count.max(1));
            }
            entries.push(rest);
        }
        entries
    }
}

impl DiskScan {
    /// The parts of path below the root, None when it is not below it
    fn parts_below_root<'a>(&self, path: &'a [u8]) -> Option<Vec<&'a [u8]>> {
        let root = self.root_path();
        let rest = path.strip_prefix(root)?;
        if rest.first().is_some_and(|&c| !is_sep(c)) && !root.last().is_some_and(|&c| is_sep(c)) {
            return None;
        }
        Some(split(&rest[rest.iter().take_while(|&&c| is_sep(c)).count()..]))
    }

    /// The folder of the tree at path
    pub fn find(&self, path: &[u8]) -> Option<NodeId> {
        self.tree.walk(&self.parts_below_root(&trimmed_path(path))?)
    }

    /// Take the folder or the listed file at path out of the tree and of the
    /// statistics (it was deleted); false when it is not there
    pub fn remove(&mut self, path: &[u8]) -> bool {
        let clean = trimmed_path(path);
        let parts = self.parts_below_root(&clean).unwrap_or_default();
        let Some((&name, above)) = parts.split_last() else { return false };
        let Some(parent) = self.tree.walk(above) else { return false };
        let (size, disk, files, dirs);
        let mut sizes = [DiskTally::default(); SIZE_COUNT];
        let mut ages = [DiskTally::default(); AGE_COUNT];
        let folder = self.tree.children(parent).position(|(_, c)| c.name == name);
        if let Some(index) = folder {
            let removed = self.tree.node_mut(parent).children.remove(index);
            let f = self.tree.node(removed);
            (size, disk, files, dirs) = (f.size, f.disk, f.n_files, f.n_dirs.wrapping_add(1));
            (sizes, ages) = (f.sizes, f.ages);
        } else {
            let p = self.tree.node_mut(parent);
            let Some(index) = p.files.iter().position(|f| f.name == name) else { return false };
            let f = p.files.remove(index);
            (size, disk, files, dirs) = (f.size, f.disk, 1, 0);
            let one = DiskTally { size, count: 1 };
            sizes[disk_size_of(size) as usize] = one;
            ages[disk_age_of(f.mtime, self.stats.now) as usize] = one;
            p.files_size = p.files_size.saturating_sub(size);
            p.files_count = p.files_count.saturating_sub(1);
        }
        let mut above = Some(parent);
        while let Some(id) = above {
            let n = self.tree.node_mut(id);
            n.size = n.size.saturating_sub(size);
            n.disk = n.disk.saturating_sub(disk);
            n.n_files = n.n_files.saturating_sub(files);
            n.n_dirs = n.n_dirs.saturating_sub(dirs);
            tally_add(&mut n.sizes, &sizes, false);
            tally_add(&mut n.ages, &ages, false);
            above = n.parent;
            if let Some(p) = above {
                self.tree.sort_children(p);
            }
        }
        let st = &mut self.stats;
        st.size = st.size.saturating_sub(size);
        st.disk = st.disk.saturating_sub(disk);
        st.n_files = st.n_files.saturating_sub(files);
        st.n_dirs = st.n_dirs.saturating_sub(dirs);
        tally_add(&mut st.sizes, &sizes, false);
        tally_add(&mut st.ages, &ages, false);
        st.n_excluded += 1;
        st.largest.retain(|f| !path_inside(&f.path, &clean));
        let listed = st.errors.len();
        st.errors.retain(|e| !path_inside(&e.path, &clean));
        st.n_errors = st.n_errors.saturating_sub((listed - st.errors.len()) as u64);
        true
    }
}

/// A folder of a scan that is over, as the views hold it (main thread). Each
/// method borrows the scan while it runs only.
#[derive(Clone)]
pub struct DiskFolder {
    scan: Rc<RefCell<DiskScan>>,
    id: NodeId,
}

impl PartialEq for DiskFolder {
    fn eq(&self, other: &DiskFolder) -> bool {
        self.id == other.id && Rc::ptr_eq(&self.scan, &other.scan)
    }
}

impl DiskFolder {
    pub fn new(scan: &Rc<RefCell<DiskScan>>, id: NodeId) -> DiskFolder {
        DiskFolder { scan: scan.clone(), id }
    }

    /// The folder scanned
    pub fn root(scan: &Rc<RefCell<DiskScan>>) -> DiskFolder {
        DiskFolder::new(scan, DiskTree::ROOT)
    }

    /// Another folder of the same scan
    pub fn at(&self, id: NodeId) -> DiskFolder {
        DiskFolder::new(&self.scan, id)
    }

    pub fn id(&self) -> NodeId {
        self.id
    }

    /// Run f on the tree and the folder's node; f must not change the scan
    /// nor call out to GTK
    pub fn read<R>(&self, f: impl FnOnce(&DiskTree, &DiskNode) -> R) -> R {
        let scan = self.scan.borrow();
        f(scan.tree(), scan.tree().node(self.id))
    }

    pub fn parent(&self) -> Option<DiskFolder> {
        self.read(|_, n| n.parent).map(|id| self.at(id))
    }

    pub fn path(&self) -> Vec<u8> {
        self.read(|tree, _| tree.path(self.id))
    }

    /// A copy of its values, without its folders and files
    pub fn values(&self) -> DiskNode {
        self.read(|_, n| n.flat())
    }

    pub fn entries(&self, max: usize) -> Vec<DiskEntry> {
        self.read(|tree, _| tree.entries(self.id, max))
    }
}
