//! The files view's listing (explorer/file_list.rs): directories read
//! off the UI thread (dir_scan) and shown as rows, rescans merged into the
//! rows shown, folders read when expanded, the git badges read after the
//! listing. The navigation and the actions are in file_list_nav.rs.
//!
//! Rows are RowObj, the workers gio::spawn_blocking.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_types::ExpandedPaths;
use crate::core::app_types::{App, Explorer};
use crate::core::profile;
use crate::core::vfs::vfs_is_remote;
use crate::core::view_modes::SidebarView;
use crate::core::view_modes::SortMode;
use crate::explorer::dir_scan::{
    dir_scan_collect_expand_all, dir_scan_is_self, dir_scan_read, dir_scan_read_async, DirScanNode, PathSet,
};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_tree::ExplorerTreeObj;
use crate::explorer::file_list_nav::refresh_listing;
use crate::explorer::fs_watch::sync_directory_monitors;
use crate::explorer::remote::remote_handle_row_toggled;
use crate::formats::archive_extract::archive_extract_can_browse;
use crate::gettext::tr;
use crate::git::git_remote::git_remote_scan;
use crate::git::git_state::{
    git_state_in, git_state_make, git_state_put, git_state_same_badges, git_state_same_counts, GitState,
};
use crate::git::git_tab::git_tab_update;
use crate::git::git_utils::{find_git_root, git_read_ahead_behind, scan_git_statuses};
use crate::glib::{self as g};
use crate::notes::notes::{notes_append_rows, notes_handle_row_toggled, notes_reexpand};
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// A level with more changes than this is rebuilt (one model change instead
/// of many)
const MERGE_MAX_CHANGES: u32 = 64;
/// Expand all stops opening folders past this many rows: they are built on
/// the UI thread
const EXPAND_ALL_MAX_ROWS: u32 = 10000;

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
}

fn sync_monitors(app: App) {
    sync_directory_monitors(app);
}

impl Explorer {
    fn set_dir_scan_pending(&self, pending: bool) {
        self.scan_pending.set(pending);
    }

    /// The paths of app.explorer.expanded_paths
    fn expanded_paths(&self) -> Option<PathSet> {
        Some(self.expanded_paths.borrow().clone())
    }

    fn expanded_contains(&self, path: &[u8]) -> bool {
        self.expanded_paths.borrow().contains(path)
    }

    fn expanded_add(&self, path: &[u8]) {
        self.expanded_paths.borrow_mut().insert(path.to_vec());
    }
}

/// Forget path and the paths below it
fn expanded_remove_under(expanded_paths: &ExpandedPaths, path: &[u8]) {
    expanded_paths.borrow_mut().retain(|p| !(p == path || (p.starts_with(path) && p.get(path.len()) == Some(&b'/'))));
}

/// The badge markup of path in the application's git state ("" if none)
fn git_badge(app: App, path: &[u8]) -> Vec<u8> {
    git_state_in(&app.ext).and_then(|g| g.badge(path).map(<[u8]>::to_vec)).unwrap_or_default()
}

impl Explorer {
    /// A new app.explorer.cancellable (the previous one cancelled)
    fn new_dir_cancellable(&self) -> gio::Cancellable {
        self.cancel_dir_scan();
        let c = gio::Cancellable::new();
        self.cancellable.set(Some(c.clone()));
        c
    }
}

fn row_handled(app: App, row: &RowObj, expanded: bool) -> bool {
    app.explorer.bookmarks_handle_row_toggled(row, expanded)
        || notes_handle_row_toggled(app, row, expanded)
        || remote_handle_row_toggled(app, row, expanded)
        || app.explorer.archive_tree_handle_row_toggled(row, expanded)
}

// ---- Git badges ---------------------------------------------------------

fn update_tree_git_statuses_recursive(app: App, parent: &RowObj) {
    for row in parent.children() {
        let path = row.path_bytes();
        if !path.is_empty() {
            row.set_badge(git_badge(app, &path));
        }
        update_tree_git_statuses_recursive(app, &row);
    }
}

