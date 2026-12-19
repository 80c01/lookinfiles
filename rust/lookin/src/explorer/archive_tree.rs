//! Archives as folders in the explorer (explorer/archive_tree.rs): a
//! file row of a browsable archive has children; its entries are listed in
//! a worker thread and become "arc_dir" rows (containers, already loaded)
//! and "arc_file" rows (leaves) whose path is "<archive>!/<entry name>".
//! Selecting an "arc_file" row extracts the entry to the cache in a worker
//! thread and previews that copy. Read-only.

use crate::core::app_types::AppData;
use crate::explorer::explorer_row::{ExplorerRow, RowObj};
use crate::explorer::tree_nav::tree_nav_tree;
use crate::formats::archive_extract::{archive_extract_cache_path, archive_extract_clean_path, archive_extract_entry};
use crate::formats::archive_listing::archive_list;
use crate::gettext::tr;
use crate::glib::{self as g, Gboolean, FALSE, TRUE};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, CString};
use std::ptr::null_mut;

type Row = *mut ExplorerRow;

/// Entries kept in the tree, and the largest entry extracted for a preview
const MAX_ENTRIES: u32 = 20000;
const MAX_EXTRACT: u64 = 128 * 1024 * 1024;
/// ARCHIVE_ENTRY_DIR (archive_listing.rs)
const ENTRY_DIR: i32 = 1;

thread_local! {
    /// The archive rows being listed
    static LOADING: std::cell::RefCell<Vec<glib::WeakRef<RowObj>>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn is_loading(row: &RowObj) -> bool {
    LOADING.with_borrow(|l| l.iter().any(|w| w.upgrade().as_ref() == Some(row)))
}

fn set_loading(row: &RowObj, loading: bool) {
    LOADING.with_borrow_mut(|l| {
        l.retain(|w| w.upgrade().is_some_and(|r| r != *row));
        if loading {
            l.push(row.downgrade());
        }
    });
}

/// Whether the archive of row is being listed
pub fn archive_tree_is_listing(row: &RowObj) -> bool {
    is_loading(row)
}

/// The row behind a raw pointer of a caller
fn row_of(row: Row) -> Option<RowObj> {
    // SAFETY: NULL or a live row (the callers' contract)
    unsafe { RowObj::from_raw(row) }
}

/// A file row that opens as a folder
///
/// # Safety
/// `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_row_is_archive(row: Row) -> Gboolean {
    row_of(row).is_some_and(|r| archive_tree_is_archive(&r)) as Gboolean
}

/// An archive file row (a file with children)
pub fn archive_tree_is_archive(row: &RowObj) -> bool {
    row.is("file") && row.is_container()
}

/// A row inside an archive ("arc_dir" or "arc_file")
///
/// # Safety
/// `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_is_entry(row: Row) -> Gboolean {
    row_of(row).is_some_and(|r| r.is("arc_dir") || r.is("arc_file")) as Gboolean
}

/// The archive row above an entry
fn archive_of(row: &RowObj) -> Option<RowObj> {
    let mut r = row.parent();
    while let Some(p) = r {
        if archive_tree_is_archive(&p) {
            return Some(p);
        }
        r = p.parent();
    }
    None
}

// ---- Listing ----------------------------------------------------------

struct ArcNode {
    name: CString,
    /// entry name as stored (files), None for folders
    orig: Option<CString>,
    /// path from the archive root, no '/' at the ends
    clean: CString,
    is_dir: bool,
    /// folders only
    kids: Vec<Box<ArcNode>>,
}

impl ArcNode {
    fn new(name: &[u8], clean: &[u8], orig: Option<&[u8]>, is_dir: bool) -> Box<ArcNode> {
        Box::new(ArcNode {
            name: g::cstring(name),
            clean: g::cstring(clean),
            orig: orig.map(g::cstring),
            is_dir,
            kids: Vec::new(),
        })
    }
}

