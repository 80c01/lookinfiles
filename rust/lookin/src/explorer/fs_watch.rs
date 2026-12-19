//! Filesystem watching (explorer/fs_watch.rs): GFileMonitors on expanded
//! directories, the previewed file and the .git directory, with a debounced
//! refresh (schedule_refresh()). Reports changes through app_events only;
//! knows neither the tree nor the viewer. A remote machine's folders and
//! file have their date polled over SFTP (vfs_watch).
//!
//! Written with gio-rs; its state is reached through app->fs_watch (step 6).

use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_STALE};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_is_remote;
use crate::core::vfs_watch::{vfs_watch_new, VfsWatch};
use crate::git::git_tab::{git_tab_reload, git_tab_update};
use crate::git::git_utils::{find_git_root, git_resolve_dir};
use crate::glib::{path_bytes, path_from_bytes, FALSE, TRUE};
use crate::preview::preview_state::preview_state_path;
use gtk4::gio::prelude::*;
use gtk4::{gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_char;
use std::ptr::null_mut;

/// Private to this file (AppData.fs_watch)
#[derive(Default)]
struct FsWatch {
    /// watched directories: full_path -> its monitor
    dir_monitors: HashMap<Vec<u8>, gio::FileMonitor>,
    /// a remote machine's ones: full_path -> its watch (polled)
    remote_dirs: HashMap<Vec<u8>, VfsWatch>,
    /// file shown in the preview
    file_monitor: Option<gio::FileMonitor>,
    /// the same for a remote file
    remote_file: Option<VfsWatch>,
    /// .git directory of base_dir
    git_monitor: Option<gio::FileMonitor>,
    /// .git/refs, refs/heads, refs/tags, refs/remotes/<name>
    git_ref_monitors: Vec<gio::FileMonitor>,
    /// a refs folder appeared: re-arm git_ref_monitors
    git_refs_stale: bool,
    /// the .git directory git_monitor watches
    git_monitored_path: Option<Vec<u8>>,
    /// pending directory event
    dir_dirty: bool,
    /// pending git status update
    git_dirty: bool,
    /// debounce timeout, None = idle
    refresh_source: Option<glib::SourceId>,
}

fn watch_get<'a>(app: *mut AppData) -> &'a RefCell<FsWatch> {
    // SAFETY: the application's data (step 6): app->fs_watch is NULL or the
    // RefCell<FsWatch> made here, freed by fs_watch_free()
    unsafe {
        if (*app).fs_watch.is_null() {
            (*app).fs_watch = Box::into_raw(Box::new(RefCell::new(FsWatch::default()))).cast();
        }
        &*((*app).fs_watch as *const RefCell<FsWatch>)
    }
}

fn emit(app: *mut AppData, event: i32) {
    // SAFETY: the application's data (step 6)
    unsafe { app_emit(app, event) };
}

fn set_file_dirty(app: *mut AppData) {
    // SAFETY: the application's data (step 6)
    unsafe { (*app).file_dirty = TRUE };
}

fn cancel_monitor(monitor: Option<gio::FileMonitor>) {
    if let Some(m) = monitor {
        m.cancel();
    }
}

/// The path of the file shown in the preview
fn preview_path(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application's data (step 6); a C string or NULL
    unsafe { crate::glib::cstr(preview_state_path(app)).map(<[u8]>::to_vec) }
}

/// Whether an editor tab has path open (paused: only one whose Update
/// Preview is unchecked)
fn editor_has(app: *mut AppData, path: &[u8], paused: bool) -> bool {
    // SAFETY: the application's data (step 6): its editors, a GList of
    // EditorTab
    unsafe {
        let mut l = (*app).editors;
        while !l.is_null() {
            let tab = (*l).data as *const EditorTab;
            if !tab.is_null() && (!paused || (*tab).preview_paused != FALSE)
                && crate::glib::cstr((*tab).path) == Some(path)
            {
                return true;
            }
            l = (*l).next;
        }
    }
    false
}

fn deferred_refresh(app: *mut AppData) {
    let (stale, dir_changed, git_changed) = {
        let mut w = watch_get(app).borrow_mut();
        w.refresh_source = None; // it ends with this call
        let stale = std::mem::take(&mut w.git_refs_stale);
        (stale, std::mem::take(&mut w.dir_dirty), std::mem::take(&mut w.git_dirty))
    };
    if stale {
        arm_git_ref_monitors(app);
    }
    if dir_changed {
        emit(app, APP_EVENT_FILES_CHANGED); // rescans git badges too
    } else if git_changed {
        emit(app, APP_EVENT_GIT_STATUS_CHANGED);
    }
    // SAFETY: the application's data (step 6)
    unsafe {
        if git_changed {
            git_tab_reload(app); // .git changed: commits may have been added
        } else if dir_changed {
            git_tab_update(app, (*app).base_dir);
        }
    }
    // SAFETY: the application's data (step 6)
    let file_dirty = unsafe { std::mem::replace(&mut (*app).file_dirty, FALSE) != FALSE };
    if file_dirty {
        let Some(shown) = preview_path(app) else { return };
        // Do not overwrite preview if the viewed file is an open buffer being
        // edited, nor when its editor tab keeps it (tab menu: Update Preview
        // unchecked)
        let mut keep_preview = editor_has(app, &shown, true);
        if !keep_preview && shown.starts_with(&path_bytes(&glib::user_config_dir())) {
            keep_preview = editor_has(app, &shown, false);
        }
        if !keep_preview {
            emit(app, APP_EVENT_PREVIEW_STALE);
        }
    }
}

/// Run the debounced refresh of pending dir/file/git changes
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn schedule_refresh(app: *mut AppData) {
    refresh_soon(app);
}

fn refresh_soon(app: *mut AppData) {
    let mut w = watch_get(app).borrow_mut();
    if w.refresh_source.is_none() {
        w.refresh_source = Some(glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
            deferred_refresh(app)
        }));
    }
}