/// The git status of base_dir (worker thread)
fn git_scan_worker(base_dir: &[u8], cancellable: &gio::Cancellable) -> Option<GitState> {
    let start = profile::start();
    if vfs_is_remote(base_dir) {
        // git status run on the machine
        let state = git_remote_scan(base_dir, Some(cancellable));
        profile::done(start, || [b"remote git status ", base_dir, b" (worker)"].concat());
        return state;
    }
    let dir = g::canonicalize_filename(base_dir, None);
    let statuses = scan_git_statuses(&dir);
    let upstream = git_read_ahead_behind(&dir);
    let (ahead, behind) = upstream.unwrap_or((0, 0));
    let root = find_git_root(base_dir);
    let state = git_state_make(statuses, root.as_deref(), upstream.is_some(), ahead, behind, None);
    profile::done(start, || [b"git status ", &dir[..], b" (worker)"].concat());
    Some(state)
}

// One scan at a time: libgit2 cannot stop a status scan, so a scan asked
// while one runs (files keep changing during a build) waits for its end
// instead of piling up worker threads
thread_local! {
    static GIT_SCAN_RUNNING: Cell<bool> = const { Cell::new(false) };
    static GIT_SCAN_WANTED: Cell<bool> = const { Cell::new(false) };
    /// the scan whose result is wanted
    static GIT_SCAN_CANCELLABLE: RefCell<Option<gio::Cancellable>> = const { RefCell::new(None) };
    /// Set while a scan result re-expands its folders: the monitors and the
    /// workspace are synced once at the end, not once per folder
    static BATCH_EXPANDING: Cell<bool> = const { Cell::new(false) };
}

fn batch_expanding() -> bool {
    BATCH_EXPANDING.with(Cell::get)
}

fn set_batch_expanding(on: bool) {
    BATCH_EXPANDING.with(|b| b.set(on));
}

/// Git badges arrive after the listing: update the rows (and a directory
/// preview, which shows git counts) only when something changed
fn on_git_scan_ready(app: App, cancellable: &gio::Cancellable, scanned_dir: &[u8], state: Option<GitState>) {
    GIT_SCAN_RUNNING.with(|r| r.set(false));
    if GIT_SCAN_WANTED.with(|w| w.replace(false)) {
        // Files changed during the scan: one more scan, after this result
        glib::idle_add_local_once(move || start_async_git_scan(app));
    }
    let wanted = GIT_SCAN_CANCELLABLE.with_borrow(|c| c.as_ref() == Some(cancellable));
    if cancellable.is_cancelled()
        || !wanted
        || app.explorer.view.get() != SidebarView::Files
        || app.explorer.base_dir.get().as_deref() != Some(scanned_dir)
    {
        return;
    }
    let old = git_state_in(&app.ext);
    let status_equal = git_state_same_badges(old.as_deref(), state.as_ref());
    let counts_equal = git_state_same_counts(old.as_deref(), state.as_ref());
    if status_equal && counts_equal {
        return;
    }
    git_state_put(&app.ext, state.map(Rc::new));

    if !status_equal {
        if let Some(tree) = app.explorer.tree() {
            update_tree_git_statuses_recursive(app, &tree.root());
        }
        emit(app, AppEvent::ChromeChanged);
        if app.explorer.selected_row().is_some_and(|sel| sel.is("dir")) {
            emit(app, AppEvent::PreviewStale);
        }
    }
    emit(app, AppEvent::StatusChanged);
}

/// The running git status scan's result dropped
fn cancel_git_scan() {
    if let Some(c) = GIT_SCAN_CANCELLABLE.with(RefCell::take) {
        c.cancel();
    }
}

/// Drop the result of the running git status scan (at exit)
pub fn cancel_git_status_scan() {
    cancel_git_scan();
}

