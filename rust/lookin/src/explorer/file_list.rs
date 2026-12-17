//! The files view's listing (src/explorer/file_list.h): directories read
//! off the UI thread (dir_scan) and shown as rows, rescans merged into the
//! rows shown, folders read when expanded, the git badges read after the
//! listing. The navigation and the actions are in file_list_nav.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::explorer::bookmarks::{bookmarks_append_rows, bookmarks_handle_row_toggled, bookmarks_reexpand};
use crate::explorer::remote::remote_handle_row_toggled;
use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::AppData;
use crate::core::profile;
use crate::core::vfs::vfs_is_remote;
use crate::explorer::archive_tree::archive_tree_handle_row_toggled;
use crate::explorer::dir_scan::{dir_scan_add_self, dir_scan_collect_expand_all, dir_scan_is_self, dir_scan_node_free,
                                dir_scan_read, dir_scan_read_async, dir_scan_read_finish, DirScanEntry, DirScanNode};
use crate::explorer::explorer_row::{explorer_row_append, explorer_row_child, explorer_row_insert_rows, explorer_row_is,
                                    explorer_row_n_children, explorer_row_new_child, explorer_row_remove_at,
                                    explorer_row_remove_children, explorer_row_set_badge, explorer_row_set_glyph,
                                    explorer_row_set_icon_name, explorer_row_set_loaded, ExplorerRow};
use crate::explorer::explorer_tree::{explorer_tree_clear, explorer_tree_collapse_all, explorer_tree_contains,
                                     explorer_tree_get_root, explorer_tree_is_expanded, explorer_tree_set_expanded};
use crate::explorer::fs_watch::sync_directory_monitors;
use crate::explorer::tree_nav::{explorer_set_view, select_by_name, select_by_path, select_first_row,
                                tree_nav_block_selection_handler, tree_nav_selected, tree_nav_unblock_selection_handler};
use crate::explorer::file_list_nav::refresh_listing;
use crate::formats::archive_extract::archive_extract_can_browse;
use crate::gettext::tr_static;
use crate::git::git_remote::git_remote_scan;
use crate::git::git_state::{git_state_badge, git_state_free, git_state_new, git_state_same_badges, git_state_same_counts,
                            GitState};
use crate::git::git_tab::git_tab_update;
use crate::git::git_utils::{find_git_root, git_read_ahead_behind, scan_git_statuses};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::notes::notes::{notes_append_rows, notes_handle_row_toggled, notes_reexpand};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// SIDEBAR_VIEW_* (app_types.h)
pub(crate) const SIDEBAR_VIEW_FILES: c_int = 0;
pub(crate) const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
pub(crate) const SIDEBAR_VIEW_NOTES: c_int = 2;
pub(crate) const SIDEBAR_VIEW_REMOTE: c_int = 3;
pub(crate) const SIDEBAR_VIEW_GAMES: c_int = 4;
/// APP_EVENT_LAYOUT_REBUILT (app_events.h)
pub(crate) const APP_EVENT_LAYOUT_REBUILT: c_int = 4;
/// APP_EVENT_PREVIEW_STALE (app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// A level with more changes than this is rebuilt (one model change instead
/// of many)
const MERGE_MAX_CHANGES: c_uint = 64;
/// Expand all stops opening folders past this many rows: they are built on
/// the UI thread
const EXPAND_ALL_MAX_ROWS: c_uint = 10000;

type Row = *mut ExplorerRow;

pub(crate) unsafe fn cstr<'a>(p: *const c_char) -> Option<&'a CStr> {
    if p.is_null() {
        None
    } else {
        Some(CStr::from_ptr(p))
    }
}

unsafe fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    cstr(p).map_or(&[][..], |c| c.to_bytes())
}

/// g_strcmp0() == 0
pub(crate) unsafe fn same(a: *const c_char, b: *const c_char) -> bool {
    gffi::g_strcmp0(a, b) == 0
}

unsafe fn is(row: Row, type_: &CStr) -> bool {
    explorer_row_is(row, type_.as_ptr()) != FALSE
}

// ---- Git badges ---------------------------------------------------------

unsafe fn update_tree_git_statuses_recursive(parent: Row, git: *const GitState) {
    let mut i = 0;
    while i < explorer_row_n_children(parent) {
        let row = explorer_row_child(parent, i);
        if *(*row).path != 0 {
            let badge = git_state_badge(git, (*row).path);
            explorer_row_set_badge(row, if badge.is_null() { c"".as_ptr() } else { badge });
        }
        update_tree_git_statuses_recursive(row, git);
        i += 1;
    }
}

struct GitScanTaskData {
    app: *mut AppData,
    /// app->base_dir when the scan started
    base_dir: *mut c_char,
    /// read by the scan
    state: *mut GitState,
}

unsafe extern "C" fn git_scan_task_data_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut GitScanTaskData);
    gffi::g_free(td.base_dir.cast());
    git_state_free(td.state);
}

