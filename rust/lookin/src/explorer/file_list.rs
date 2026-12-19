//! The files view's listing (explorer/file_list.rs): directories read
//! off the UI thread (dir_scan) and shown as rows, rescans merged into the
//! rows shown, folders read when expanded, the git badges read after the
//! listing. The navigation and the actions are in file_list_nav.rs.
//!
//! Rows are RowObj, the workers gio::spawn_blocking; the application stays
//! a raw pointer until step 6 (read through the few helpers below).

use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT,
                              APP_EVENT_PREVIEW_STALE, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::AppData;
use crate::core::profile;
use crate::core::vfs::vfs_is_remote;
use crate::explorer::archive_tree::archive_tree_handle_row_toggled;
use crate::explorer::bookmarks::{bookmarks_append_rows, bookmarks_handle_row_toggled, bookmarks_reexpand};
use crate::explorer::dir_scan::{dir_scan_add_self, dir_scan_collect_expand_all, dir_scan_is_self, dir_scan_read,
                                dir_scan_read_async, DirScanNode, PathSet};
use crate::explorer::explorer_row::{ExplorerRow, RowObj};
use crate::explorer::explorer_tree::ExplorerTreeObj;
use crate::explorer::file_list_nav::refresh_listing;
use crate::explorer::fs_watch::sync_directory_monitors;
use crate::explorer::remote::remote_handle_row_toggled;
use crate::explorer::tree_nav::{block_selection_handler, tree_nav_select_by_name, tree_nav_select_by_path,
                                tree_nav_select_first, tree_nav_selected_row, tree_nav_set_view, tree_nav_tree};
use crate::formats::archive_extract::archive_extract_can_browse;
use crate::gettext::tr;
use crate::git::git_remote::git_remote_scan;
use crate::git::git_state::{git_state_badge, git_state_free, git_state_make, git_state_same_badges, git_state_same_counts,
                            GitState};
use crate::git::git_tab::git_tab_update;
use crate::git::git_utils::{find_git_root, git_read_ahead_behind, scan_git_statuses};
use crate::glib::{self as g, Gboolean, FALSE};
use crate::notes::notes::{notes_append_rows, notes_handle_row_toggled, notes_reexpand};
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::{from_glib_full, from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

pub(crate) use crate::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_GAMES,
                                        SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};
/// A level with more changes than this is rebuilt (one model change instead
/// of many)
const MERGE_MAX_CHANGES: c_uint = 64;
/// Expand all stops opening folders past this many rows: they are built on
/// the UI thread
const EXPAND_ALL_MAX_ROWS: c_uint = 10000;

type Row = *mut ExplorerRow;

/// g_strcmp0() == 0
///
/// # Safety
/// `a` and `b` NULL or C strings.
pub(crate) unsafe fn same(a: *const c_char, b: *const c_char) -> bool {
    gffi::g_strcmp0(a, b) == 0
}

// ---- The application (a raw pointer until step 6) -----------------------

/// The application's fields, read at once (`app` the application: it
/// outlives every call of this module, all on the main thread)
fn app_ref<'a>(app: *mut AppData) -> &'a AppData {
    // SAFETY: see above; the reference is never kept across a call
    unsafe { &*app }
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: the application (step 6)
    unsafe { app_emit(app, event) };
}

fn sync_monitors(app: *mut AppData) {
    // SAFETY: the application (step 6)
    unsafe { sync_directory_monitors(app) };
}

fn view(app: *mut AppData) -> c_int {
    app_ref(app).sidebar_view
}

/// app->base_dir, None if unset
fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: NULL or the application's C string
    unsafe { g::cstr(app_ref(app).base_dir) }.map(<[u8]>::to_vec)
}

fn set_dir_scan_pending(app: *mut AppData, pending: bool) {
    // SAFETY: the application (step 6)
    unsafe { (*app).dir_scan_pending = pending as Gboolean };
}

/// The paths of app->expanded_paths, None without the table
fn expanded_paths(app: *mut AppData) -> Option<PathSet> {
    let table = app_ref(app).expanded_paths;
    if table.is_null() {
        return None;
    }
    // SAFETY: the application's set of C strings
    let paths = unsafe { g::hash_table_pairs(table.cast()) }
        .into_iter()
        .filter_map(|(k, _)| unsafe { g::cstr(k.cast()) }.map(<[u8]>::to_vec))
        .collect();
    Some(paths)
}