/// Read the git status badges of app.explorer.base_dir off the UI thread
pub(crate) fn start_async_git_scan(app: App) {
    if !app.explorer.tree.is_set() || !app.explorer.base_dir.is_set() || app.explorer.view.get() != SidebarView::Files {
        cancel_git_scan();
        return;
    }
    if GIT_SCAN_RUNNING.with(Cell::get) {
        // The running scan's result is kept only if it is still for this
        // directory (checked when it ends); a fresh scan follows it
        GIT_SCAN_WANTED.with(|w| w.set(true));
        return;
    }
    cancel_git_scan();
    GIT_SCAN_RUNNING.with(|r| r.set(true));
    let cancellable = gio::Cancellable::new();
    GIT_SCAN_CANCELLABLE.with(|c| c.replace(Some(cancellable.clone())));
    let dir = app.explorer.base_dir.get().unwrap_or_default();
    let (worker_dir, worker_cancellable) = (dir.clone(), cancellable.clone());
    let worker = gio::spawn_blocking(move || git_scan_worker(&worker_dir, &worker_cancellable));
    glib::MainContext::ref_thread_default().spawn_local(async move {
        match worker.await {
            Ok(state) => on_git_scan_ready(app, &cancellable, &dir, state),
            Err(_) => GIT_SCAN_RUNNING.with(|r| r.set(false)),
        }
    });
}

/// Re-read the git status badges in a worker thread, then update the rows
pub fn refresh_git_status_in_place(app: App) {
    start_async_git_scan(app);
}

// ---- Views --------------------------------------------------------------

/// Show view in the explorer panel, or the files again when it is shown
pub(crate) fn toggle_sidebar_view(app: App, view_asked: SidebarView) {
    if let Some(vbox) = app.explorer.panel.get().filter(|v| !v.get_visible()) {
        vbox.set_visible(true);
        emit(app, AppEvent::LayoutRebuilt);
    }
    app.explorer.set_view(if app.explorer.view.get() == view_asked { SidebarView::Files } else { view_asked });
    emit(app, AppEvent::ChromeChanged);
    refresh_listing(app);
    // Back to the files: the scan restores the selection
    if app.explorer.view.get() != SidebarView::Files || view_asked != SidebarView::Bookmarks {
        app.explorer.select_first();
    }
}

impl Explorer {
    fn any_path_expanded(&self) -> bool {
        self.expanded_paths().is_some_and(|p| !p.is_empty())
    }

    /// true when a directory is expanded: the collapse / expand toggle collapses
    pub fn files_any_expanded(&self) -> bool {
        self.any_path_expanded()
    }
}

/// Expand all reads the folders on a worker thread (start_async_dir_scan)
pub fn toggle_collapse_expand_files(app: App) {
    let Some(tree) = app.explorer.tree() else { return };
    if app.explorer.any_path_expanded() {
        tree.collapse_all();
        app.explorer.expanded_paths.borrow_mut().clear();
    } else if let Some(dir) = app.explorer.base_dir.get() {
        start_async_dir_scan(app, &dir, None, None, true, false, true);
    }
}

// ---- Rows ---------------------------------------------------------------

impl RowObj {
    /// Placeholder child of an unread directory: keeps the expander visible
    /// until the row is expanded and its contents are read
    fn append_placeholder(&self, name: &[u8], label: &[u8], path: &[u8]) {
        self.append("-", name, label, path);
    }

    fn append_dots(&self) {
        self.append_placeholder(b"", b"...", b"");
    }
}

impl DirScanNode {
    /// Canonical path of entry i (node.dirname is canonical, a name has no
    /// '/'; the "." entry is the directory itself)
    fn entry_path(&self, i: usize) -> Vec<u8> {
        let name = &self.entries[i].name;
        if dir_scan_is_self(name) {
            return self.dirname.to_vec();
        }
        g::build_filename(&self.dirname, name)
    }
}

impl RowObj {
    /// The "." row of the top level, standing for the directory shown
    fn is_self(&self) -> bool {
        self.is("dir") && dir_scan_is_self(&self.name_bytes())
    }
}

impl DirScanNode {
    /// The top level listing of the files view: with its "." entry when the
    /// hidden entries are shown
    fn add_self_entry(&mut self, show_hidden: bool) {
        if show_hidden {
            self.add_self();
        }
    }
}