unsafe extern "C" fn git_scan_thread_func(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                          cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut GitScanTaskData);
    let start = profile::profile_start();
    if vfs_is_remote(td.base_dir) != FALSE {
        // git status run on the machine
        td.state = git_remote_scan(td.base_dir, cancellable.cast());
        profile::done(start, || [b"remote git status ", bytes(td.base_dir), b" (worker)"].concat());
        gio::g_task_return_boolean(task, TRUE);
        return;
    }
    let dir = gffi::g_canonicalize_filename(td.base_dir, null());
    let statuses = scan_git_statuses(dir);
    let (mut ahead, mut behind): (c_uint, c_uint) = (0, 0);
    let has_upstream = git_read_ahead_behind(dir, &mut ahead, &mut behind);
    let root = find_git_root(td.base_dir);
    td.state = git_state_new(statuses.cast(), root, has_upstream, ahead, behind);
    profile::done(start, || [b"git status ", bytes(dir), b" (worker)"].concat());
    gffi::g_free(root.cast());
    gffi::g_free(dir.cast());
    gio::g_task_return_boolean(task, TRUE);
}

// One scan at a time: libgit2 cannot stop a status scan, so a scan asked
// while one runs (files keep changing during a build) waits for its end
// instead of piling up worker threads
thread_local! {
    static GIT_SCAN_RUNNING: Cell<bool> = const { Cell::new(false) };
    static GIT_SCAN_WANTED: Cell<bool> = const { Cell::new(false) };
    /// the scan whose result is wanted
    static GIT_SCAN_CANCELLABLE: Cell<*mut gio::GCancellable> = const { Cell::new(null_mut()) };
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

unsafe extern "C" fn rescan_idle(data: *mut c_void) -> Gboolean {
    start_async_git_scan(data.cast());
    FALSE
}

/// Git badges arrive after the listing: update the rows (and a directory
/// preview, which shows git counts) only when something changed
unsafe extern "C" fn on_git_scan_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let cancellable = gio::g_task_get_cancellable(task);
    let td = &mut *(gio::g_task_get_task_data(task) as *mut GitScanTaskData);
    let app = td.app;
    GIT_SCAN_RUNNING.with(|r| r.set(false));
    if GIT_SCAN_WANTED.with(|w| w.replace(false)) {
        // Files changed during the scan: one more scan, after this result
        gffi::g_idle_add_full(gffi::G_PRIORITY_DEFAULT_IDLE, Some(rescan_idle), app.cast(), None);
    }
    if gio::g_cancellable_is_cancelled(cancellable) != FALSE
        || cancellable != GIT_SCAN_CANCELLABLE.with(Cell::get)
        || (*app).sidebar_view != SIDEBAR_VIEW_FILES
        || !same(td.base_dir, (*app).base_dir)
    {
        return;
    }
    let old = (*app).git_state as *const GitState;
    let status_equal = git_state_same_badges(old, td.state) != FALSE;
    if status_equal && git_state_same_counts(old, td.state) != FALSE {
        return;
    }
    git_state_free((*app).git_state.cast());
    (*app).git_state = td.state.cast();
    td.state = null_mut();

    if !status_equal {
        update_tree_git_statuses_recursive(explorer_tree_get_root((*app).tree), (*app).git_state.cast());
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        let sel = tree_nav_selected(app);
        if !sel.is_null() && is(sel, c"dir") {
            app_emit(app, APP_EVENT_PREVIEW_STALE);
        }
    }
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// Drop the result of the running git status scan (at exit)
///
/// # Safety
/// Main thread.
#[no_mangle]
pub unsafe extern "C" fn cancel_git_status_scan(_app: *mut AppData) {
    let c = GIT_SCAN_CANCELLABLE.with(|c| c.replace(null_mut()));
    if !c.is_null() {
        gio::g_cancellable_cancel(c);
        gobject::g_object_unref(c.cast());
    }
}

/// Read the git status badges of app->base_dir off the UI thread
pub(crate) unsafe fn start_async_git_scan(app: *mut AppData) {
    if (*app).tree.is_null() || (*app).base_dir.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_FILES {
        cancel_git_status_scan(app);
        return;
    }
    if GIT_SCAN_RUNNING.with(Cell::get) {
        // The running scan's result is kept only if it is still for this
        // directory (checked when it ends); a fresh scan follows it
        GIT_SCAN_WANTED.with(|w| w.set(true));
        return;
    }
    cancel_git_status_scan(app);
    GIT_SCAN_RUNNING.with(|r| r.set(true));
    let cancellable = gio::g_cancellable_new();
    GIT_SCAN_CANCELLABLE.with(|c| c.set(cancellable));
    let td = Box::new(GitScanTaskData { app, base_dir: gffi::g_strdup((*app).base_dir), state: null_mut() });
    let task = gio::g_task_new(null_mut(), cancellable, Some(on_git_scan_ready), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(git_scan_task_data_free));
    gio::g_task_run_in_thread(task, Some(git_scan_thread_func));
    gobject::g_object_unref(task.cast());
}

/// Re-read the git status badges in a worker thread, then update the rows
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn refresh_git_status_in_place(app: *mut AppData) {
    if !app.is_null() {
        start_async_git_scan(app);
    }
}

// ---- Views --------------------------------------------------------------

/// Show view in the explorer panel, or the files again when it is shown
pub(crate) unsafe fn toggle_sidebar_view(app: *mut AppData, view: c_int) {
    if app.is_null() {
        return;
    }
    if !(*app).left_vbox.is_null() && gtk::gtk_widget_get_visible((*app).left_vbox) == FALSE {
        gtk::gtk_widget_set_visible((*app).left_vbox, TRUE);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    explorer_set_view(app, if (*app).sidebar_view == view { SIDEBAR_VIEW_FILES } else { view });
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    refresh_listing(app);
    // Back to the files: the scan restores the selection
    if (*app).sidebar_view != SIDEBAR_VIEW_FILES || view != SIDEBAR_VIEW_BOOKMARKS {
        select_first_row(app);
    }
}

/// TRUE when a directory is expanded: the collapse / expand toggle collapses
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn files_any_expanded(app: *mut AppData) -> Gboolean {
    (!app.is_null() && !(*app).expanded_paths.is_null() && gffi::g_hash_table_size((*app).expanded_paths) > 0) as Gboolean
}

/// Expand all reads the folders on a worker thread (start_async_dir_scan)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn toggle_collapse_expand_files(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() {
        return;
    }
    if files_any_expanded(app) != FALSE {
        explorer_tree_collapse_all((*app).tree);
        if !(*app).expanded_paths.is_null() {
            gffi::g_hash_table_remove_all((*app).expanded_paths);
        }
    } else if !(*app).base_dir.is_null() {
        start_async_dir_scan(app, (*app).base_dir, null(), null(), true, false, true);
    }
}