fn expanded_contains(app: *mut AppData, path: &[u8]) -> bool {
    let table = app_ref(app).expanded_paths;
    let c = g::cstring(path);
    // SAFETY: NULL or the application's set of C strings; a C string
    !table.is_null() && unsafe { gffi::g_hash_table_contains(table, c.as_ptr().cast()) } != FALSE
}

fn expanded_add(app: *mut AppData, path: &[u8]) {
    let table = app_ref(app).expanded_paths;
    if !table.is_null() {
        // SAFETY: the application's set, which takes the new string
        unsafe { gffi::g_hash_table_add(table, g::strdup(path).cast()) };
    }
}

/// Forget path and the paths below it
fn expanded_remove_under(app: *mut AppData, path: &[u8]) {
    let table = app_ref(app).expanded_paths;
    if table.is_null() {
        return;
    }
    // SAFETY: the application's set of C strings, iterated by GLib's
    // iterator (which removes the current key)
    unsafe {
        let mut iter: gffi::GHashTableIter = std::mem::zeroed();
        let mut key: gffi::gpointer = null_mut();
        gffi::g_hash_table_iter_init(&mut iter, table);
        while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            let p = g::cstr(key as *const c_char).unwrap_or_default();
            if p == path || (p.starts_with(path) && p.get(path.len()) == Some(&b'/')) {
                gffi::g_hash_table_iter_remove(&mut iter);
            }
        }
    }
}

/// The badge markup of path in the application's git state ("" if none)
fn git_badge(app: *mut AppData, path: &[u8]) -> Vec<u8> {
    if app.is_null() {
        return Vec::new();
    }
    let c = g::cstring(path);
    // SAFETY: the application's state (NULL or a state), a C string; the
    // badge is copied at once
    unsafe { g::cstr(git_state_badge(app_ref(app).git_state.cast(), c.as_ptr())) }.unwrap_or_default().to_vec()
}

/// The widget of a field of the application, None if unset
fn app_widget(w: *mut gtk4::ffi::GtkWidget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live widget of the window (not floating)
    unsafe { from_glib_none(w) }
}

/// app->dir_cancellable cancelled and dropped: the running directory scan's
/// result is ignored
pub(crate) fn cancel_dir_scan(app: *mut AppData) {
    // SAFETY: the application's cancellable, NULL or a reference it owns
    // (handed over here)
    let c: Option<gio::Cancellable> = unsafe {
        let c = (*app).dir_cancellable;
        (*app).dir_cancellable = null_mut();
        from_glib_full(c)
    };
    if let Some(c) = c {
        c.cancel();
    }
}

/// A new app->dir_cancellable (the previous one cancelled)
fn new_dir_cancellable(app: *mut AppData) -> gio::Cancellable {
    cancel_dir_scan(app);
    let c = gio::Cancellable::new();
    // SAFETY: the application keeps a reference of its own
    unsafe { (*app).dir_cancellable = c.to_glib_full() };
    c
}

fn row_raw_handled(app: *mut AppData, row: &RowObj, expanded: bool) -> bool {
    let (r, e) = (row.as_raw(), expanded as Gboolean);
    // SAFETY: the application, a live row (held by the caller)
    unsafe {
        bookmarks_handle_row_toggled(app, r, e) != FALSE
            || notes_handle_row_toggled(app, r, e) != FALSE
            || remote_handle_row_toggled(app, r, e) != FALSE
            || archive_tree_handle_row_toggled(app, r, e) != FALSE
    }
}

// ---- Git badges ---------------------------------------------------------

fn update_tree_git_statuses_recursive(app: *mut AppData, parent: &RowObj) {
    for row in parent.children() {
        let path = row.path_bytes();
        if !path.is_empty() {
            row.set_badge(git_badge(app, &path));
        }
        update_tree_git_statuses_recursive(app, &row);
    }
}

/// A state read by a worker, handed to the main thread
struct ScannedState(Box<GitState>);

// SAFETY: the state is moved whole to the main thread; nothing else holds
// its tables or strings
unsafe impl Send for ScannedState {}