impl RowObj {
    /// The row of entry i of node, made for parent but not added to it, with
    /// its expanded levels below it
    fn make_entry_row(&self, app: App, node: &DirScanNode, i: usize) -> Option<RowObj> {
        let e = &node.entries[i];
        let name = &e.name;
        let child_node = node.child(i);
        let can_full = node.entry_path(i);
        let git_badge = git_badge(app, &can_full);
        let row;
        if e.is_dir && dir_scan_is_self(name) {
            // The directory shown: no expander (its rows are the level itself)
            row = self.new_child(false, "dir", name, name, &can_full)?;
            row.set_glyph(b"folder");
            row.set_badge(&git_badge);
            row.set_loaded(true);
        } else if e.is_dir {
            // Bare names: the tree draws the icons (explorer_tree.rs)
            row = self.new_child(true, "dir", name, name, &can_full)?;
            row.set_glyph(b"folder");
            row.set_badge(&git_badge);
            row.set_loaded(child_node.is_some());
            match child_node {
                Some(child) => row.apply_dir_node(app, Some(child)),
                None => row.append_dots(),
            }
        } else {
            let is_buf = app.explorer.view.get() == SidebarView::Notes;
            let as_archive = !is_buf && archive_extract_can_browse(name);
            row = self.new_child(as_archive, if is_buf { "buffer" } else { "file" }, name, name, &can_full)?;
            row.set_icon_name(name);
            if as_archive {
                // Rows start loaded: the first expansion must list the archive
                row.set_loaded(false);
                row.append_dots();
            }
            row.set_badge(&git_badge);
        }
        Some(row)
    }

    /// The row of entry i of node, inserted under parent at position, with its
    /// expanded levels below it
    fn insert_entry_row(&self, position: u32, app: App, node: &DirScanNode, i: usize) -> Option<RowObj> {
        let row = self.make_entry_row(app, node, i)?;
        self.insert_rows(position, std::slice::from_ref(&row));
        Some(row)
    }

    /// Apply a pre-scanned DirScanNode tree under parent (the root for the top
    /// level), on the main thread
    fn apply_dir_node(&self, app: App, node: Option<&DirScanNode>) {
        let top = self.is_root();
        if top {
            if app.explorer.view.get() == SidebarView::Notes {
                notes_append_rows(self, app);
                return;
            }
            if app.explorer.view.get() == SidebarView::Bookmarks {
                self.append_bookmarks(app);
                return;
            }
        }
        let Some(node) = node else { return };
        if node.unreadable {
            let label = if top { tr("(cannot read directory)") } else { tr("  (cannot read directory)") };
            self.append_placeholder(b"(cannot read directory)", label.as_bytes(), &node.dirname);
            return;
        }
        if node.entries.is_empty() && !top {
            self.append_placeholder(b"(empty)", tr("  (empty)").as_bytes(), b"");
            return;
        }
        // The whole level in one model change: the view handles one insertion,
        // not one per entry
        let rows: Vec<RowObj> = (0..node.entries.len()).filter_map(|i| self.make_entry_row(app, node, i)).collect();
        self.insert_rows(u32::MAX, &rows);
    }

    /// Read one directory level into parent's children
    fn populate(&self, app: App, dirname: &[u8], show_hidden: bool, sort_mode: SortMode) {
        let exp = app.explorer.expanded_paths();
        let start = profile::start();
        let mut node = dir_scan_read(dirname, show_hidden, sort_mode, exp.as_ref(), None);
        if self.is_root() {
            node.add_self_entry(show_hidden);
        }
        profile::done(start, || {
            let n = node.entries.len();
            [b"scan ", dirname, format!(": {n} entries (UI thread)").as_bytes()].concat()
        });
        let start = profile::start();
        self.apply_dir_node(app, Some(&node));
        profile::done(start, || [b"rows ", dirname].concat());
    }
}

/// Fill the tree with a directory listing, synchronously (start-up); the
/// git badges follow from a worker thread
pub fn populate_tree(app: App, dirname: &[u8], show_hidden: bool, sort_mode: SortMode) {
    let Some(tree) = app.explorer.tree() else { return };
    tree.clear();
    tree.root().populate(app, dirname, show_hidden, sort_mode);
    start_async_git_scan(app);
}