// ---- Rows ---------------------------------------------------------------

/// Placeholder child of an unread directory: keeps the expander visible
/// until the row is expanded and its contents are read
unsafe fn append_placeholder(parent: Row, name: *const c_char, label: *const c_char, path: *const c_char) {
    explorer_row_append(parent, c"-".as_ptr(), name, label, path);
}

unsafe fn entry(node: *const DirScanNode, i: c_uint) -> *const DirScanEntry {
    ((*(*node).entries).data as *const DirScanEntry).add(i as usize)
}

unsafe fn n_entries(node: *const DirScanNode) -> c_uint {
    (*(*node).entries).len
}

/// Expanded level of the folder entry i of node, NULL if it was not expanded
unsafe fn entry_child_node(node: *const DirScanNode, i: c_uint) -> *const DirScanNode {
    let children = (*node).children;
    if !children.is_null() && i < (*children).len {
        *(*children).pdata.add(i as usize) as *const DirScanNode
    } else {
        null()
    }
}

/// Canonical path of entry i (node->dirname is canonical, a name has no
/// '/'; the "." entry is the directory itself). Caller frees.
unsafe fn entry_path(node: *const DirScanNode, i: c_uint) -> *mut c_char {
    let name = (*entry(node, i)).name;
    if dir_scan_is_self(name) != FALSE {
        return gffi::g_strdup((*node).dirname);
    }
    gffi::g_build_filename((*node).dirname, name, null::<c_char>())
}

/// The "." row of the top level, standing for the directory shown
pub(crate) unsafe fn row_is_self(row: Row) -> bool {
    !row.is_null() && is(row, c"dir") && dir_scan_is_self((*row).name) != FALSE
}

/// The top level listing of the files view: with its "." entry when the
/// hidden entries are shown
unsafe fn add_self_entry(node: *mut DirScanNode, show_hidden: Gboolean) {
    if show_hidden != FALSE {
        dir_scan_add_self(node);
    }
}

/// The row of entry i of node, made for parent but not added to it (new
/// reference), with its expanded levels below it
unsafe fn make_entry_row(parent: Row, app: *mut AppData, node: *const DirScanNode, i: c_uint) -> Row {
    let e = &*entry(node, i);
    let child_node = entry_child_node(node, i);
    let can_full = entry_path(node, i);
    let b = if app.is_null() { null() } else { git_state_badge((*app).git_state.cast(), can_full) };
    let git_badge = if b.is_null() { c"".as_ptr() } else { b };
    let row;
    if e.is_dir != FALSE && dir_scan_is_self(e.name) != FALSE {
        // The directory shown: no expander (its rows are the level itself)
        row = explorer_row_new_child(parent, FALSE, c"dir".as_ptr(), e.name, e.name, can_full);
        explorer_row_set_glyph(row, c"folder".as_ptr());
        explorer_row_set_badge(row, git_badge);
        explorer_row_set_loaded(row, TRUE);
    } else if e.is_dir != FALSE {
        // Bare names: the tree draws the icons (explorer_tree.c)
        let is_expanded = !child_node.is_null();
        row = explorer_row_new_child(parent, TRUE, c"dir".as_ptr(), e.name, e.name, can_full);
        explorer_row_set_glyph(row, c"folder".as_ptr());
        explorer_row_set_badge(row, git_badge);
        explorer_row_set_loaded(row, is_expanded as Gboolean);
        if is_expanded {
            apply_dir_node_to_rows(row, app, child_node);
        } else {
            append_placeholder(row, c"".as_ptr(), c"...".as_ptr(), c"".as_ptr());
        }
    } else {
        let is_buf = !app.is_null() && (*app).sidebar_view == SIDEBAR_VIEW_NOTES;
        let as_archive = !is_buf && archive_extract_can_browse(e.name) != FALSE;
        row = explorer_row_new_child(parent, as_archive as Gboolean,
                                     if is_buf { c"buffer".as_ptr() } else { c"file".as_ptr() }, e.name, e.name,
                                     can_full);
        explorer_row_set_icon_name(row, e.name);
        if as_archive {
            // Rows start loaded: the first expansion must list the archive
            explorer_row_set_loaded(row, FALSE);
            append_placeholder(row, c"".as_ptr(), c"...".as_ptr(), c"".as_ptr());
        }
        explorer_row_set_badge(row, git_badge);
    }
    gffi::g_free(can_full.cast());
    row
}