/// The git status of base_dir (worker thread)
fn git_scan_worker(base_dir: &[u8], cancellable: &gio::Cancellable) -> Option<ScannedState> {
    let start = profile::start();
    if vfs_is_remote(base_dir) {
        // git status run on the machine
        let state = git_remote_scan(base_dir, Some(cancellable));
        profile::done(start, || [b"remote git status ", base_dir, b" (worker)"].concat());
        return state.map(ScannedState);
    }
    let dir = g::canonicalize_filename(base_dir, None);
    let statuses = scan_git_statuses(&dir);
    let upstream = git_read_ahead_behind(&dir);
    let (ahead, behind) = upstream.unwrap_or((0, 0));
    let root = find_git_root(base_dir);
    let state = git_state_make(statuses, root.as_deref(), upstream.is_some(), ahead, behind, None);
    profile::done(start, || [b"git status ", &dir[..], b" (worker)"].concat());
    Some(ScannedState(state))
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
fn on_git_scan_ready(app: *mut AppData, cancellable: &gio::Cancellable, scanned_dir: &[u8], state: Option<Box<GitState>>) {
    GIT_SCAN_RUNNING.with(|r| r.set(false));
    if GIT_SCAN_WANTED.with(|w| w.replace(false)) {
        // Files changed during the scan: one more scan, after this result
        glib::idle_add_local_once(move || start_async_git_scan(app));
    }
    let wanted = GIT_SCAN_CANCELLABLE.with_borrow(|c| c.as_ref() == Some(cancellable));
    if cancellable.is_cancelled()
        || !wanted
        || view(app) != SIDEBAR_VIEW_FILES
        || base_dir(app).as_deref() != Some(scanned_dir)
    {
        return;
    }
    let new = state.as_deref().map_or(std::ptr::null(), |s| s as *const GitState);
    // SAFETY: the application's state (NULL or a state) and the new one
    let (status_equal, counts_equal) = unsafe {
        let old = app_ref(app).git_state as *const GitState;
        (git_state_same_badges(old, new) != FALSE, git_state_same_counts(old, new) != FALSE)
    };
    if status_equal && counts_equal {
        return;
    }
    // SAFETY: the application owns its state: the old one freed, the new
    // one handed over
    unsafe {
        git_state_free((*app).git_state.cast());
        (*app).git_state = state.map_or(null_mut(), Box::into_raw).cast();
    }

    if !status_equal {
        if let Some(tree) = tree_nav_tree(app) {
            update_tree_git_statuses_recursive(app, &tree.root());
        }
        emit(app, APP_EVENT_CHROME_CHANGED);
        if tree_nav_selected_row(app).is_some_and(|sel| sel.is("dir")) {
            emit(app, APP_EVENT_PREVIEW_STALE);
        }
    }
    emit(app, APP_EVENT_STATUS_CHANGED);
}

/// The running git status scan's result dropped
fn cancel_git_scan() {
    if let Some(c) = GIT_SCAN_CANCELLABLE.with(RefCell::take) {
        c.cancel();
    }
}

/// Drop the result of the running git status scan (at exit)
///
/// # Safety
/// Main thread.
pub unsafe extern "C" fn cancel_git_status_scan(_app: *mut AppData) {
    cancel_git_scan();
}

/// Read the git status badges of app->base_dir off the UI thread
pub(crate) fn start_async_git_scan(app: *mut AppData) {
    let a = app_ref(app);
    if a.tree.is_null() || a.base_dir.is_null() || a.sidebar_view != SIDEBAR_VIEW_FILES {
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
    let dir = base_dir(app).unwrap_or_default();
    let (worker_dir, worker_cancellable) = (dir.clone(), cancellable.clone());
    let worker = gio::spawn_blocking(move || git_scan_worker(&worker_dir, &worker_cancellable));
    glib::MainContext::ref_thread_default().spawn_local(async move {
        match worker.await {
            Ok(state) => on_git_scan_ready(app, &cancellable, &dir, state.map(|s| s.0)),
            Err(_) => GIT_SCAN_RUNNING.with(|r| r.set(false)),
        }
    });
}

/// Re-read the git status badges in a worker thread, then update the rows
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn refresh_git_status_in_place(app: *mut AppData) {
    if !app.is_null() {
        start_async_git_scan(app);
    }
}

// ---- Views --------------------------------------------------------------

/// Show view in the explorer panel, or the files again when it is shown
pub(crate) fn toggle_sidebar_view(app: *mut AppData, view_asked: c_int) {
    if app.is_null() {
        return;
    }
    if let Some(vbox) = app_widget(app_ref(app).left_vbox).filter(|v| !v.is_visible()) {
        vbox.set_visible(true);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    tree_nav_set_view(app, if view(app) == view_asked { SIDEBAR_VIEW_FILES } else { view_asked });
    emit(app, APP_EVENT_CHROME_CHANGED);
    // SAFETY: the application
    unsafe { refresh_listing(app) };
    // Back to the files: the scan restores the selection
    if view(app) != SIDEBAR_VIEW_FILES || view_asked != SIDEBAR_VIEW_BOOKMARKS {
        tree_nav_select_first(app);
    }
}

fn any_expanded(app: *mut AppData) -> bool {
    !app.is_null() && expanded_paths(app).is_some_and(|p| !p.is_empty())
}

/// TRUE when a directory is expanded: the collapse / expand toggle collapses
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn files_any_expanded(app: *mut AppData) -> Gboolean {
    any_expanded(app) as Gboolean
}

/// Expand all reads the folders on a worker thread (start_async_dir_scan)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn toggle_collapse_expand_files(app: *mut AppData) {
    let Some(tree) = tree_nav_tree(app) else { return };
    if any_expanded(app) {
        tree.collapse_all();
        let table = app_ref(app).expanded_paths;
        if !table.is_null() {
            gffi::g_hash_table_remove_all(table);
        }
    } else if let Some(dir) = base_dir(app) {
        start_async_dir_scan(app, &dir, None, None, true, false, true);
    }
}

// ---- Rows ---------------------------------------------------------------

/// Placeholder child of an unread directory: keeps the expander visible
/// until the row is expanded and its contents are read
fn append_placeholder(parent: &RowObj, name: &[u8], label: &[u8], path: &[u8]) {
    parent.append("-", name, label, path);
}

fn append_dots(parent: &RowObj) {
    append_placeholder(parent, b"", b"...", b"");
}

/// Canonical path of entry i (node.dirname is canonical, a name has no
/// '/'; the "." entry is the directory itself)
fn entry_path(node: &DirScanNode, i: usize) -> Vec<u8> {
    let name = node.entries[i].name.to_bytes();
    if dir_scan_is_self(name) {
        return node.dirname.to_bytes().to_vec();
    }
    g::build_filename(node.dirname.to_bytes(), name)
}

/// The "." row of the top level, standing for the directory shown
fn row_is_self(row: &RowObj) -> bool {
    row.is("dir") && dir_scan_is_self(&row.name_bytes())
}

/// The top level listing of the files view: with its "." entry when the
/// hidden entries are shown
fn add_self_entry(node: &mut DirScanNode, show_hidden: bool) {
    if show_hidden {
        dir_scan_add_self(node);
    }
}

/// The row of entry i of node, made for parent but not added to it, with
/// its expanded levels below it
fn make_entry_row(parent: &RowObj, app: *mut AppData, node: &DirScanNode, i: usize) -> Option<RowObj> {
    let e = &node.entries[i];
    let name = e.name.to_bytes();
    let child_node = node.child(i);
    let can_full = entry_path(node, i);
    let git_badge = git_badge(app, &can_full);
    let row;
    if e.is_dir && dir_scan_is_self(name) {
        // The directory shown: no expander (its rows are the level itself)
        row = parent.new_child(false, "dir", name, name, &can_full)?;
        row.set_glyph(b"folder");
        row.set_badge(&git_badge);
        row.set_loaded(true);
    } else if e.is_dir {
        // Bare names: the tree draws the icons (explorer_tree.rs)
        row = parent.new_child(true, "dir", name, name, &can_full)?;
        row.set_glyph(b"folder");
        row.set_badge(&git_badge);
        row.set_loaded(child_node.is_some());
        match child_node {
            Some(child) => apply_dir_node_to_rows(&row, app, Some(child)),
            None => append_dots(&row),
        }
    } else {
        let is_buf = !app.is_null() && view(app) == SIDEBAR_VIEW_NOTES;
        let as_archive = !is_buf && archive_extract_can_browse(name);
        row = parent.new_child(as_archive, if is_buf { "buffer" } else { "file" }, name, name, &can_full)?;
        row.set_icon_name(name);
        if as_archive {
            // Rows start loaded: the first expansion must list the archive
            row.set_loaded(false);
            append_dots(&row);
        }
        row.set_badge(&git_badge);
    }
    Some(row)
}

/// The row of entry i of node, inserted under parent at position, with its
/// expanded levels below it
fn insert_entry_row(parent: &RowObj, position: c_uint, app: *mut AppData, node: &DirScanNode, i: usize) -> Option<RowObj> {
    let row = make_entry_row(parent, app, node, i)?;
    parent.insert_rows(position, std::slice::from_ref(&row));
    Some(row)
}

/// Apply a pre-scanned DirScanNode tree under parent (the root for the top
/// level), on the main thread
fn apply_dir_node_to_rows(parent: &RowObj, app: *mut AppData, node: Option<&DirScanNode>) {
    let top = parent.is_root();
    if top && !app.is_null() {
        if view(app) == SIDEBAR_VIEW_NOTES {
            // SAFETY: a live row, the application
            unsafe { notes_append_rows(parent.as_raw(), app) };
            return;
        }
        if view(app) == SIDEBAR_VIEW_BOOKMARKS {
            // SAFETY: a live row, the application
            unsafe { bookmarks_append_rows(parent.as_raw(), app) };
            return;
        }
    }
    let Some(node) = node else { return };
    if node.unreadable {
        let label = if top { tr("(cannot read directory)") } else { tr("  (cannot read directory)") };
        append_placeholder(parent, b"(cannot read directory)", label.to_bytes(), node.dirname.to_bytes());
        return;
    }
    if node.entries.is_empty() && !top {
        append_placeholder(parent, b"(empty)", tr("  (empty)").to_bytes(), b"");
        return;
    }
    // The whole level in one model change: the view handles one insertion,
    // not one per entry
    let rows: Vec<RowObj> = (0..node.entries.len()).filter_map(|i| make_entry_row(parent, app, node, i)).collect();
    parent.insert_rows(c_uint::MAX, &rows);
}

/// Read one directory level into parent's children
fn populate_level(parent: &RowObj, app: *mut AppData, dirname: &[u8], show_hidden: bool, sort_mode: c_int) {
    let exp = if app.is_null() { None } else { expanded_paths(app) };
    let start = profile::start();
    let mut node = dir_scan_read(dirname, show_hidden, sort_mode, exp.as_ref(), None);
    if parent.is_root() {
        add_self_entry(&mut node, show_hidden);
    }
    profile::done(start, || {
        let n = node.entries.len();
        [b"scan ", dirname, format!(": {n} entries (UI thread)").as_bytes()].concat()
    });
    let start = profile::start();
    apply_dir_node_to_rows(parent, app, Some(&node));
    profile::done(start, || [b"rows ", dirname].concat());
}

/// Fill the tree with a directory listing, synchronously (start-up); the
/// git badges follow from a worker thread
///
/// # Safety
/// `app` the application with its tree, `dirname` a C string.
pub unsafe extern "C" fn populate_tree(app: *mut AppData, dirname: *const c_char, show_hidden: Gboolean, sort_mode: c_int) {
    let Some(tree) = tree_nav_tree(app) else { return };
    tree.clear();
    let dirname = CStr::from_ptr(dirname).to_bytes();
    populate_level(&tree.root(), app, dirname, show_hidden != FALSE, sort_mode);
    start_async_git_scan(app);
}

/// Recursively expand directories that were previously expanded
fn reexpand_paths_recursive(app: *mut AppData, tree: &ExplorerTreeObj, parent: &RowObj) {
    let mut i = 0;
    while let Some(child) = parent.child(i) {
        if child.is("dir") && expanded_contains(app, &child.path_bytes()) {
            tree.set_expanded(&child, true);
            reexpand_paths_recursive(app, tree, &child);
        }
        i += 1;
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

/// The row shows entry i of node (same kind, name and path)
fn row_shows_entry(row: &RowObj, node: &DirScanNode, i: usize) -> bool {
    let e = &node.entries[i];
    row.is(if e.is_dir { "dir" } else { "file" }) && row.name_bytes() == e.name.to_bytes()
        && row.path_is(entry_path(node, i))
}

fn rebuild_level(app: *mut AppData, tree: &ExplorerTreeObj, parent: &RowObj, node: Option<&DirScanNode>,
                 out: &mut MergeResult) {
    if parent.is_root() {
        tree.clear();
    } else {
        parent.remove_children();
    }
    apply_dir_node_to_rows(parent, app, node);
    out.rebuilt.push(parent.clone());
}

/// Bring the rows under parent to node with the fewest changes: the rows of
/// entries still there stay (with their expansion, selection and scroll
/// position), new entries are inserted and gone ones removed. A level whose
/// order changed (another sort) or that changed a lot is rebuilt.
fn merge_level(app: *mut AppData, tree: &ExplorerTreeObj, parent: &RowObj, node: Option<&DirScanNode>,
               out: &mut MergeResult) {
    let n_old = parent.n_children();
    let listable = node.filter(|n| !n.unreadable && (!n.entries.is_empty() || parent.is_root()));
    let first_is_note = parent.child(0).is_some_and(|f| f.is("-"));
    let Some(node) = listable.filter(|_| !first_is_note) else {
        rebuild_level(app, tree, parent, node, out); // placeholder shown or wanted
        return;
    };
    let n_new = node.entries.len();
    // name -> entry index (a name twice: the last one, as the C's table)
    let mut index: HashMap<&[u8], usize> = HashMap::new();
    for (i, e) in node.entries.iter().enumerate() {
        index.insert(e.name.to_bytes(), i);
    }
    // Plan: which rows stay (in the entries' order)
    let mut kept: Vec<Option<usize>> = Vec::with_capacity(n_old as usize); // entry index of each row
    let mut n_kept: c_uint = 0;
    let mut last: Option<usize> = None;
    let mut ordered = true;
    for j in 0..n_old {
        let k = parent.child(j).and_then(|row| match index.get(&row.name_bytes()[..]) {
            Some(&idx) if row_shows_entry(&row, node, idx) => Some(idx),
            _ => None,
        });
        kept.push(k);
        if let Some(k) = k {
            ordered = ordered && last.is_none_or(|l| k > l);
            last = Some(k);
            n_kept += 1;
        }
    }
    // unsigned as in the C (rows of a name twice can outnumber the entries)
    let changes = (n_old.wrapping_sub(n_kept)).wrapping_add((n_new as c_uint).wrapping_sub(n_kept));
    if !ordered || changes > MERGE_MAX_CHANGES {
        rebuild_level(app, tree, parent, Some(node), out);
        return;
    }
    for j in (0..n_old).rev() {
        if kept[j as usize].is_none() {
            parent.remove_at(j);
        }
    }
    let mut pos: c_uint = 0;
    for i in 0..n_new {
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
                    apply_dir_node_to_rows(&row, app, child_node);
                    row.set_loaded(true);
                    out.new_dirs.push(row);
                }
            }
            None => {
                let row = insert_entry_row(parent, pos, app, node, i);
                if let Some(row) = row.filter(|_| child_node.is_some()) {
                    out.new_dirs.push(row);
                }
            }
        }
        pos += 1;
    }
}

/// The rows shown list dirname (its top level is up to date or nearly)
fn rows_list_dir(app: *mut AppData, tree: &ExplorerTreeObj, dirname: &[u8]) -> bool {
    let Some(first) = tree.root().child(0) else { return false };
    let path = first.path_bytes();
    if first.is("-") || path.is_empty() || view(app) != SIDEBAR_VIEW_FILES {
        return false;
    }
    let parent = if row_is_self(&first) { path } else { g::dirname(&path) };
    parent == g::canonicalize_filename(dirname, None)
}

/// Merge a rescan of the directory shown into its rows, then expand the
/// folders it inserted that were expanded
fn merge_scan(app: *mut AppData, tree: &ExplorerTreeObj, root_node: &DirScanNode) {
    let mut out = MergeResult::default();
    merge_level(app, tree, &tree.root(), Some(root_node), &mut out);
    for row in &out.new_dirs {
        if expanded_contains(app, &row.path_bytes()) {
            tree.set_expanded(row, true);
            reexpand_paths_recursive(app, tree, row);
        }
    }
    for row in &out.rebuilt {
        reexpand_paths_recursive(app, tree, row);
    }
}

// ---- Folders expanded and collapsed -------------------------------------

/// Level of an expanded folder read: shown if the row still waits for it
/// (not collapsed, rescanned or dropped with the tree meanwhile)
fn on_level_read(app: *mut AppData, row: RowObj, start_us: i64, node: Option<DirScanNode>) {
    let path = row.path_bytes();
    profile::done(start_us, || {
        let n = node.as_ref().map_or(0, |n| n.entries.len());
        [b"expand ", &path[..], format!(": {n} entries (scan, worker)").as_bytes()].concat()
    });
    let start = profile::start();
    let Some(tree) = tree_nav_tree(app) else { return };
    let Some(node) = node.as_ref().filter(|_| {
        !row.loaded() && view(app) == SIDEBAR_VIEW_FILES && tree.contains(&row) && tree.is_expanded(&row)
    }) else {
        return;
    };
    row.remove_children();
    apply_dir_node_to_rows(&row, app, Some(node));
    row.set_loaded(true);
    set_batch_expanding(true);
    reexpand_paths_recursive(app, &tree, &row);
    set_batch_expanding(false);
    sync_monitors(app);
    profile::done(start, || [b"expand ", &path[..], b" (rows)"].concat());
}

/// Directory row expanded: record the path and, the first time, read its
/// contents on a worker thread (the "..." placeholder stays meanwhile)
fn on_dir_expanded(app: *mut AppData, row: &RowObj) {
    let path = row.path_bytes();
    if !app_ref(app).expanded_paths.is_null() {
        expanded_add(app, &path);
        if !batch_expanding() {
            sync_monitors(app);
        }
    }
    if !row.loaded() && !path.is_empty() {
        let (row, start_us) = (row.clone(), profile::start());
        let a = app_ref(app);
        dir_scan_read_async(&path, a.show_hidden != FALSE, a.sort_mode, expanded_paths(app),
                            Box::new(move |node| on_level_read(app, row, start_us, node)));
    }
}

/// Directory row collapsed: forget it (and its subdirectories) and drop the
/// children so the next expansion reads the directory again
fn on_dir_collapsed(app: *mut AppData, row: &RowObj) {
    if !app_ref(app).expanded_paths.is_null() {
        expanded_remove_under(app, &row.path_bytes());
        sync_monitors(app);
    }
    row.remove_children();
    append_dots(row);
    row.set_loaded(false);
}

/// A row was expanded or collapsed (explorer_tree "row-toggled"): lazy
/// loading of directories, folder icons
///
/// # Safety
/// `row` a row of the tree, `user_data` the application.
pub unsafe extern "C" fn on_tree_row_toggled(_tree: *mut c_void, row: Row, expanded: Gboolean, user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    if let Some(row) = RowObj::from_raw(row) {
        row_toggled(app, &row, expanded != FALSE);
    }
}

fn row_toggled(app: *mut AppData, row: &RowObj, expanded: bool) {
    if row_raw_handled(app, row, expanded) || !row.is("dir") {
        return;
    }
    if expanded {
        on_dir_expanded(app, row);
    } else {
        on_dir_collapsed(app, row);
    }
    let a = app_ref(app);
    if a.switching_ws == FALSE && a.dir_scan_pending == FALSE && !batch_expanding() {
        emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

// ---- Directory scans ----------------------------------------------------

/// A directory scan, as the main thread keeps it
struct DirScan {
    app: *mut AppData,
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
fn dir_scan_worker(dirname: &[u8], show_hidden: bool, sort_mode: c_int, mut expanded: PathSet, expand_all: bool,
                   cancellable: &gio::Cancellable)
                   -> Option<(DirScanNode, PathSet)> {
    if cancellable.is_cancelled() {
        return None;
    }
    if expand_all {
        dir_scan_collect_expand_all(dirname, show_hidden, EXPAND_ALL_MAX_ROWS, &mut expanded, Some(cancellable));
    }
    let mut node = dir_scan_read(dirname, show_hidden, sort_mode, Some(&expanded), Some(cancellable));
    add_self_entry(&mut node, show_hidden);
    if cancellable.is_cancelled() {
        return None;
    }
    Some((node, expanded))
}

/// The rows under parent already show node: same entries in the same order,
/// same expanded folders (any doubt counts as a difference)
fn rows_match_node(app: *mut AppData, tree: &ExplorerTreeObj, parent: &RowObj, node: Option<&DirScanNode>) -> bool {
    if parent.is_root() && view(app) != SIDEBAR_VIEW_FILES {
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
        let Some(row) = parent.child(i as c_uint) else { return false };
        if !row_shows_entry(&row, node, i) {
            return false;
        }
        if e.is_dir && !row_is_self(&row) {
            let child_node = node.child(i);
            let expanded = child_node.is_some();
            if row.loaded() != expanded || tree.is_expanded(&row) != expanded {
                return false;
            }
            if expanded && !rows_match_node(app, tree, &row, child_node) {
                return false;
            }
        }
    }
    true
}

/// Select the row asked for when the scan started (the preview handler is
/// blocked while a path is restored: a plain refresh keeps the preview as
/// it is)
fn restore_selection(app: *mut AppData, tree: &ExplorerTreeObj, scan: &DirScan) {
    if let Some(path) = &scan.select_path {
        block_selection_handler(app, true);
        let found = tree_nav_select_by_path(app, path);
        block_selection_handler(app, false);
        if !found {
            tree_nav_select_first(app);
        }
    } else if scan.select_name.as_ref().is_none_or(|name| !tree_nav_select_by_name(app, name)) {
        tree_nav_select_first(app);
    }
    // After a workspace switch the preview must show this workspace's
    // selection instead of the previous one
    if scan.refresh_preview {
        tree.emit_by_name::<()>("selection-changed", &[]);
    }
}

/// The current page of the preview notebook, None if not shown there
fn preview_notebook(app: *mut AppData) -> Option<gtk4::Notebook> {
    let a = app_ref(app);
    if a.editor_dedicated != FALSE {
        return None;
    }
    app_widget(a.notebook)?.downcast().ok()
}

fn on_dir_scan_ready(mut scan: DirScan, cancellable: &gio::Cancellable, result: Option<(DirScanNode, PathSet)>) {
    let app = scan.app;
    let current: *mut gio::ffi::GCancellable = cancellable.to_glib_none().0;
    if cancellable.is_cancelled() || current != app_ref(app).dir_cancellable {
        return;
    }
    set_dir_scan_pending(app, false);
    let Some((root_node, expanded)) = result else { return };
    let Some(tree) = tree_nav_tree(app) else { return };
    if scan.expand_all && !app_ref(app).expanded_paths.is_null() {
        for path in &expanded {
            expanded_add(app, path);
        }
    }

    if rows_match_node(app, &tree, &tree.root(), Some(&root_node)) {
        // Nothing changed: the rows, their expansion and the scroll position stay
        if scan.keep_view && tree_nav_selected_row(app).is_some() {
            start_async_git_scan(app);
            return;
        }
        restore_selection(app, &tree, &scan);
        emit(app, APP_EVENT_CHROME_CHANGED);
        start_async_git_scan(app);
        return;
    }

    if scan.keep_view {
        // The rows shown are rebuilt: keep the row selected now, not the
        // one selected when the scan started
        if let Some(path) = tree_nav_selected_row(app).map(|s| s.path_bytes()).filter(|p| !p.is_empty()) {
            scan.select_path = Some(path);
        }
    }

    block_selection_handler(app, true);

    let saved_page = preview_notebook(app).and_then(|n| n.current_page());

    // The same directory again (files changed): merged into the rows
    // shown, so the rows left as they were keep their state
    let merged = rows_list_dir(app, &tree, &scan.dirname);
    set_batch_expanding(true);
    if merged {
        merge_scan(app, &tree, &root_node);
    } else {
        tree.clear();
        let root = tree.root();
        apply_dir_node_to_rows(&root, app, Some(&root_node));
        reexpand_paths_recursive(app, &tree, &root);
        // SAFETY: the application
        unsafe {
            bookmarks_reexpand(app);
            notes_reexpand(app);
        }
    }
    set_batch_expanding(false);
    sync_monitors(app);
    if scan.expand_all && app_ref(app).switching_ws == FALSE {
        emit(app, APP_EVENT_LAYOUT_CHANGED); // the workspace keeps the expansion
    }
    block_selection_handler(app, false);
    let sel = if merged { tree_nav_selected_row(app) } else { None };
    if sel.is_none_or(|s| scan.refresh_preview || Some(s.path_bytes()) != scan.select_path) {
        restore_selection(app, &tree, &scan);
    }

    if let Some(page) = saved_page.filter(|&p| p > 0) {
        if let Some(notebook) = preview_notebook(app) {
            notebook.set_current_page(Some(page));
        }
    }

    emit(app, APP_EVENT_CHROME_CHANGED);
    // SAFETY: the application and its C string
    unsafe { git_tab_update(app, app_ref(app).base_dir) };
    // Rows got the badges known so far (kept from the previous scan: they
    // are keyed by full path, so another repository's never match); git
    // runs now
    start_async_git_scan(app);
}

/// Read dirname off the UI thread, then show it (select_path or
/// select_name selected)
pub(crate) fn start_async_dir_scan(app: *mut AppData, dirname: &[u8], select_path: Option<&[u8]>,
                                   select_name: Option<&[u8]>, keep_view: bool, preview: bool, expand_all: bool) {
    let cancellable = new_dir_cancellable(app);
    if !keep_view {
        set_dir_scan_pending(app, true); // the rows shown are not this listing's yet
    }
    cancel_git_scan();

    let a = app_ref(app);
    let (show_hidden, sort_mode) = (a.show_hidden != FALSE, a.sort_mode);
    let scan = DirScan {
        app,
        dirname: g::canonicalize_filename(dirname, None),
        select_path: select_path.map(|p| g::canonicalize_filename(p, None)),
        select_name: select_name.map(<[u8]>::to_vec),
        refresh_preview: preview || (a.switching_ws != FALSE && !keep_view),
        keep_view,
        expand_all,
    };
    let expanded = expanded_paths(app).unwrap_or_default();
    let (worker_dir, worker_cancellable) = (scan.dirname.clone(), cancellable.clone());
    let worker = gio::spawn_blocking(move || {
        dir_scan_worker(&worker_dir, show_hidden, sort_mode, expanded, expand_all, &worker_cancellable)
    });
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = worker.await.ok().flatten();
        on_dir_scan_ready(scan, &cancellable, result);
    });
}