fn arc_node_sort(n: &mut ArcNode) {
    if !n.is_dir {
        return;
    }
    n.kids.sort_by(|x, y| {
        if x.is_dir != y.is_dir {
            return if x.is_dir { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        g::utf8_collate(&g::casefold(x.name.to_bytes()), &g::casefold(y.name.to_bytes())).cmp(&0)
    });
    for k in &mut n.kids {
        arc_node_sort(k);
    }
}

/// Folder node for clean path (created with its ancestors)
fn ensure_dir(root: &mut ArcNode, dirs: &mut HashMap<Vec<u8>, *mut ArcNode>, clean: &[u8]) -> *mut ArcNode {
    if let Some(&found) = dirs.get(clean) {
        return found;
    }
    let slash = clean.iter().rposition(|&c| c == b'/');
    let parent: *mut ArcNode = match slash {
        Some(i) => ensure_dir(root, dirs, &clean[..i]),
        None => root,
    };
    let name = match slash {
        Some(i) => &clean[i + 1..],
        None => clean,
    };
    let mut dir = ArcNode::new(name, clean, None, true);
    let p: *mut ArcNode = &mut *dir;
    // SAFETY: parent is root or a boxed node of root's tree: boxes do not move
    unsafe { (*parent).kids.push(dir) };
    dirs.insert(clean.to_vec(), p);
    p
}

/// What a listing brings back
struct ListData {
    root: Option<Box<ArcNode>>,
    incomplete: bool,
    error: Option<CString>,
}

fn list_thread(archive: &[u8]) -> ListData {
    let mut d = ListData { root: None, incomplete: false, error: None };
    let l = match archive_list(archive, MAX_ENTRIES, None) {
        Ok(l) => l,
        Err(e) => {
            // The message was a C string; none: no error was set
            let message = e.message();
            d.error = Some(if message.is_empty() { tr("cannot read the archive") } else { g::cstring(message.as_bytes()) });
            return d;
        }
    };
    d.incomplete = l.incomplete || l.n_entries as usize > l.entries.len();
    let mut root = ArcNode::new(b"", b"", None, true);
    let mut dirs: HashMap<Vec<u8>, *mut ArcNode> = HashMap::new();
    for e in &l.entries {
        let Some(clean) = archive_extract_clean_path(g::until_nul(&e.path)) else { continue };
        if e.kind == ENTRY_DIR {
            ensure_dir(&mut root, &mut dirs, &clean);
        } else {
            let slash = clean.iter().rposition(|&c| c == b'/');
            let parent: *mut ArcNode = match slash {
                Some(i) => ensure_dir(&mut root, &mut dirs, &clean[..i]),
                None => &mut *root,
            };
            let name = match slash {
                Some(i) => &clean[i + 1..],
                None => &clean[..],
            };
            // SAFETY: parent is root or a boxed node of root's tree: boxes do
            // not move
            unsafe { (*parent).kids.push(ArcNode::new(name, &clean, Some(g::until_nul(&e.path)), false)) };
        }
    }
    arc_node_sort(&mut root);
    d.root = Some(root);
    d
}

fn append_note(parent: &RowObj, label: &[u8]) {
    parent.append("-", b"", label, b"");
}

fn entry_path(archive: &[u8], entry: &[u8]) -> Vec<u8> {
    let mut p = archive.to_vec();
    p.extend_from_slice(b"!/");
    p.extend_from_slice(entry);
    p
}

fn apply_node(parent: &RowObj, archive: &[u8], node: &ArcNode) {
    for k in &node.kids {
        let name = k.name.to_bytes();
        if k.is_dir {
            let path = entry_path(archive, k.clean.to_bytes());
            let Some(row) = parent.append_container("arc_dir", name, name, &path) else { continue };
            row.set_glyph(b"folder");
            row.set_loaded(true);
            apply_node(&row, archive, k);
            if k.kids.is_empty() {
                append_note(&row, tr("  (empty)").to_bytes());
            }
        } else {
            let path = entry_path(archive, k.orig.as_deref().map_or(&b""[..], |o| o.to_bytes()));
            if let Some(row) = parent.append("arc_file", name, name, &path) {
                row.set_icon_name(name);
            }
        }
    }
}

fn on_listed(app: *mut AppData, row: &RowObj, d: ListData) {
    set_loading(row, false);
    let expanded = tree_nav_tree(app).is_some_and(|t| t.is_expanded(row));
    if row.parent_or_root().is_none() || !expanded {
        return;
    }
    // Never leave the row without children: that collapses it
    let note = row.child(0);
    let Some(root) = d.root.as_deref() else {
        let unreadable = tr("cannot read the archive");
        let reason = d.error.as_deref().unwrap_or(&unreadable);
        let mut label = b"  (".to_vec();
        label.extend_from_slice(reason.to_bytes());
        label.push(b')');
        if let Some(note) = &note {
            note.set_label(&label);
        }
        return;
    };
    apply_node(row, &row.path_bytes(), root);
    let mut more = !root.kids.is_empty();
    if d.incomplete {
        append_note(row, tr("  (more entries not shown)").to_bytes());
        more = true;
    }
    if let Some(note) = &note {
        if more {
            note.remove();
        } else {
            note.set_label(tr("  (empty)").to_bytes());
        }
    }
    row.set_loaded(true);
}

fn start_listing(app: *mut AppData, row: &RowObj) {
    if is_loading(row) {
        return;
    }
    set_loading(row, true);
    // Reuse the placeholder: a row emptied while expanded collapses
    let first = if row.n_children() == 1 { row.child(0) } else { None };
    match first.filter(|f| f.is("-")) {
        Some(first) => first.set_label(tr("  (reading...)").to_bytes()),
        None => {
            append_note(row, tr("  (reading...)").to_bytes());
            while row.n_children() > 1 {
                row.remove_at(0);
            }
        }
    }
    let archive = row.path_bytes();
    let row = row.clone();
    glib::MainContext::default().spawn_local(async move {
        if let Ok(d) = gio::spawn_blocking(move || list_thread(&archive)).await {
            on_listed(app, &row, d);
        }
    });
}

/// Row expanded or collapsed: lists the archive on first expansion. TRUE
/// when the row is an archive or an entry (nothing else to do).
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_handle_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    let Some(row) = row_of(row) else { return FALSE };
    if row.is("arc_dir") {
        return TRUE;
    }
    if !archive_tree_is_archive(&row) {
        return FALSE;
    }
    if expanded != FALSE {
        if !row.loaded() {
            start_listing(app, &row);
        }
    } else if !is_loading(&row) {
        // Drop the entries: the next expansion reads the archive again
        row.remove_children();
        append_note(&row, b"...");
        row.set_loaded(false);
    }
    TRUE
}

// ---- Extraction -------------------------------------------------------

thread_local! {
    /// Cache paths being extracted
    static IN_FLIGHT: std::cell::RefCell<HashSet<Vec<u8>>> = std::cell::RefCell::new(HashSet::new());
}

fn on_extracted(app: *mut AppData, row: &RowObj, dest: &[u8], result: Result<(), CString>) {
    IN_FLIGHT.with_borrow_mut(|set| set.remove(dest));
    let Some(tree) = tree_nav_tree(app) else { return };
    if tree.selected().as_ref() != Some(row) {
        return;
    }
    match result {
        Ok(()) => tree.emit_by_name::<()>("selection-changed", &[]),
        Err(reason) => {
            // SAFETY: the application's data (step 6): its buffer NULL or live
            let buffer: Option<gtk4::TextBuffer> = unsafe { glib::translate::from_glib_none((*app).buffer) };
            if let Some(buffer) = buffer {
                let text = g::printf_strs(&tr("%1$s\n\nCannot show this entry: %2$s\n"),
                                          &[&row.name_bytes(), reason.to_bytes()]);
                buffer.set_text(&String::from_utf8_lossy(&text));
            }
        }
    }
}

/// Cache file holding the content of an "arc_file" row; NULL while it is
/// extracted in the background (the selection is signalled again, or an
/// error shown, once done).
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_resolve(app: *mut AppData, row: Row) -> *mut c_char {
    let Some(row) = row_of(row).filter(|r| r.is("arc_file")) else { return null_mut() };
    let Some(arc) = archive_of(&row) else { return null_mut() };
    let archive = arc.path_bytes();
    let path = row.path_bytes();
    let entry = path.get(archive.len() + 2..).unwrap_or_default().to_vec(); // skip "!/"
    let Some(dest) = archive_extract_cache_path(&archive, &entry) else { return null_mut() };
    if g::path_from_bytes(&dest).is_file() {
        return g::strdup(&dest);
    }
    if !IN_FLIGHT.with_borrow_mut(|set| set.insert(dest.clone())) {
        return null_mut();
    }
    glib::MainContext::default().spawn_local(async move {
        let to = dest.clone();
        let done = gio::spawn_blocking(move || {
            archive_extract_entry(&archive, &entry, &to, MAX_EXTRACT, None).map_err(|e| {
                // The message was a C string; none: no error was set
                let message = e.message();
                if message.is_empty() { tr("cannot extract the entry") } else { g::cstring(message.as_bytes()) }
            })
        })
        .await;
        if let Ok(result) = done {
            on_extracted(app, &row, &dest, result.map(|_| ()));
        }
    });
    null_mut()
}