/// The rows given inserted under parent at position (G_MAXUINT: appended),
/// the array's references dropped
unsafe fn insert_rows(parent: Row, position: c_uint, rows: Vec<Row>) {
    unsafe extern "C" fn unref(p: gffi::gpointer) {
        gobject::g_object_unref(p.cast());
    }
    let arr = gffi::g_ptr_array_new_full(rows.len() as c_uint, Some(unref));
    for r in rows {
        gffi::g_ptr_array_add(arr, r.cast());
    }
    explorer_row_insert_rows(parent, position, arr.cast());
    gffi::g_ptr_array_unref(arr); // the rows now owned by parent->children
}

/// The row of entry i of node, inserted under parent at position, with its
/// expanded levels below it
unsafe fn insert_entry_row(parent: Row, position: c_uint, app: *mut AppData, node: *const DirScanNode, i: c_uint) -> Row {
    let row = make_entry_row(parent, app, node, i);
    insert_rows(parent, position, vec![row]);
    row
}

/// Apply a pre-scanned DirScanNode tree under parent (the root for the top
/// level), on the main thread
unsafe fn apply_dir_node_to_rows(parent: Row, app: *mut AppData, node: *const DirScanNode) {
    let top = (*parent).is_root != FALSE;
    if top && !app.is_null() {
        if (*app).sidebar_view == SIDEBAR_VIEW_NOTES {
            notes_append_rows(parent, app);
            return;
        }
        if (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS {
            bookmarks_append_rows(parent, app);
            return;
        }
    }
    if node.is_null() {
        return;
    }
    if (*node).unreadable != FALSE {
        append_placeholder(parent, c"(cannot read directory)".as_ptr(),
                           if top { tr_static("(cannot read directory)") } else { tr_static("  (cannot read directory)") },
                           (*node).dirname);
        return;
    }
    if n_entries(node) == 0 && !top {
        append_placeholder(parent, c"(empty)".as_ptr(), tr_static("  (empty)"), c"".as_ptr());
        return;
    }
    // The whole level in one model change: the view handles one insertion,
    // not one per entry
    let rows = (0..n_entries(node)).map(|i| make_entry_row(parent, app, node, i)).collect();
    insert_rows(parent, c_uint::MAX, rows);
}

/// Read one directory level into parent's children
unsafe fn populate_level(parent: Row, app: *mut AppData, dirname: *const c_char, show_hidden: Gboolean, sort_mode: c_int) {
    let exp = if app.is_null() { null_mut() } else { (*app).expanded_paths };
    let start = profile::profile_start();
    let node = dir_scan_read(dirname, show_hidden, sort_mode, exp.cast(), null_mut());
    if (*parent).is_root != FALSE {
        add_self_entry(node, show_hidden);
    }
    profile::done(start, || {
        let n = if !node.is_null() && !(*node).entries.is_null() { n_entries(node) } else { 0 };
        [b"scan ", bytes(dirname), format!(": {n} entries (UI thread)").as_bytes()].concat()
    });
    let start = profile::profile_start();
    apply_dir_node_to_rows(parent, app, node);
    profile::done(start, || [b"rows ", bytes(dirname)].concat());
    dir_scan_node_free(node);
}

/// Fill the tree with a directory listing, synchronously (start-up); the
/// git badges follow from a worker thread
///
/// # Safety
/// `app` the application with its tree, `dirname` a C string.
#[no_mangle]
pub unsafe extern "C" fn populate_tree(app: *mut AppData, dirname: *const c_char, show_hidden: Gboolean, sort_mode: c_int) {
    explorer_tree_clear((*app).tree);
    populate_level(explorer_tree_get_root((*app).tree), app, dirname, show_hidden, sort_mode);
    start_async_git_scan(app);
}

/// Recursively expand directories that were previously expanded
///
/// # Safety
/// `app` the application, `parent` a row of its tree.
#[no_mangle]
pub unsafe extern "C" fn reexpand_paths_recursive(app: *mut AppData, parent: Row) {
    let mut i = 0;
    while i < explorer_row_n_children(parent) {
        let child = explorer_row_child(parent, i);
        if is(child, c"dir") && gffi::g_hash_table_contains((*app).expanded_paths, (*child).path.cast()) != FALSE {
            explorer_tree_set_expanded((*app).tree, child, TRUE);
            reexpand_paths_recursive(app, child);
        }
        i += 1;
    }
}

// ---- Rescan results merged into the rows shown --------------------------

#[derive(Default)]
struct MergeResult {
    /// folder rows inserted with an expanded level
    new_dirs: Vec<Row>,
    /// rows whose children were all rebuilt
    rebuilt: Vec<Row>,
}

/// The row shows entry i of node (same kind, name and path)
unsafe fn row_shows_entry(row: Row, node: *const DirScanNode, i: c_uint) -> bool {
    let e = &*entry(node, i);
    if !is(row, if e.is_dir != FALSE { c"dir" } else { c"file" }) || !same((*row).name, e.name) {
        return false;
    }
    let path = entry_path(node, i);
    let same_path = same((*row).path, path);
    gffi::g_free(path.cast());
    same_path
}

unsafe fn rebuild_level(app: *mut AppData, parent: Row, node: *const DirScanNode, out: &mut MergeResult) {
    if (*parent).is_root != FALSE {
        explorer_tree_clear((*app).tree);
    } else {
        explorer_row_remove_children(parent);
    }
    apply_dir_node_to_rows(parent, app, node);
    out.rebuilt.push(parent);
}

/// Bring the rows under parent to node with the fewest changes: the rows of
/// entries still there stay (with their expansion, selection and scroll
/// position), new entries are inserted and gone ones removed. A level whose
/// order changed (another sort) or that changed a lot is rebuilt.
unsafe fn merge_level(app: *mut AppData, parent: Row, node: *const DirScanNode, out: &mut MergeResult) {
    let n_old = explorer_row_n_children(parent);
    let listable = !node.is_null()
        && (*node).unreadable == FALSE
        && !(*node).entries.is_null()
        && (n_entries(node) > 0 || (*parent).is_root != FALSE);
    let first = explorer_row_child(parent, 0);
    if !listable || (!first.is_null() && is(first, c"-")) {
        rebuild_level(app, parent, node, out); // placeholder shown or wanted
        return;
    }
    let n_new = n_entries(node);
    // name -> entry index (a name twice: the last one, as the C's table)
    let mut index: HashMap<&[u8], c_uint> = HashMap::new();
    for i in 0..n_new {
        index.insert(bytes((*entry(node, i)).name), i);
    }
    // Plan: which rows stay (in the entries' order)
    let mut kept: Vec<i64> = Vec::with_capacity(n_old as usize); // entry index of each row, -1 when it goes
    let mut n_kept: c_uint = 0;
    let mut last: i64 = -1;
    let mut ordered = true;
    for j in 0..n_old {
        let row = explorer_row_child(parent, j);
        let k = match index.get(bytes((*row).name)) {
            Some(&idx) if row_shows_entry(row, node, idx) => idx as i64,
            _ => -1,
        };
        kept.push(k);
        if k >= 0 {
            ordered = ordered && k > last;
            last = k;
            n_kept += 1;
        }
    }
    // unsigned as in the C (rows of a name twice can outnumber the entries)
    let changes = (n_old.wrapping_sub(n_kept)).wrapping_add(n_new.wrapping_sub(n_kept));
    if !ordered || changes > MERGE_MAX_CHANGES {
        rebuild_level(app, parent, node, out);
        return;
    }
    for j in (0..n_old).rev() {
        if kept[j as usize] < 0 {
            explorer_row_remove_at(parent, j);
        }
    }
    let mut pos: c_uint = 0;
    for i in 0..n_new {
        let mut row = explorer_row_child(parent, pos);
        let child_node = entry_child_node(node, i);
        if !row.is_null() && index.get(bytes((*row).name)) == Some(&i) {
            // Kept: its expanded level is merged too (when still expanded)
            if !child_node.is_null() && (*row).loaded != FALSE && explorer_tree_is_expanded((*app).tree, row) != FALSE {
                merge_level(app, row, child_node, out);
            } else if !child_node.is_null() {
                // Collapsed here but expanded in the scan (expand all): show
                // the level read and expand the row like a new one
                explorer_row_remove_children(row);
                apply_dir_node_to_rows(row, app, child_node);
                explorer_row_set_loaded(row, TRUE);
                out.new_dirs.push(row);
            }
        } else {
            row = insert_entry_row(parent, pos, app, node, i);
            if !child_node.is_null() {
                out.new_dirs.push(row);
            }
        }
        pos += 1;
    }
}

/// The rows shown list dirname (its top level is up to date or nearly)
unsafe fn rows_list_dir(app: *mut AppData, dirname: *const c_char) -> bool {
    let first = explorer_row_child(explorer_tree_get_root((*app).tree), 0);
    if first.is_null() || is(first, c"-") || *(*first).path == 0 || (*app).sidebar_view != SIDEBAR_VIEW_FILES {
        return false;
    }
    let parent = if row_is_self(first) { gffi::g_strdup((*first).path) } else { gffi::g_path_get_dirname((*first).path) };
    let dir = gffi::g_canonicalize_filename(dirname, null());
    let same_dir = same(parent, dir);
    gffi::g_free(dir.cast());
    gffi::g_free(parent.cast());
    same_dir
}

/// Merge a rescan of the directory shown into its rows, then expand the
/// folders it inserted that were expanded
unsafe fn merge_scan(app: *mut AppData, root_node: *const DirScanNode) {
    let mut out = MergeResult::default();
    merge_level(app, explorer_tree_get_root((*app).tree), root_node, &mut out);
    for &row in &out.new_dirs {
        if gffi::g_hash_table_contains((*app).expanded_paths, (*row).path.cast()) != FALSE {
            explorer_tree_set_expanded((*app).tree, row, TRUE);
            reexpand_paths_recursive(app, row);
        }
    }
    for &row in &out.rebuilt {
        reexpand_paths_recursive(app, row);
    }
}

// ---- Folders expanded and collapsed -------------------------------------

struct LevelRead {
    app: *mut AppData,
    row: Row,
    /// profile_start()
    start_us: i64,
}

/// Level of an expanded folder read: shown if the row still waits for it
/// (not collapsed, rescanned or dropped with the tree meanwhile)
unsafe extern "C" fn on_level_read(_source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let lr = Box::from_raw(data as *mut LevelRead);
    let app = lr.app;
    let row = lr.row;
    let node = dir_scan_read_finish(res);
    profile::done(lr.start_us, || {
        let n = if !node.is_null() && !(*node).entries.is_null() { n_entries(node) } else { 0 };
        [b"expand ", bytes((*row).path), format!(": {n} entries (scan, worker)").as_bytes()].concat()
    });
    let start = profile::profile_start();
    if !node.is_null()
        && (*row).loaded == FALSE
        && (*app).sidebar_view == SIDEBAR_VIEW_FILES
        && explorer_tree_contains((*app).tree, row) != FALSE
        && explorer_tree_is_expanded((*app).tree, row) != FALSE
    {
        explorer_row_remove_children(row);
        apply_dir_node_to_rows(row, app, node);
        explorer_row_set_loaded(row, TRUE);
        set_batch_expanding(true);
        reexpand_paths_recursive(app, row);
        set_batch_expanding(false);
        sync_directory_monitors(app);
        profile::done(start, || [b"expand ", bytes((*row).path), b" (rows)"].concat());
    }
    dir_scan_node_free(node);
    gobject::g_object_unref(row.cast());
}

/// Directory row expanded: record the path and, the first time, read its
/// contents on a worker thread (the "..." placeholder stays meanwhile)
unsafe fn on_dir_expanded(app: *mut AppData, row: Row) {
    if !(*app).expanded_paths.is_null() {
        gffi::g_hash_table_add((*app).expanded_paths, gffi::g_strdup((*row).path).cast());
        if !batch_expanding() {
            sync_directory_monitors(app);
        }
    }
    if (*row).loaded == FALSE && *(*row).path != 0 {
        let lr = Box::new(LevelRead { app, row: gobject::g_object_ref(row.cast()).cast(), start_us: profile::profile_start() });
        dir_scan_read_async((*row).path, (*app).show_hidden, (*app).sort_mode, (*app).expanded_paths.cast(),
                            Some(on_level_read), Box::into_raw(lr).cast());
    }
}

/// Directory row collapsed: forget it (and its subdirectories) and drop the
/// children so the next expansion reads the directory again
unsafe fn on_dir_collapsed(app: *mut AppData, row: Row) {
    if !(*app).expanded_paths.is_null() {
        let path = bytes((*row).path);
        let mut iter: gffi::GHashTableIter = std::mem::zeroed();
        let mut key: gffi::gpointer = null_mut();
        gffi::g_hash_table_iter_init(&mut iter, (*app).expanded_paths);
        while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            let p = bytes(key as *const c_char);
            if p == path || (p.starts_with(path) && p.get(path.len()) == Some(&b'/')) {
                gffi::g_hash_table_iter_remove(&mut iter);
            }
        }
        sync_directory_monitors(app);
    }
    explorer_row_remove_children(row);
    append_placeholder(row, c"".as_ptr(), c"...".as_ptr(), c"".as_ptr());
    explorer_row_set_loaded(row, FALSE);
}

