//! The room of a git work tree in a disk scan (see git/git_space.rs)
#![forbid(unsafe_code)]

use crate::core::disk_remote::{DiskKind, DiskStat};
use crate::core::disk_scan::{DiskScan, DiskTally, DiskTree, NodeId};
use crate::core::vfs::vfs_is_remote;
use crate::git::git_remote::{git_remote_list_files_by_kind, git_remote_top};
use crate::git::git_utils::FileTracking;
use crate::git::git_utils::{canonical, find_git_root, list_files_by_kind, path_prefix};
use crate::glib::{self};
use gtk4::gio;
use gtk4::prelude::*;
use std::collections::{HashMap, HashSet};

/// GIT_SPACE_TOP
const TOP: usize = 10;

/// A file or a folder of a work tree, and its room
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitSpaceEntry {
    /// Full path
    pub path: Vec<u8>,
    pub size: u64,
    pub count: u64,
    pub dir: bool,
}

/// The room of a git work tree in a disk scan
#[derive(Default)]
pub struct GitSpace {
    /// The top of the work tree
    pub top: Vec<u8>,
    /// The top as shown (a remote machine's: machine:path), None: top
    pub top_shown: Option<Vec<u8>>,
    /// The folder scanned is below the top
    pub inside: bool,
    pub tracked: DiskTally,
    pub untracked: DiskTally,
    pub ignored: DiskTally,
    pub history: DiskTally,
    pub nested: DiskTally,
    /// The largest ignored entries, largest first (GIT_SPACE_TOP)
    pub ignored_top: Vec<GitSpaceEntry>,
    /// The largest tracked files, largest first (GIT_SPACE_TOP)
    pub tracked_top: Vec<GitSpaceEntry>,
}

struct Ctx<'a> {
    scan: &'a DiskScan,
    // the root below the top, '/'-separated with a final '/', "" when the
    // root is the top
    prefix: Vec<u8>,
    cancel: Option<&'a gio::Cancellable>,
    space: GitSpace,
    dirs: HashMap<Vec<u8>, NodeId>, // folder below the root ("" the root)
    listed: HashSet<Vec<u8>>,       // files listed, below the root
    holders: HashSet<Vec<u8>>,      // folders holding a listed file or a nested repository
    nested: HashSet<Vec<u8>>,       // folders of the nested repositories
    inodes: HashSet<(u64, u64)>,    // files with several links counted
}

fn join(rel: &[u8], name: &[u8]) -> Vec<u8> {
    if rel.is_empty() {
        name.to_vec()
    } else {
        [rel, b"/", name].concat()
    }
}

/// Every folder of the tree, by its path below the root
fn index_dirs(dirs: &mut HashMap<Vec<u8>, NodeId>, tree: &DiskTree, node: NodeId, rel: &[u8]) {
    dirs.insert(rel.to_vec(), node);
    for (id, c) in tree.children(node) {
        index_dirs(dirs, tree, id, &join(rel, &c.name));
    }
}

/// rel's folder and the folders above it hold something listed
fn add_holders(holders: &mut HashSet<Vec<u8>>, rel: &[u8]) {
    let mut dir = rel;
    loop {
        dir = match dir.iter().rposition(|&c| c == b'/') {
            Some(i) => &dir[..i],
            None => b"",
        };
        if !holders.insert(dir.to_vec()) || dir.is_empty() {
            break; // the ones above are in
        }
    }
}

/// Keep e among the GIT_SPACE_TOP largest of top (largest first)
fn keep_largest(top: &mut Vec<GitSpaceEntry>, e: GitSpaceEntry) {
    let mut at = top.len();
    while at > 0 && top[at - 1].size < e.size {
        at -= 1;
    }
    if at >= TOP {
        return;
    }
    top.insert(at, e);
    top.truncate(TOP);
}

/// root/rel, as g_build_filename() joins them
fn build(root: &[u8], rel: &[u8]) -> Vec<u8> {
    glib::build_filename(root, rel)
}

