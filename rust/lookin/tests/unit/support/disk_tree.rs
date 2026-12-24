//! A tree of folders made by hand, as a disk scan reads it.

use lookin::core::disk_scan::{DiskFile, DiskFolder, DiskNode, DiskScan, DiskTree, NodeId};
use std::cell::RefCell;
use std::rc::Rc;

pub const ROOT: NodeId = DiskTree::ROOT;

pub struct TestTree(Rc<RefCell<DiskScan>>);

impl TestTree {
    pub fn new(root: &str) -> TestTree {
        TestTree(Rc::new(RefCell::new(DiskScan::new(root.as_bytes(), true))))
    }

    /// A folder more in parent (sizes are not summed up)
    pub fn dir(&self, parent: NodeId, name: &str, size: u64) -> NodeId {
        let id = self.0.borrow_mut().tree_mut().add(parent, name.as_bytes());
        self.edit(id, |n| n.size = size);
        id
    }

    /// A listed file more in dir, counted there
    pub fn file(&self, dir: NodeId, name: &str, size: u64) {
        self.edit(dir, |n| {
            n.files.push(DiskFile { name: name.into(), size, disk: size, mtime: 1700000000 });
            n.files_count += 1;
            n.files_size += size;
            n.n_files += 1;
        });
    }

    pub fn edit(&self, id: NodeId, f: impl FnOnce(&mut DiskNode)) {
        f(self.0.borrow_mut().tree_mut().node_mut(id));
    }

    pub fn folder(&self, id: NodeId) -> DiskFolder {
        DiskFolder::new(&self.0, id)
    }
}

/// The name of a folder
pub fn name_of(folder: &DiskFolder) -> String {
    folder.read(|_, n| String::from_utf8(n.name.clone()).unwrap())
}