/// A row was expanded or collapsed (explorer_tree "row-toggled"): lazy
/// loading of directories, folder icons
///
/// # Safety
/// `row` a row of the tree, `user_data` the application.
#[no_mangle]
pub unsafe extern "C" fn on_tree_row_toggled(_tree: *mut c_void, row: Row, expanded: Gboolean, user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    if bookmarks_handle_row_toggled(app, row, expanded) != FALSE
        || notes_handle_row_toggled(app, row, expanded) != FALSE
        || remote_handle_row_toggled(app, row, expanded) != FALSE
        || archive_tree_handle_row_toggled(app, row, expanded) != FALSE
    {
        return;
    }
    if !is(row, c"dir") {
        return;
    }
    if expanded != FALSE {
        on_dir_expanded(app, row);
    } else {
        on_dir_collapsed(app, row);
    }
    if (*app).switching_ws == FALSE && (*app).dir_scan_pending == FALSE && !batch_expanding() {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    }
}

// ---- Directory scans ----------------------------------------------------

struct DirScanTaskData {
    app: *mut AppData,
    dirname: *mut c_char,
    show_hidden: Gboolean,
    sort_mode: c_int,
    expanded_snapshot: *mut gffi::GHashTable,
    select_path: *mut c_char,
    select_name: *mut c_char,
    root_node: *mut DirScanNode,
    /// workspace switch or reveal: preview the restored selection
    refresh_preview: bool,
    /// check of rows already shown: keep their selection and preview
    keep_view: bool,
    /// also expand every folder (up to EXPAND_ALL_MAX_ROWS rows)
    expand_all: bool,
}

