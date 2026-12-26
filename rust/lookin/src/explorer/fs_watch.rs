//! Filesystem watching (explorer/fs_watch.rs): GFileMonitors on expanded
//! directories, the previewed file and the .git directory, with a debounced
//! refresh (schedule_refresh()). Reports changes through app_events only;
//! knows neither the tree nor the viewer. A remote machine's folders and
//! file have their date polled over SFTP (vfs_watch).
//!
//! Written with gio-rs; its state is in the application's Ext.

use crate::core::app_events::AppEvent;
use crate::core::app_types::ExpandedPaths;
use crate::core::app_types::Tab;
use crate::core::app_types::{App, Explorer};
use crate::core::vfs::vfs_is_remote;
use crate::core::vfs_watch::{vfs_watch_new, VfsWatch};
use crate::git::git_tab::{git_tab_reload, git_tab_update};
use crate::git::git_utils::{find_git_root, git_resolve_dir};
use crate::glib::{path_bytes, path_from_bytes};
use crate::preview::preview_state;
use gtk4::gio::prelude::*;
use gtk4::{gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Private to this file (in the application's Ext)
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

impl Explorer {
    /// The watch state of the application (in its Ext), made on first use
    fn fs_watch(&self) -> Rc<RefCell<FsWatch>> {
        self.ext.get_or_init::<RefCell<FsWatch>>()
    }
}

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
}

fn set_file_dirty(app: App) {
    app.preview.file_dirty.set(true);
}

fn cancel_monitor(monitor: Option<gio::FileMonitor>) {
    if let Some(m) = monitor {
        m.cancel();
    }
}

/// The path of the file shown in the preview
fn preview_path(app: App) -> Option<Vec<u8>> {
    preview_state::path(app)
}

/// Whether an editor tab has path open (paused: only one whose Update
/// Preview is unchecked)
fn editor_has(editors: &RefCell<Vec<Tab>>, path: &[u8], paused: bool) -> bool {
    editors.borrow().iter().any(|tab| (!paused || tab.preview_paused.get()) && tab.path.get().as_deref() == Some(path))
}

fn deferred_refresh(app: App) {
    let (stale, dir_changed, git_changed) = {
        let cell = app.explorer.fs_watch();
        let mut w = cell.borrow_mut();
        w.refresh_source = None; // it ends with this call
        let stale = std::mem::take(&mut w.git_refs_stale);
        (stale, std::mem::take(&mut w.dir_dirty), std::mem::take(&mut w.git_dirty))
    };
    if stale {
        arm_git_ref_monitors(app);
    }
    if dir_changed {
        emit(app, AppEvent::FilesChanged); // rescans git badges too
    } else if git_changed {
        emit(app, AppEvent::GitStatusChanged);
    }
    if git_changed {
        git_tab_reload(app); // .git changed: commits may have been added
    } else if dir_changed {
        git_tab_update(app, app.explorer.base_dir.get().as_deref());
    }
    let file_dirty = app.preview.file_dirty.replace(false);
    if file_dirty {
        let Some(shown) = preview_path(app) else { return };
        // Do not overwrite preview if the viewed file is an open buffer being
        // edited, nor when its editor tab keeps it (tab menu: Update Preview
        // unchecked)
        let mut keep_preview = editor_has(&app.editors.tabs, &shown, true);
        if !keep_preview && shown.starts_with(&path_bytes(&glib::user_config_dir())) {
            keep_preview = editor_has(&app.editors.tabs, &shown, false);
        }
        if !keep_preview {
            emit(app, AppEvent::PreviewStale);
        }
    }
}

/// Run the debounced refresh of pending dir/file/git changes
pub fn schedule_refresh(app: App) {
    refresh_soon(app);
}

fn refresh_soon(app: App) {
    let cell = app.explorer.fs_watch();
    let mut w = cell.borrow_mut();
    if w.refresh_source.is_none() {
        w.refresh_source =
            Some(glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || deferred_refresh(app)));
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

fn on_dir_changed(app: App, file: &gio::File, event: gio::FileMonitorEvent) {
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
            app.explorer.fs_watch().borrow_mut().dir_dirty = true;
            refresh_soon(app);
        }
        E::Changed | E::ChangesDoneHint | E::AttributeChanged => {
            app.explorer.fs_watch().borrow_mut().git_dirty = true;
            if path.is_some() && path == preview_path(app) {
                set_file_dirty(app);
            }
            refresh_soon(app);
        }
        _ => {}
    }
}

