//! Archives as folders in the explorer (explorer/archive_tree.rs): a
//! file row of a browsable archive has children; its entries are listed in
//! a worker thread and become "arc_dir" rows (containers, already loaded)
//! and "arc_file" rows (leaves) whose path is "<archive>!/<entry name>".
//! Selecting an "arc_file" row extracts the entry to the cache in a worker
//! thread and previews that copy. Read-only.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Explorer};
use crate::explorer::explorer_row::RowObj;
use crate::formats::archive_extract::{archive_extract_cache_path, archive_extract_clean_path, archive_extract_entry};
use crate::formats::archive_listing::archive_list;
use crate::formats::archive_listing::EntryKind;
use crate::gettext::tr;
use crate::glib as g;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::collections::{HashMap, HashSet};

/// Entries kept in the tree, and the largest entry extracted for a preview
const MAX_ENTRIES: u32 = 20000;
const MAX_EXTRACT: u64 = 128 * 1024 * 1024;

thread_local! {
    /// The archive rows being listed
    static LOADING: std::cell::RefCell<Vec<glib::WeakRef<RowObj>>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl RowObj {
    fn archive_is_loading(&self) -> bool {
        LOADING.with_borrow(|l| l.iter().any(|w| w.upgrade().as_ref() == Some(self)))
    }

    fn set_archive_loading(&self, loading: bool) {
        LOADING.with_borrow_mut(|l| {
            l.retain(|w| w.upgrade().is_some_and(|r| r != *self));
            if loading {
                l.push(self.downgrade());
            }
        });
    }

    /// Whether the archive of row is being listed
    pub fn is_archive_listing(&self) -> bool {
        self.archive_is_loading()
    }

    /// An archive file row (a file with children)
    pub fn is_archive(&self) -> bool {
        self.is("file") && self.is_container()
    }

    /// A row inside an archive ("arc_dir" or "arc_file")
    pub fn is_archive_entry(&self) -> bool {
        self.is("arc_dir") || self.is("arc_file")
    }

    /// The archive row above an entry
    fn archive_of(&self) -> Option<RowObj> {
        let mut r = self.parent();
        while let Some(p) = r {
            if p.is_archive() {
                return Some(p);
            }
            r = p.parent();
        }
        None
    }
}

// ---- Listing ----------------------------------------------------------

struct ArcNode {
    name: Vec<u8>,
    /// entry name as stored (files), None for folders
    orig: Option<Vec<u8>>,
    /// path from the archive root, no '/' at the ends
    clean: Vec<u8>,
    is_dir: bool,
    /// folders only
    kids: Vec<Box<ArcNode>>,
}

impl ArcNode {
    fn new(name: &[u8], clean: &[u8], orig: Option<&[u8]>, is_dir: bool) -> Box<ArcNode> {
        Box::new(ArcNode {
            name: name.to_vec(),
            clean: clean.to_vec(),
            orig: orig.map(<[u8]>::to_vec),
            is_dir,
            kids: Vec::new(),
        })
    }

    fn sort(&mut self) {
        if !self.is_dir {
            return;
        }
        self.kids.sort_by(|x, y| {
            if x.is_dir != y.is_dir {
                return if x.is_dir { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
            }
            g::utf8_collate(&g::casefold(&x.name), &g::casefold(&y.name)).cmp(&0)
        });
        for k in &mut self.kids {
            k.sort();
        }
    }
}

/// The tree being built: its nodes, kids by index (root: 0), and the
/// folder node of each clean path
struct Builder {
    nodes: Vec<Option<Box<ArcNode>>>,
    kids: Vec<Vec<usize>>,
    dirs: HashMap<Vec<u8>, usize>,
}

impl Builder {
    fn new() -> Builder {
        Builder { nodes: vec![Some(ArcNode::new(b"", b"", None, true))], kids: vec![Vec::new()], dirs: HashMap::new() }
    }

    fn add(&mut self, parent: usize, node: Box<ArcNode>) -> usize {
        self.nodes.push(Some(node));
        self.kids.push(Vec::new());
        let i = self.nodes.len() - 1;
        self.kids[parent].push(i);
        i
    }

    /// Folder node for clean path (created with its ancestors)
    fn ensure_dir(&mut self, clean: &[u8]) -> usize {
        if let Some(&found) = self.dirs.get(clean) {
            return found;
        }
        let slash = clean.iter().rposition(|&c| c == b'/');
        let parent = match slash {
            Some(i) => self.ensure_dir(&clean[..i]),
            None => 0,
        };
        let name = match slash {
            Some(i) => &clean[i + 1..],
            None => clean,
        };
        let i = self.add(parent, ArcNode::new(name, clean, None, true));
        self.dirs.insert(clean.to_vec(), i);
        i
    }

    /// Node i with its kids in place, in the order they came
    fn take(&mut self, i: usize) -> Box<ArcNode> {
        let mut node = self.nodes[i].take().unwrap_or_else(|| ArcNode::new(b"", b"", None, true));
        for k in std::mem::take(&mut self.kids[i]) {
            let kid = self.take(k);
            node.kids.push(kid);
        }
        node
    }
}

/// What a listing brings back
struct ListData {
    root: Option<Box<ArcNode>>,
    incomplete: bool,
    error: Option<String>,
}

fn list_thread(archive: &[u8]) -> ListData {
    let mut d = ListData { root: None, incomplete: false, error: None };
    let l = match archive_list(archive, MAX_ENTRIES, None) {
        Ok(l) => l,
        Err(e) => {
            // The message was a C string; none: no error was set
            let message = e.message();
            d.error = Some(if message.is_empty() { tr("cannot read the archive") } else { message.to_string() });
            return d;
        }
    };
    d.incomplete = l.incomplete || l.n_entries as usize > l.entries.len();
    let mut b = Builder::new();
    for e in &l.entries {
        let Some(clean) = archive_extract_clean_path(g::until_nul(&e.path)) else { continue };
        if e.kind == EntryKind::Dir {
            b.ensure_dir(&clean);
        } else {
            let slash = clean.iter().rposition(|&c| c == b'/');
            let parent = match slash {
                Some(i) => b.ensure_dir(&clean[..i]),
                None => 0,
            };
            let name = match slash {
                Some(i) => &clean[i + 1..],
                None => &clean[..],
            };
            b.add(parent, ArcNode::new(name, &clean, Some(g::until_nul(&e.path)), false));
        }
    }
    let mut root = b.take(0);
    root.sort();
    d.root = Some(root);
    d
}

impl RowObj {
    fn append_archive_note(&self, label: &[u8]) {
        self.append("-", b"", label, b"");
    }
}

fn entry_path(archive: &[u8], entry: &[u8]) -> Vec<u8> {
    let mut p = archive.to_vec();
    p.extend_from_slice(b"!/");
    p.extend_from_slice(entry);
    p
}

impl RowObj {
    fn apply_archive_node(&self, archive: &[u8], node: &ArcNode) {
        for k in &node.kids {
            let name = &k.name;
            if k.is_dir {
                let path = entry_path(archive, &k.clean);
                let Some(row) = self.append_container("arc_dir", name, name, &path) else { continue };
                row.set_glyph(b"folder");
                row.set_loaded(true);
                row.apply_archive_node(archive, k);
                if k.kids.is_empty() {
                    row.append_archive_note(tr("  (empty)").as_bytes());
                }
            } else {
                let path = entry_path(archive, k.orig.as_deref().map_or(&b""[..], |o| o));
                if let Some(row) = self.append("arc_file", name, name, &path) {
                    row.set_icon_name(name);
                }
            }
        }
    }
}

impl Explorer {
    fn archive_listed(&self, row: &RowObj, d: ListData) {
        row.set_archive_loading(false);
        let expanded = self.tree().is_some_and(|t| t.is_expanded(row));
        if row.parent_or_root().is_none() || !expanded {
            return;
        }
        // Never leave the row without children: that collapses it
        let note = row.child(0);
        let Some(root) = d.root.as_deref() else {
            let unreadable = tr("cannot read the archive");
            let reason = d.error.as_deref().unwrap_or(&unreadable);
            let mut label = b"  (".to_vec();
            label.extend_from_slice(reason.as_bytes());
            label.push(b')');
            if let Some(note) = &note {
                note.set_label(&label);
            }
            return;
        };
        row.apply_archive_node(&row.path_bytes(), root);
        let mut more = !root.kids.is_empty();
        if d.incomplete {
            row.append_archive_note(tr("  (more entries not shown)").as_bytes());
            more = true;
        }
        if let Some(note) = &note {
            if more {
                note.remove();
            } else {
                note.set_label(tr("  (empty)").as_bytes());
            }
        }
        row.set_loaded(true);
    }

    fn archive_start_listing(&'static self, row: &RowObj) {
        if row.archive_is_loading() {
            return;
        }
        row.set_archive_loading(true);
        // Reuse the placeholder: a row emptied while expanded collapses
        let first = if row.n_children() == 1 { row.child(0) } else { None };
        match first.filter(|f| f.is("-")) {
            Some(first) => first.set_label(tr("  (reading...)").as_bytes()),
            None => {
                row.append_archive_note(tr("  (reading...)").as_bytes());
                while row.n_children() > 1 {
                    row.remove_at(0);
                }
            }
        }
        let archive = row.path_bytes();
        let row = row.clone();
        glib::MainContext::default().spawn_local(async move {
            if let Ok(d) = gio::spawn_blocking(move || list_thread(&archive)).await {
                self.archive_listed(&row, d);
            }
        });
    }

    /// Row expanded or collapsed: lists the archive on first expansion. True
    /// when the row is an archive or an entry (nothing else to do).
    pub fn archive_tree_handle_row_toggled(&'static self, row: &RowObj, expanded: bool) -> bool {
        if row.is("arc_dir") {
            return true;
        }
        if !row.is_archive() {
            return false;
        }
        if expanded {
            if !row.loaded() {
                self.archive_start_listing(row);
            }
        } else if !row.archive_is_loading() {
            // Drop the entries: the next expansion reads the archive again
            row.remove_children();
            row.append_archive_note(b"...");
            row.set_loaded(false);
        }
        true
    }
}

// ---- Extraction -------------------------------------------------------

thread_local! {
    /// Cache paths being extracted
    static IN_FLIGHT: std::cell::RefCell<HashSet<Vec<u8>>> = std::cell::RefCell::new(HashSet::new());
}

fn on_extracted(app: App, row: &RowObj, dest: &[u8], result: Result<(), String>) {
    IN_FLIGHT.with_borrow_mut(|set| set.remove(dest));
    let Some(tree) = app.explorer.tree() else { return };
    if tree.selected().as_ref() != Some(row) {
        return;
    }
    match result {
        Ok(()) => tree.emit_by_name::<()>("selection-changed", &[]),
        Err(reason) => {
            if let Some(buffer) = app.preview.buffer.get() {
                let text = g::printf_strs(
                    &tr("%1$s\n\nCannot show this entry: %2$s\n"),
                    &[&row.name_bytes(), reason.as_bytes()],
                );
                buffer.set_text(&String::from_utf8_lossy(&text));
            }
        }
    }
}

/// Cache file holding the content of an "arc_file" row; None while it is
/// extracted in the background (the selection is signalled again, or an
/// error shown, once done), and for another row.
pub fn archive_tree_resolve(app: App, row: &RowObj) -> Option<Vec<u8>> {
    if !row.is("arc_file") {
        return None;
    }
    let row = row.clone();
    let arc = row.archive_of()?;
    let archive = arc.path_bytes();
    let path = row.path_bytes();
    let entry = path.get(archive.len() + 2..).unwrap_or_default().to_vec(); // skip "!/"
    let dest = archive_extract_cache_path(&archive, &entry)?;
    if g::path_from_bytes(&dest).is_file() {
        return Some(dest);
    }
    if !IN_FLIGHT.with_borrow_mut(|set| set.insert(dest.clone())) {
        return None;
    }
    glib::MainContext::default().spawn_local(async move {
        let to = dest.clone();
        let done = gio::spawn_blocking(move || {
            archive_extract_entry(&archive, &entry, &to, MAX_EXTRACT, None).map_err(|e| {
                // The message was a C string; none: no error was set
                let message = e.message();
                if message.is_empty() {
                    tr("cannot extract the entry")
                } else {
                    message.to_string()
                }
            })
        })
        .await;
        if let Ok(result) = done {
            on_extracted(app, &row, &dest, result.map(|_| ()));
        }
    });
    None
}