unsafe extern "C" fn dir_scan_task_data_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let td = Box::from_raw(data as *mut DirScanTaskData);
    gffi::g_free(td.dirname.cast());
    if !td.expanded_snapshot.is_null() {
        gffi::g_hash_table_destroy(td.expanded_snapshot);
    }
    gffi::g_free(td.select_path.cast());
    gffi::g_free(td.select_name.cast());
    dir_scan_node_free(td.root_node);
}

unsafe fn clone_string_set(src: *mut gffi::GHashTable) -> *mut gffi::GHashTable {
    let copy: *mut gffi::GHashTable =
        crate::glib::g_hash_table_new_full(crate::glib::g_str_hash, crate::glib::g_str_equal, Some(crate::glib::g_free), None)
            .cast();
    if !src.is_null() {
        let mut iter: gffi::GHashTableIter = std::mem::zeroed();
        let mut key: gffi::gpointer = null_mut();
        gffi::g_hash_table_iter_init(&mut iter, src);
        while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            gffi::g_hash_table_add(copy, gffi::g_strdup(key as *const c_char).cast());
        }
    }
    copy
}

unsafe extern "C" fn dir_scan_thread_func(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                          cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut DirScanTaskData);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    if td.expand_all {
        dir_scan_collect_expand_all(td.dirname, td.show_hidden, EXPAND_ALL_MAX_ROWS, td.expanded_snapshot.cast(),
                                    cancellable.cast());
    }
    td.root_node = dir_scan_read(td.dirname, td.show_hidden, td.sort_mode, td.expanded_snapshot.cast(), cancellable.cast());
    add_self_entry(td.root_node, td.show_hidden);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