impl Ctx<'_> {
    fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.is_cancelled())
    }

    /// A file of the work tree listed: rel below the top, its kind; false to
    /// stop (cancelled)
    fn file_found(&mut self, rel: &[u8], kind: FileTracking) -> bool {
        if self.is_cancelled() {
            return false;
        }
        if !self.prefix.is_empty() && !rel.starts_with(&self.prefix) {
            return true; // beside the root
        }
        let mut r = &rel[self.prefix.len()..];
        while let [head @ .., b'/'] = r {
            r = head; // "repo/": a nested repository
        }
        if r.is_empty() {
            return true;
        }
        let parent = match r.iter().rposition(|&ch| ch == b'/') {
            Some(i) => &r[..i],
            None => b"",
        };
        if !self.dirs.contains_key(parent) {
            return true; // excluded, another filesystem...
        }
        let full = build(self.scan.root_path(), r);
        let Some(st) = scan_lstat(self.scan, &full) else { return true };
        let sp = &mut self.space;
        if st.kind == DiskKind::Dir {
            // a submodule or a repository of its own
            if let Some(&node) = self.dirs.get(r) {
                if self.nested.insert(r.to_vec()) {
                    let n = self.scan.tree().node(node);
                    sp.nested.size = sp.nested.size.wrapping_add(n.size);
                    sp.nested.count = sp.nested.count.wrapping_add(n.n_files);
                    add_holders(&mut self.holders, r);
                }
            }
            return true;
        }
        let regular = st.kind == DiskKind::File;
        if !regular && st.kind != DiskKind::Symlink {
            return true;
        }
        if regular && st.nlink > 1 && !self.inodes.insert((st.dev, st.ino)) {
            // the scan counts a file once
            return true;
        }
        let size = st.size;
        let t = if kind == FileTracking::Tracked { &mut sp.tracked } else { &mut sp.untracked };
        t.size = t.size.wrapping_add(size);
        if regular {
            t.count += 1;
        }
        add_holders(&mut self.holders, r);
        if kind == FileTracking::Tracked && regular && size > 0 {
            keep_largest(&mut sp.tracked_top, GitSpaceEntry { path: full, size, count: 1, dir: false });
        }
        self.listed.insert(r.to_vec());
        true
    }
}

/// The lstat() of full through the scan (its machine), None if excluded or
/// gone
fn scan_lstat(scan: &DiskScan, full: &[u8]) -> Option<DiskStat> {
    if scan.is_excluded(full) {
        None
    } else {
        scan.lstat(full)
    }
}

impl Ctx<'_> {
    /// The ignored entries below node (at rel): the folders holding nothing
    /// listed, and the files kept by the scan that are not listed
    fn find_ignored(&self, node: NodeId, rel: &[u8], out: &mut Vec<GitSpaceEntry>) {
        let tree = self.scan.tree();
        for (id, child) in tree.children(node) {
            let crel = join(rel, &child.name);
            let history = !self.space.inside && rel.is_empty() && child.name == b".git";
            if history || self.nested.contains(&crel) {
                // counted apart
            } else if self.holders.contains(&crel) {
                self.find_ignored(id, &crel, out);
            } else if child.size > 0 {
                out.push(GitSpaceEntry {
                    path: build(self.scan.root_path(), &crel),
                    size: child.size,
                    count: child.n_files,
                    dir: true,
                });
            }
        }
        for f in &tree.node(node).files {
            if f.size == 0 {
                continue;
            }
            let frel = join(rel, &f.name);
            if !self.listed.contains(&frel) {
                out.push(GitSpaceEntry {
                    path: build(self.scan.root_path(), &frel),
                    size: f.size,
                    count: 1,
                    dir: false,
                });
            }
        }
    }
}

/// The room of the git work tree holding the folder of a scan that ran:
/// None outside one, or when cancelled
pub fn git_space_compute(scan: &DiskScan, cancel: Option<&gio::Cancellable>) -> Option<GitSpace> {
    let canon = canonical(scan.root_path());
    // git run on the machine, the sizes from the scan's listing
    let remote = vfs_is_remote(&canon);
    let top = if remote { git_remote_top(&canon, cancel) } else { find_git_root(&canon) }?;
    let mut c = Ctx {
        scan,
        prefix: path_prefix(&top, &canon),
        cancel,
        space: GitSpace { inside: canon != top, top: top.clone(), ..GitSpace::default() },
        dirs: HashMap::new(),
        listed: HashSet::new(),
        holders: HashSet::new(),
        nested: HashSet::new(),
        inodes: HashSet::new(),
    };
    index_dirs(&mut c.dirs, scan.tree(), DiskTree::ROOT, b"");

    let listed = if remote {
        git_remote_list_files_by_kind(&top, &mut |rel, kind| c.file_found(rel, kind), cancel)
    } else {
        list_files_by_kind(&top, false, &mut |rel, kind| c.file_found(rel, kind))
    };
    if !listed || c.is_cancelled() {
        return None;
    }
    let s = &mut c.space;
    if !s.inside {
        if let Some(&git) = c.dirs.get(&b".git"[..]) {
            s.history = {
                let n = scan.tree().node(git);
                DiskTally { size: n.size, count: n.n_files }
            };
        }
    }
    let size = s.tracked.size.wrapping_add(s.untracked.size).wrapping_add(s.history.size).wrapping_add(s.nested.size);
    let count =
        s.tracked.count.wrapping_add(s.untracked.count).wrapping_add(s.history.count).wrapping_add(s.nested.count);
    s.ignored.size = scan.tree().root().size.saturating_sub(size);
    s.ignored.count = scan.tree().root().n_files.saturating_sub(count);
    let mut all = Vec::new();
    c.find_ignored(DiskTree::ROOT, b"", &mut all);
    all.sort_by_key(|a| std::cmp::Reverse(a.size));
    all.truncate(TOP);
    c.space.ignored_top = all;
    Some(c.space)
}