impl Explorer {
    /// Recursively expand directories that were previously expanded
    fn reexpand_paths_recursive(&self, tree: &ExplorerTreeObj, parent: &RowObj) {
        let mut i = 0;
        while let Some(child) = parent.child(i) {
            if child.is("dir") && self.expanded_contains(&child.path_bytes()) {
                tree.set_expanded(&child, true);
                self.reexpand_paths_recursive(tree, &child);
            }
            i += 1;
        }
    }
}

// ---- Rescan results merged into the rows shown --------------------------

#[derive(Default)]
struct MergeResult {
    /// folder rows inserted with an expanded level
    new_dirs: Vec<RowObj>,
    /// rows whose children were all rebuilt
    rebuilt: Vec<RowObj>,
}

impl RowObj {
    /// The row shows entry i of node (same kind, name and path)
    fn shows_entry(&self, node: &DirScanNode, i: usize) -> bool {
        let e = &node.entries[i];
        self.is(if e.is_dir { "dir" } else { "file" })
            && self.name_bytes() == e.name
            && self.path_is(node.entry_path(i))
    }
}

fn rebuild_level(app: App, tree: &ExplorerTreeObj, parent: &RowObj, node: Option<&DirScanNode>, out: &mut MergeResult) {
    if parent.is_root() {
        tree.clear();
    } else {
        parent.remove_children();
    }
    parent.apply_dir_node(app, node);
    out.rebuilt.push(parent.clone());
}

/// Bring the rows under parent to node with the fewest changes: the rows of
/// entries still there stay (with their expansion, selection and scroll
/// position), new entries are inserted and gone ones removed. A level whose
/// order changed (another sort) or that changed a lot is rebuilt.
fn merge_level(app: App, tree: &ExplorerTreeObj, parent: &RowObj, node: Option<&DirScanNode>, out: &mut MergeResult) {
    let n_old = parent.n_children();
    let listable = node.filter(|n| !n.unreadable && (!n.entries.is_empty() || parent.is_root()));
    let first_is_note = parent.child(0).is_some_and(|f| f.is("-"));
    let Some(node) = listable.filter(|_| !first_is_note) else {
        rebuild_level(app, tree, parent, node, out); // placeholder shown or wanted
        return;
    };
    let n_new = node.entries.len();
    // name -> entry index (a name twice: the last one)
    let mut index: HashMap<&[u8], usize> = HashMap::new();
    for (i, e) in node.entries.iter().enumerate() {
        index.insert(&e.name, i);
    }
    // Plan: which rows stay (in the entries' order)
    let mut kept: Vec<Option<usize>> = Vec::with_capacity(n_old as usize); // entry index of each row
    let mut n_kept: u32 = 0;
    let mut last: Option<usize> = None;
    let mut ordered = true;
    for j in 0..n_old {
        let k = parent.child(j).and_then(|row| match index.get(&row.name_bytes()[..]) {
            Some(&idx) if row.shows_entry(node, idx) => Some(idx),
            _ => None,
        });
        kept.push(k);
        if let Some(k) = k {
            ordered = ordered && last.is_none_or(|l| k > l);
            last = Some(k);
            n_kept += 1;
        }
    }
    // unsigned, may wrap (rows of a name twice can outnumber the entries)
    let changes = (n_old.wrapping_sub(n_kept)).wrapping_add((n_new as u32).wrapping_sub(n_kept));
    if !ordered || changes > MERGE_MAX_CHANGES {
        rebuild_level(app, tree, parent, Some(node), out);
        return;
    }
    for j in (0..n_old).rev() {
        if kept[j as usize].is_none() {
            parent.remove_at(j);
        }
    }
    // Each child of the scan makes one row
    for (pos, i) in (0..).zip(0..n_new) {
        let child_node = node.child(i);
        match parent.child(pos).filter(|row| index.get(&row.name_bytes()[..]) == Some(&i)) {
            Some(row) => {
                // Kept: its expanded level is merged too (when still expanded)
                if child_node.is_some() && row.loaded() && tree.is_expanded(&row) {
                    merge_level(app, tree, &row, child_node, out);
                } else if child_node.is_some() {
                    // Collapsed here but expanded in the scan (expand all):
                    // show the level read and expand the row like a new one
                    row.remove_children();
                    row.apply_dir_node(app, child_node);
                    row.set_loaded(true);
                    out.new_dirs.push(row);
                }
            }
            None => {
                let row = parent.insert_entry_row(pos, app, node, i);
                if let Some(row) = row.filter(|_| child_node.is_some()) {
                    out.new_dirs.push(row);
                }
            }
        }
    }
}