fn on_file_changed(app: App, file: &gio::File, event: gio::FileMonitorEvent) {
    use gio::FileMonitorEvent as E;
    if file_path(file).is_some_and(|p| in_git(&p)) {
        return;
    }
    if matches!(event, E::Changed | E::ChangesDoneHint | E::Deleted) {
        set_file_dirty(app);
        app.explorer.fs_watch().borrow_mut().git_dirty = true;
        refresh_soon(app);
    }
}

fn on_git_dir_changed(app: App, file: &gio::File, event: gio::FileMonitorEvent) {
    use gio::FileMonitorEvent as E;
    // Ignore temporary lock files created and destroyed during git commands
    if file_name(file).is_some_and(|n| n.ends_with(b".lock")) {
        return;
    }
    // A new remote (first push or fetch) or refs folder: watch it too
    if event == E::Created || event == E::MovedIn {
        if let Some(path) = file_path(file) {
            if path.windows(5).any(|w| w == b"/refs") && path_from_bytes(&path).is_dir() {
                app.explorer.fs_watch().borrow_mut().git_refs_stale = true;
            }
        }
    }
    app.explorer.fs_watch().borrow_mut().git_dirty = true;
    refresh_soon(app);
}

type Handler = fn(App, &gio::File, gio::FileMonitorEvent);

fn connect_changed(mon: &gio::FileMonitor, handler: Handler, app: App) {
    mon.connect_changed(move |_, file, _, event| handler(app, file, event));
}

fn monitor_dir(path: &[u8]) -> Option<gio::FileMonitor> {
    gio::File::for_path(path_from_bytes(path))
        .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .ok()
}

fn watch_git_subdir(app: App, git_dir: &[u8], sub: &[u8]) -> Option<gio::FileMonitor> {
    let path = crate::glib::build_filename(git_dir, sub);
    if !path_from_bytes(&path).is_dir() {
        return None;
    }
    let mon = monitor_dir(&path)?;
    connect_changed(&mon, on_git_dir_changed, app);
    Some(mon)
}

impl FsWatch {
    fn clear_ref_monitors(&mut self) {
        for m in self.git_ref_monitors.drain(..) {
            m.cancel();
        }
    }
}

/// A push only rewrites refs/remotes/<remote>/<branch>, a fetch too: watch every
/// remote's folder, not only the local branches and tags.
fn arm_git_ref_monitors(app: App) {
    let git_dir = {
        let cell = app.explorer.fs_watch();
        let mut w = cell.borrow_mut();
        w.clear_ref_monitors();
        w.git_monitored_path.clone()
    };
    let Some(git_dir) = git_dir else { return };
    let mut subs: Vec<Vec<u8>> =
        [&b"refs"[..], b"refs/heads", b"refs/tags", b"refs/remotes"].iter().map(|s| s.to_vec()).collect();
    let remotes = crate::glib::build_filename(&crate::glib::build_filename(&git_dir, b"refs"), b"remotes");
    if let Ok(dir) = std::fs::read_dir(path_from_bytes(&remotes)) {
        for entry in dir.flatten() {
            let name = entry.file_name();
            let sub = crate::glib::build_filename(b"refs", b"remotes");
            subs.push(crate::glib::build_filename(&sub, &path_bytes(std::path::Path::new(&name))));
        }
    }
    let monitors: Vec<gio::FileMonitor> = subs.iter().filter_map(|sub| watch_git_subdir(app, &git_dir, sub)).collect();
    app.explorer.fs_watch().borrow_mut().git_ref_monitors = monitors;
}

impl FsWatch {
    fn stop_git_monitor(&mut self) {
        cancel_monitor(self.git_monitor.take());
        self.clear_ref_monitors();
        self.git_refs_stale = false;
        self.git_monitored_path = None;
    }
}

fn sync_git_monitor(app: App) {
    let base = app.explorer.base_dir.get();
    let git_dir = base.and_then(|b| find_git_root(&b)).and_then(|root| git_resolve_dir(&root));
    let cell = app.explorer.fs_watch();
    let Some(git_dir) = git_dir else {
        cell.borrow_mut().stop_git_monitor();
        return;
    };
    {
        let mut w = cell.borrow_mut();
        if w.git_monitor.is_some() && w.git_monitored_path.as_deref() == Some(git_dir.as_slice()) {
            return;
        }
        w.stop_git_monitor();
        let mon = monitor_dir(&git_dir);
        if let Some(mon) = &mon {
            connect_changed(mon, on_git_dir_changed, app);
        }
        w.git_monitor = mon;
        w.git_monitored_path = Some(git_dir);
    }
    arm_git_ref_monitors(app);
}