fn file_path(file: &gio::File) -> Option<Vec<u8>> {
    file.path().map(|p| path_bytes(&p).into_owned())
}

fn file_name(file: &gio::File) -> Option<Vec<u8>> {
    file.basename().map(|p| path_bytes(&p).into_owned())
}

fn in_git(path: &[u8]) -> bool {
    path.windows(6).any(|w| w == b"/.git/") || path.ends_with(b"/.git")
}

fn on_dir_changed(app: *mut AppData, file: &gio::File, event: gio::FileMonitorEvent) {
    use gio::FileMonitorEvent as E;
    // Ignore events for .git directory, git internals, and temporary lock/swap files
    if let Some(name) = file_name(file) {
        if name == b".git" || name.ends_with(b".lock") || name.ends_with(b".tmp") || name.ends_with(b"~") {
            return;
        }
    }
    let path = file_path(file);
    if path.as_deref().is_some_and(in_git) {
        return;
    }
    match event {
        E::Created | E::Deleted | E::Moved | E::Renamed | E::MovedIn | E::MovedOut => {
            watch_get(app).borrow_mut().dir_dirty = true;
            refresh_soon(app);
        }
        E::Changed | E::ChangesDoneHint | E::AttributeChanged => {
            watch_get(app).borrow_mut().git_dirty = true;
            if path.is_some() && path == preview_path(app) {
                set_file_dirty(app);
            }
            refresh_soon(app);
        }
        _ => {}
    }
}

fn on_file_changed(app: *mut AppData, file: &gio::File, event: gio::FileMonitorEvent) {
    use gio::FileMonitorEvent as E;
    if file_path(file).is_some_and(|p| in_git(&p)) {
        return;
    }
    if matches!(event, E::Changed | E::ChangesDoneHint | E::Deleted) {
        set_file_dirty(app);
        watch_get(app).borrow_mut().git_dirty = true;
        refresh_soon(app);
    }
}

fn on_git_dir_changed(app: *mut AppData, file: &gio::File, event: gio::FileMonitorEvent) {
    use gio::FileMonitorEvent as E;
    // Ignore temporary lock files created and destroyed during git commands
    if file_name(file).is_some_and(|n| n.ends_with(b".lock")) {
        return;
    }
    // A new remote (first push or fetch) or refs folder: watch it too
    if event == E::Created || event == E::MovedIn {
        if let Some(path) = file_path(file) {
            if path.windows(5).any(|w| w == b"/refs") && path_from_bytes(&path).is_dir() {
                watch_get(app).borrow_mut().git_refs_stale = true;
            }
        }
    }
    watch_get(app).borrow_mut().git_dirty = true;
    refresh_soon(app);
}

type Handler = fn(*mut AppData, &gio::File, gio::FileMonitorEvent);

fn connect_changed(mon: &gio::FileMonitor, handler: Handler, app: *mut AppData) {
    mon.connect_changed(move |_, file, _, event| handler(app, file, event));
}