/// The rows shown list dirname (its top level is up to date or nearly)
fn rows_list_dir(sidebar_view: &Cell<SidebarView>, tree: &ExplorerTreeObj, dirname: &[u8]) -> bool {
    let Some(first) = tree.root().child(0) else { return false };
    let path = first.path_bytes();
    if first.is("-") || path.is_empty() || sidebar_view.get() != SidebarView::Files {
        return false;
    }
    let parent = if first.is_self() { path } else { g::dirname(&path) };
    parent == g::canonicalize_filename(dirname, None)
}

/// Merge a rescan of the directory shown into its rows, then expand the
/// folders it inserted that were expanded
fn merge_scan(app: App, tree: &ExplorerTreeObj, root_node: &DirScanNode) {
    let mut out = MergeResult::default();
    merge_level(app, tree, &tree.root(), Some(root_node), &mut out);
    for row in &out.new_dirs {
        if app.explorer.expanded_contains(&row.path_bytes()) {
            tree.set_expanded(row, true);
            app.explorer.reexpand_paths_recursive(tree, row);
        }
    }
    for row in &out.rebuilt {
        app.explorer.reexpand_paths_recursive(tree, row);
    }
}

// ---- Folders expanded and collapsed -------------------------------------

/// Level of an expanded folder read: shown if the row still waits for it
/// (not collapsed, rescanned or dropped with the tree meanwhile)
fn on_level_read(app: App, row: RowObj, start_us: i64, node: Option<DirScanNode>) {
    let path = row.path_bytes();
    profile::done(start_us, || {
        let n = node.as_ref().map_or(0, |n| n.entries.len());
        [b"expand ", &path[..], format!(": {n} entries (scan, worker)").as_bytes()].concat()
    });
    let start = profile::start();
    let Some(tree) = app.explorer.tree() else { return };
    let Some(node) = node.as_ref().filter(|_| {
        !row.loaded() && app.explorer.view.get() == SidebarView::Files && tree.contains(&row) && tree.is_expanded(&row)
    }) else {
        return;
    };
    row.remove_children();
    row.apply_dir_node(app, Some(node));
    row.set_loaded(true);
    set_batch_expanding(true);
    app.explorer.reexpand_paths_recursive(&tree, &row);
    set_batch_expanding(false);
    sync_monitors(app);
    profile::done(start, || [b"expand ", &path[..], b" (rows)"].concat());
}

/// Directory row expanded: record the path and, the first time, read its
/// contents on a worker thread (the "..." placeholder stays meanwhile)
fn on_dir_expanded(app: App, row: &RowObj) {
    let path = row.path_bytes();
    app.explorer.expanded_add(&path);
    if !batch_expanding() {
        sync_monitors(app);
    }
    if !row.loaded() && !path.is_empty() {
        let (row, start_us) = (row.clone(), profile::start());
        dir_scan_read_async(
            &path,
            app.explorer.show_hidden.get(),
            app.explorer.sort_mode.get(),
            app.explorer.expanded_paths(),
            Box::new(move |node| on_level_read(app, row, start_us, node)),
        );
    }
}

/// Directory row collapsed: forget it (and its subdirectories) and drop the
/// children so the next expansion reads the directory again
fn on_dir_collapsed(app: App, row: &RowObj) {
    expanded_remove_under(&app.explorer.expanded_paths, &row.path_bytes());
    sync_monitors(app);
    row.remove_children();
    row.append_dots();
    row.set_loaded(false);
}

/// The explorer's "row-toggled": a folder opened or closed
pub fn on_tree_row_toggled(app: App, row: &RowObj, expanded: bool) {
    if row_handled(app, row, expanded) || !row.is("dir") {
        return;
    }
    if expanded {
        on_dir_expanded(app, row);
    } else {
        on_dir_collapsed(app, row);
    }
    if !app.workspaces.switching.get() && !app.explorer.scan_pending.get() && !batch_expanding() {
        emit(app, AppEvent::LayoutChanged);
    }
}