fn add_single_dir_monitor(app: App, path: &[u8]) {
    if path.is_empty() {
        return;
    }
    let cell = app.explorer.fs_watch();
    {
        let w = cell.borrow();
        if w.dir_monitors.contains_key(path) || w.remote_dirs.contains_key(path) {
            return;
        }
    }
    if vfs_is_remote(path) {
        // no monitor sees a remote change: its date is polled
        // A remote folder's date changed: an entry came, went or was renamed
        let watch = vfs_watch_new(
            path,
            Box::new(move || {
                app.explorer.fs_watch().borrow_mut().dir_dirty = true;
                refresh_soon(app);
            }),
        );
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

impl Explorer {
    /// The watch state is made (for the tests: gone after Explorer::fs_watch_free())
    pub fn fs_watch_has_state(&self) -> bool {
        self.ext.has::<RefCell<FsWatch>>()
    }

    /// Stop every monitor and the pending refresh (at exit)
    pub fn fs_watch_free(&self) {
        let Some(cell) = self.ext.take::<RefCell<FsWatch>>() else { return };
        let mut w = cell.take();
        if let Some(id) = w.refresh_source.take() {
            id.remove();
        }
        w.stop_git_monitor();
        cancel_monitor(w.file_monitor.take());
        w.remote_file = None;
        w.remote_dirs.clear();
        for (_, m) in w.dir_monitors.drain() {
            m.cancel();
        }
    }
}

/// Rescan the git status soon, as if .git had changed (window focused again)
pub fn fs_watch_git_changed(app: App) {
    app.explorer.fs_watch().borrow_mut().git_dirty = true;
    refresh_soon(app);
}

impl Explorer {
    /// Drop a pending directory event (the explorer reloads the listing anyway)
    pub fn fs_watch_forget_dir_changes(&self) {
        self.fs_watch().borrow_mut().dir_dirty = false;
    }
}

fn is_dir_or_remote(p: &[u8]) -> bool {
    vfs_is_remote(p) || path_from_bytes(p).is_dir()
}

/// The expanded directories (app.explorer.expanded_paths) still there; the others
/// are pruned from it
fn expanded_dirs(expanded_paths: &ExpandedPaths) -> Vec<Vec<u8>> {
    let set = expanded_paths.clone();
    // Prune non-existent directory paths from expanded_paths; the paths
    // are tested outside the borrow
    let all: Vec<Vec<u8>> = set.borrow().iter().cloned().collect();
    let (out, gone): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| is_dir_or_remote(p));
    if !gone.is_empty() {
        set.borrow_mut().retain(|p| !gone.contains(p));
    }
    out
}

/// Watch base_dir and every expanded directory (app.explorer.expanded_paths)
pub fn sync_directory_monitors(app: App) {
    // Collect all paths that should currently be monitored:
    // base_dir and all existing expanded subdirectories
    let mut needed: Vec<Vec<u8>> = Vec::new();
    // A remote folder is taken as there: no wait per folder (its watch tells)
    if let Some(base) = app.explorer.base_dir.get().as_deref().filter(|b| is_dir_or_remote(b)) {
        needed.push(base.to_vec());
    }
    for p in expanded_dirs(&app.explorer.expanded_paths) {
        if !needed.contains(&p) {
            needed.push(p);
        }
    }

    // Remove monitors that are no longer needed
    let (gone, _remote_gone) = {
        let cell = app.explorer.fs_watch();
        let mut w = cell.borrow_mut();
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

pub fn monitor_directory(app: App) {
    sync_directory_monitors(app);
}

/// Watch the file shown in the preview (None stops watching)
pub fn watch_file(app: App, path: Option<&[u8]>) {
    let (old, old_remote) = {
        let cell = app.explorer.fs_watch();
        let mut w = cell.borrow_mut();
        (w.file_monitor.take(), w.remote_file.take())
    };
    cancel_monitor(old);
    drop(old_remote);
    let Some(path) = path else { return };
    if vfs_is_remote(path) {
        let watch = vfs_watch_new(
            path,
            Box::new(move || {
                set_file_dirty(app);
                refresh_soon(app);
            }),
        );
        app.explorer.fs_watch().borrow_mut().remote_file = Some(watch);
    } else if let Ok(mon) =
        gio::File::for_path(path_from_bytes(path)).monitor(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        connect_changed(&mon, on_file_changed, app);
        app.explorer.fs_watch().borrow_mut().file_monitor = Some(mon);
    }
}