fn monitor_dir(path: &[u8]) -> Option<gio::FileMonitor> {
    gio::File::for_path(path_from_bytes(path)).monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE).ok()
}

fn watch_git_subdir(app: *mut AppData, git_dir: &[u8], sub: &[u8]) -> Option<gio::FileMonitor> {
    let path = crate::glib::build_filename(git_dir, sub);
    if !path_from_bytes(&path).is_dir() {
        return None;
    }
    let mon = monitor_dir(&path)?;
    connect_changed(&mon, on_git_dir_changed, app);
    Some(mon)
}

fn clear_ref_monitors(w: &mut FsWatch) {
    for m in w.git_ref_monitors.drain(..) {
        m.cancel();
    }
}

/// A push only rewrites refs/remotes/<remote>/<branch>, a fetch too: watch every
/// remote's folder, not only the local branches and tags.
fn arm_git_ref_monitors(app: *mut AppData) {
    let git_dir = {
        let mut w = watch_get(app).borrow_mut();
        clear_ref_monitors(&mut w);
        w.git_monitored_path.clone()
    };
    let Some(git_dir) = git_dir else { return };
    let mut subs: Vec<Vec<u8>> = [&b"refs"[..], b"refs/heads", b"refs/tags", b"refs/remotes"]
        .iter().map(|s| s.to_vec()).collect();
    let remotes = crate::glib::build_filename(&crate::glib::build_filename(&git_dir, b"refs"), b"remotes");
    if let Ok(dir) = std::fs::read_dir(path_from_bytes(&remotes)) {
        for entry in dir.flatten() {
            let name = entry.file_name();
            let sub = crate::glib::build_filename(b"refs", b"remotes");
            subs.push(crate::glib::build_filename(&sub, &path_bytes(std::path::Path::new(&name))));
        }
    }
    let monitors: Vec<gio::FileMonitor> = subs.iter().filter_map(|sub| watch_git_subdir(app, &git_dir, sub)).collect();
    watch_get(app).borrow_mut().git_ref_monitors = monitors;
}

fn stop_git_monitor(w: &mut FsWatch) {
    cancel_monitor(w.git_monitor.take());
    clear_ref_monitors(w);
    w.git_refs_stale = false;
    w.git_monitored_path = None;
}

fn sync_git_monitor(app: *mut AppData) {
    // SAFETY: the application's data (step 6): base_dir NULL or a C string
    let base = unsafe { crate::glib::cstr((*app).base_dir).map(<[u8]>::to_vec) };
    let git_dir = base.and_then(|b| find_git_root(&b)).and_then(|root| git_resolve_dir(&root));
    let cell = watch_get(app);
    let Some(git_dir) = git_dir else {
        stop_git_monitor(&mut cell.borrow_mut());
        return;
    };
    {
        let mut w = cell.borrow_mut();
        if w.git_monitor.is_some() && w.git_monitored_path.as_deref() == Some(git_dir.as_slice()) {
            return;
        }
        stop_git_monitor(&mut w);
        let mon = monitor_dir(&git_dir);
        if let Some(mon) = &mon {
            connect_changed(mon, on_git_dir_changed, app);
        }
        w.git_monitor = mon;
        w.git_monitored_path = Some(git_dir);
    }
    arm_git_ref_monitors(app);
}

fn add_single_dir_monitor(app: *mut AppData, path: &[u8]) {
    if path.is_empty() {
        return;
    }
    let cell = watch_get(app);
    {
        let w = cell.borrow();
        if w.dir_monitors.contains_key(path) || w.remote_dirs.contains_key(path) {
            return;
        }
    }
    if vfs_is_remote(path) {
        // no monitor sees a remote change: its date is polled
        // A remote folder's date changed: an entry came, went or was renamed
        let watch = vfs_watch_new(path, Box::new(move || {
            watch_get(app).borrow_mut().dir_dirty = true;
            refresh_soon(app);
        }));
        cell.borrow_mut().remote_dirs.insert(path.to_vec(), watch);
        return;
    }
    if !path_from_bytes(path).is_dir() {
        return;
    }
    if let Some(mon) = monitor_dir(path) {
        connect_changed(&mon, on_dir_changed, app);
        cell.borrow_mut().dir_monitors.insert(path.to_vec(), mon);
    }
}