// ---- Directory scans ----------------------------------------------------

/// A directory scan, as the main thread keeps it
struct DirScan {
    app: App,
    dirname: Vec<u8>,
    select_path: Option<Vec<u8>>,
    select_name: Option<Vec<u8>>,
    /// workspace switch or reveal: preview the restored selection
    refresh_preview: bool,
    /// check of rows already shown: keep their selection and preview
    keep_view: bool,
    /// also expand every folder (up to EXPAND_ALL_MAX_ROWS rows)
    expand_all: bool,
}

/// The listing of dirname and the expanded folders (worker thread); None
/// when cancelled
fn dir_scan_worker(
    dirname: &[u8],
    show_hidden: bool,
    sort_mode: SortMode,
    mut expanded: PathSet,
    expand_all: bool,
    cancellable: &gio::Cancellable,
) -> Option<(DirScanNode, PathSet)> {
    if cancellable.is_cancelled() {
        return None;
    }
    if expand_all {
        dir_scan_collect_expand_all(dirname, show_hidden, EXPAND_ALL_MAX_ROWS, &mut expanded, Some(cancellable));
    }
    let mut node = dir_scan_read(dirname, show_hidden, sort_mode, Some(&expanded), Some(cancellable));
    node.add_self_entry(show_hidden);
    if cancellable.is_cancelled() {
        return None;
    }
    Some((node, expanded))
}

/// The rows under parent already show node: same entries in the same order,
/// same expanded folders (any doubt counts as a difference)
fn rows_match_node(
    sidebar_view: &Cell<SidebarView>,
    tree: &ExplorerTreeObj,
    parent: &RowObj,
    node: Option<&DirScanNode>,
) -> bool {
    if parent.is_root() && sidebar_view.get() != SidebarView::Files {
        return false;
    }
    let Some(node) = node.filter(|n| !n.unreadable) else { return false };
    let n = node.entries.len();
    if n == 0 && !parent.is_root() {
        let only = if parent.n_children() == 1 { parent.child(0) } else { None };
        return only.is_some_and(|o| o.is("-") && o.name_bytes() == b"(empty)");
    }
    if parent.n_children() as usize != n {
        return false;
    }
    for (i, e) in node.entries.iter().enumerate() {
        let Some(row) = parent.child(i as u32) else { return false };
        if !row.shows_entry(node, i) {
            return false;
        }
        if e.is_dir && !row.is_self() {
            let child_node = node.child(i);
            let expanded = child_node.is_some();
            if row.loaded() != expanded || tree.is_expanded(&row) != expanded {
                return false;
            }
            if expanded && !rows_match_node(sidebar_view, tree, &row, child_node) {
                return false;
            }
        }
    }
    true
}

impl Explorer {
    /// Select the row asked for when the scan started (the preview handler is
    /// blocked while a path is restored: a plain refresh keeps the preview as
    /// it is)
    fn restore_selection(&self, tree: &ExplorerTreeObj, scan: &DirScan) {
        if let Some(path) = &scan.select_path {
            self.set_selection_blocked(true);
            let found = self.select_by_path(path);
            self.set_selection_blocked(false);
            if !found {
                self.select_first();
            }
        } else if scan.select_name.as_ref().is_none_or(|name| !self.select_by_name(name)) {
            self.select_first();
        }
        // After a workspace switch the preview must show this workspace's
        // selection instead of the previous one
        if scan.refresh_preview {
            tree.emit_by_name::<()>("selection-changed", &[]);
        }
    }
}

/// The current page of the preview notebook, None if not shown there
fn preview_notebook(app: App) -> Option<gtk4::Notebook> {
    if app.editors.dedicated.get() {
        return None;
    }
    app.frame.notebook.get()?.downcast().ok()
}