/// The rows under parent already show node: same entries in the same order,
/// same expanded folders (any doubt counts as a difference)
unsafe fn rows_match_node(app: *mut AppData, parent: Row, node: *const DirScanNode) -> bool {
    if (*parent).is_root != FALSE && (*app).sidebar_view != SIDEBAR_VIEW_FILES {
        return false;
    }
    if node.is_null() || (*node).unreadable != FALSE || (*node).entries.is_null() {
        return false;
    }
    let n = n_entries(node);
    if n == 0 && (*parent).is_root == FALSE {
        let only = if explorer_row_n_children(parent) == 1 { explorer_row_child(parent, 0) } else { null_mut() };
        return !only.is_null() && is(only, c"-") && bytes((*only).name) == b"(empty)";
    }
    if explorer_row_n_children(parent) != n {
        return false;
    }
    for i in 0..n {
        let e = &*entry(node, i);
        let row = explorer_row_child(parent, i);
        if !is(row, if e.is_dir != FALSE { c"dir" } else { c"file" }) || !same((*row).name, e.name) {
            return false;
        }
        let full = entry_path(node, i);
        let same_path = same((*row).path, full);
        gffi::g_free(full.cast());
        if !same_path {
            return false;
        }
        if e.is_dir != FALSE && !row_is_self(row) {
            let child_node = entry_child_node(node, i);
            let expanded = !child_node.is_null();
            if ((*row).loaded != FALSE) != expanded || (explorer_tree_is_expanded((*app).tree, row) != FALSE) != expanded {
                return false;
            }
            if expanded && !rows_match_node(app, row, child_node) {
                return false;
            }
        }
    }
    true
}

/// Select the row asked for when the scan started (the preview handler is
/// blocked while a path is restored: a plain refresh keeps the preview as
/// it is)
unsafe fn restore_selection(app: *mut AppData, td: &DirScanTaskData) {
    if !td.select_path.is_null() {
        tree_nav_block_selection_handler(app);
        let found = select_by_path(app, td.select_path) != FALSE;
        tree_nav_unblock_selection_handler(app);
        if !found {
            select_first_row(app);
        }
    } else if td.select_name.is_null() || select_by_name(app, td.select_name) == FALSE {
        select_first_row(app);
    }
    // After a workspace switch the preview must show this workspace's
    // selection instead of the previous one
    if td.refresh_preview {
        gobject::g_signal_emit_by_name((*app).tree.cast(), c"selection-changed".as_ptr());
    }
}