/// Stop every monitor and the pending refresh (at exit)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn fs_watch_free(app: *mut AppData) {
    if app.is_null() || (*app).fs_watch.is_null() {
        return;
    }
    let cell = Box::from_raw((*app).fs_watch as *mut RefCell<FsWatch>);
    (*app).fs_watch = null_mut();
    let mut w = cell.into_inner();
    if let Some(id) = w.refresh_source.take() {
        id.remove();
    }
    stop_git_monitor(&mut w);
    cancel_monitor(w.file_monitor.take());
    w.remote_file = None;
    w.remote_dirs.clear();
    for (_, m) in w.dir_monitors.drain() {
        m.cancel();
    }
}

/// Rescan the git status soon, as if .git had changed (window focused again)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn fs_watch_git_changed(app: *mut AppData) {
    watch_get(app).borrow_mut().git_dirty = true;
    refresh_soon(app);
}

/// Drop a pending directory event (the explorer reloads the listing anyway)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn fs_watch_forget_dir_changes(app: *mut AppData) {
    watch_get(app).borrow_mut().dir_dirty = false;
}

fn is_dir_or_remote(p: &[u8]) -> bool {
    vfs_is_remote(p) || path_from_bytes(p).is_dir()
}

/// The expanded directories (app->expanded_paths) still there; the others
/// are pruned from it
fn expanded_dirs(app: *mut AppData) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    // SAFETY: the application's data (step 6): expanded_paths NULL or a
    // GHashTable of C strings, changed only by this iteration
    unsafe {
        let table = (*app).expanded_paths;
        if table.is_null() {
            return out;
        }
        let mut iter: glib::ffi::GHashTableIter = std::mem::zeroed();
        glib::ffi::g_hash_table_iter_init(&mut iter, table.cast());
        let mut key: glib::ffi::gpointer = null_mut();
        while glib::ffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            let p = crate::glib::cstr(key as *const c_char).unwrap_or_default();
            if is_dir_or_remote(p) {
                out.push(p.to_vec());
            } else {
                // Prune non-existent directory path from expanded_paths
                glib::ffi::g_hash_table_iter_remove(&mut iter);
            }
        }
    }
    out
}

/// Watch base_dir and every expanded directory (app->expanded_paths)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn sync_directory_monitors(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    // Collect all paths that should currently be monitored:
    // base_dir and all existing expanded subdirectories
    let mut needed: Vec<Vec<u8>> = Vec::new();
    // A remote folder is taken as there: no wait per folder (its watch tells)
    if let Some(base) = crate::glib::cstr((*app).base_dir).filter(|b| is_dir_or_remote(b)) {
        needed.push(base.to_vec());
    }
    for p in expanded_dirs(app) {
        if !needed.contains(&p) {
            needed.push(p);
        }
    }

    // Remove monitors that are no longer needed
    let (gone, _remote_gone) = {
        let mut w = watch_get(app).borrow_mut();
        let mut gone = Vec::new();
        w.dir_monitors.retain(|path, m| {
            let keep = needed.contains(path);
            if !keep {
                gone.push(m.clone());
            }
            keep
        });
        let mut remote_gone = Vec::new();
        let paths: Vec<Vec<u8>> = w.remote_dirs.keys().filter(|p| !needed.contains(p)).cloned().collect();
        for p in paths {
            remote_gone.extend(w.remote_dirs.remove(&p));
        }
        (gone, remote_gone)
    };
    for m in gone {
        m.cancel();
    }

    // Add monitors for any needed paths not yet monitored
    for p in &needed {
        add_single_dir_monitor(app, p);
    }
    sync_git_monitor(app);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn monitor_directory(app: *mut AppData) {
    sync_directory_monitors(app);
}

/// Watch the file shown in the preview (NULL stops watching)
///
/// # Safety
/// `app` the application, `path` NULL or a C string.
pub unsafe extern "C" fn monitor_file(app: *mut AppData, path: *const c_char) {
    let path = crate::glib::cstr(path);
    let (old, old_remote) = {
        let mut w = watch_get(app).borrow_mut();
        (w.file_monitor.take(), w.remote_file.take())
    };
    cancel_monitor(old);
    drop(old_remote);
    let Some(path) = path else { return };
    if vfs_is_remote(path) {
        let watch = vfs_watch_new(path, Box::new(move || {
            set_file_dirty(app);
            refresh_soon(app);
        }));
        watch_get(app).borrow_mut().remote_file = Some(watch);
    } else if let Ok(mon) = gio::File::for_path(path_from_bytes(path)).monitor(gio::FileMonitorFlags::NONE,
                                                                                gio::Cancellable::NONE) {
        connect_changed(&mon, on_file_changed, app);
        watch_get(app).borrow_mut().file_monitor = Some(mon);
    }
}