fn on_dir_scan_ready(mut scan: DirScan, cancellable: &gio::Cancellable, result: Option<(DirScanNode, PathSet)>) {
    let app = scan.app;
    let current: *mut gio::ffi::GCancellable = cancellable.to_glib_none().0;
    if cancellable.is_cancelled() || current != app.explorer.cancellable.ptr() {
        return;
    }
    app.explorer.set_dir_scan_pending(false);
    let Some((root_node, expanded)) = result else { return };
    let Some(tree) = app.explorer.tree() else { return };
    if scan.expand_all {
        for path in &expanded {
            app.explorer.expanded_add(path);
        }
    }

    if rows_match_node(&app.explorer.view, &tree, &tree.root(), Some(&root_node)) {
        // Nothing changed: the rows, their expansion and the scroll position stay
        if scan.keep_view && app.explorer.selected_row().is_some() {
            start_async_git_scan(app);
            return;
        }
        app.explorer.restore_selection(&tree, &scan);
        emit(app, AppEvent::ChromeChanged);
        start_async_git_scan(app);
        return;
    }

    if scan.keep_view {
        // The rows shown are rebuilt: keep the row selected now, not the
        // one selected when the scan started
        if let Some(path) = app.explorer.selected_row().map(|s| s.path_bytes()).filter(|p| !p.is_empty()) {
            scan.select_path = Some(path);
        }
    }

    app.explorer.set_selection_blocked(true);

    let saved_page = preview_notebook(app).and_then(|n| n.current_page());

    // The same directory again (files changed): merged into the rows
    // shown, so the rows left as they were keep their state
    let merged = rows_list_dir(&app.explorer.view, &tree, &scan.dirname);
    set_batch_expanding(true);
    if merged {
        merge_scan(app, &tree, &root_node);
    } else {
        tree.clear();
        let root = tree.root();
        root.apply_dir_node(app, Some(&root_node));
        app.explorer.reexpand_paths_recursive(&tree, &root);
        app.explorer.bookmarks_reexpand();
        notes_reexpand(app);
    }
    set_batch_expanding(false);
    sync_monitors(app);
    if scan.expand_all && !app.workspaces.switching.get() {
        emit(app, AppEvent::LayoutChanged); // the workspace keeps the expansion
    }
    app.explorer.set_selection_blocked(false);
    let sel = if merged { app.explorer.selected_row() } else { None };
    if sel.is_none_or(|s| scan.refresh_preview || Some(s.path_bytes()) != scan.select_path) {
        app.explorer.restore_selection(&tree, &scan);
    }

    if let Some(page) = saved_page.filter(|&p| p > 0) {
        if let Some(notebook) = preview_notebook(app) {
            notebook.set_current_page(Some(page));
        }
    }

    emit(app, AppEvent::ChromeChanged);
    git_tab_update(app, app.explorer.base_dir.get().as_deref());
    // Rows got the badges known so far (kept from the previous scan: they
    // are keyed by full path, so another repository's never match); git
    // runs now
    start_async_git_scan(app);
}

/// Read dirname off the UI thread, then show it (select_path or
/// select_name selected)
pub(crate) fn start_async_dir_scan(
    app: App,
    dirname: &[u8],
    select_path: Option<&[u8]>,
    select_name: Option<&[u8]>,
    keep_view: bool,
    preview: bool,
    expand_all: bool,
) {
    let cancellable = app.explorer.new_dir_cancellable();
    if !keep_view {
        app.explorer.set_dir_scan_pending(true); // the rows shown are not this listing's yet
    }
    cancel_git_scan();

    let (show_hidden, sort_mode) = (app.explorer.show_hidden.get(), app.explorer.sort_mode.get());
    let scan = DirScan {
        app,
        dirname: g::canonicalize_filename(dirname, None),
        select_path: select_path.map(|p| g::canonicalize_filename(p, None)),
        select_name: select_name.map(<[u8]>::to_vec),
        refresh_preview: preview || (app.workspaces.switching.get() && !keep_view),
        keep_view,
        expand_all,
    };
    let expanded = app.explorer.expanded_paths().unwrap_or_default();
    let (worker_dir, worker_cancellable) = (scan.dirname.clone(), cancellable.clone());
    let worker = gio::spawn_blocking(move || {
        dir_scan_worker(&worker_dir, show_hidden, sort_mode, expanded, expand_all, &worker_cancellable)
    });
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = worker.await.ok().flatten();
        on_dir_scan_ready(scan, &cancellable, result);
    });
}