unsafe extern "C" fn on_dir_scan_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let cancellable = gio::g_task_get_cancellable(task);
    let td = gio::g_task_get_task_data(task) as *mut DirScanTaskData;
    if td.is_null() || gio::g_cancellable_is_cancelled(cancellable) != FALSE || cancellable != (*(*td).app).dir_cancellable {
        return;
    }
    let td = &mut *td;
    let app = td.app;
    (*app).dir_scan_pending = FALSE;
    if td.root_node.is_null() {
        return;
    }
    if td.expand_all && !(*app).expanded_paths.is_null() {
        let mut iter: gffi::GHashTableIter = std::mem::zeroed();
        let mut key: gffi::gpointer = null_mut();
        gffi::g_hash_table_iter_init(&mut iter, td.expanded_snapshot);
        while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            gffi::g_hash_table_add((*app).expanded_paths, gffi::g_strdup(key as *const c_char).cast());
        }
    }

    if rows_match_node(app, explorer_tree_get_root((*app).tree), td.root_node) {
        // Nothing changed: the rows, their expansion and the scroll position stay
        if td.keep_view && !tree_nav_selected(app).is_null() {
            start_async_git_scan(app);
            return;
        }
        restore_selection(app, td);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        start_async_git_scan(app);
        return;
    }

    if td.keep_view {
        // The rows shown are rebuilt: keep the row selected now, not the
        // one selected when the scan started
        let sel = tree_nav_selected(app);
        if !sel.is_null() && *(*sel).path != 0 {
            gffi::g_free(td.select_path.cast());
            td.select_path = gffi::g_strdup((*sel).path);
        }
    }

    tree_nav_block_selection_handler(app);

    let mut saved_page = -1;
    if !(*app).notebook.is_null() && (*app).editor_dedicated == FALSE {
        saved_page = gtk::gtk_notebook_get_current_page((*app).notebook.cast());
    }

    // The same directory again (files changed): merged into the rows
    // shown, so the rows left as they were keep their state
    let merged = rows_list_dir(app, td.dirname);
    set_batch_expanding(true);
    if merged {
        merge_scan(app, td.root_node);
    } else {
        explorer_tree_clear((*app).tree);
        apply_dir_node_to_rows(explorer_tree_get_root((*app).tree), app, td.root_node);
        reexpand_paths_recursive(app, explorer_tree_get_root((*app).tree));
        bookmarks_reexpand(app);
        notes_reexpand(app);
    }
    set_batch_expanding(false);
    sync_directory_monitors(app);
    if td.expand_all && (*app).switching_ws == FALSE {
        app_emit(app, APP_EVENT_LAYOUT_CHANGED); // the workspace keeps the expansion
    }
    tree_nav_unblock_selection_handler(app);
    let sel = if merged { tree_nav_selected(app) } else { null_mut() };
    if sel.is_null() || td.refresh_preview || !same((*sel).path, td.select_path) {
        restore_selection(app, td);
    }

    if saved_page > 0 && !(*app).notebook.is_null() && (*app).editor_dedicated == FALSE {
        gtk::gtk_notebook_set_current_page((*app).notebook.cast(), saved_page);
    }

    app_emit(app, APP_EVENT_CHROME_CHANGED);
    git_tab_update(app, (*app).base_dir);
    // Rows got the badges known so far (kept from the previous scan: they
    // are keyed by full path, so another repository's never match); git
    // runs now
    start_async_git_scan(app);
}

/// Read dirname off the UI thread, then show it (select_path or
/// select_name selected)
pub(crate) unsafe fn start_async_dir_scan(app: *mut AppData, dirname: *const c_char, select_path: *const c_char,
                                          select_name: *const c_char, keep_view: bool, preview: bool, expand_all: bool) {
    if !(*app).dir_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).dir_cancellable);
        gobject::g_object_unref((*app).dir_cancellable.cast());
        (*app).dir_cancellable = null_mut();
    }
    (*app).dir_cancellable = gio::g_cancellable_new();
    if !keep_view {
        (*app).dir_scan_pending = TRUE; // the rows shown are not this listing's yet
    }
    cancel_git_status_scan(app);

    let td = Box::new(DirScanTaskData {
        app,
        dirname: gffi::g_canonicalize_filename(dirname, null()),
        show_hidden: (*app).show_hidden,
        sort_mode: (*app).sort_mode,
        expanded_snapshot: clone_string_set((*app).expanded_paths),
        select_path: if select_path.is_null() { null_mut() } else { gffi::g_canonicalize_filename(select_path, null()) },
        select_name: gffi::g_strdup(select_name),
        root_node: null_mut(),
        refresh_preview: preview || ((*app).switching_ws != FALSE && !keep_view),
        keep_view,
        expand_all,
    });
    let task = gio::g_task_new(null_mut(), (*app).dir_cancellable, Some(on_dir_scan_ready), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(dir_scan_task_data_free));
    gio::g_task_run_in_thread(task, Some(dir_scan_thread_func));
    gobject::g_object_unref(task.cast());
}
