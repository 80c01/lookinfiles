//! Filesystem watching (explorer/fs_watch.rs): GFileMonitors on expanded
//! directories, the previewed file and the .git directory, with a debounced
//! refresh (schedule_refresh()). Reports changes through app_events only;
//! knows neither the tree nor the viewer. A remote machine's folders and
//! file have their date polled over SFTP (vfs_watch).

use crate::preview::preview_state::preview_state_path;
use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_is_remote;
use crate::core::vfs_watch::{vfs_watch_new, VfsWatch};
use crate::git::git_tab::{git_tab_reload, git_tab_update};
use crate::git::git_utils::{find_git_root, git_resolve_dir};
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_STALE};


/// Private to this file (AppData.fs_watch)
struct FsWatch {
    dir_monitors: *mut gffi::GHashTable,     // watched directories: full_path -> GFileMonitor*
    remote_dirs: *mut gffi::GHashTable,      // a remote machine's ones: full_path -> VfsWatch* (polled)
    file_monitor: *mut gio::GFileMonitor,    // file shown in the preview
    remote_file: Option<VfsWatch>,              // the same for a remote file
    git_monitor: *mut gio::GFileMonitor,     // .git directory of base_dir
    git_ref_monitors: *mut gffi::GPtrArray,  // .git/refs, refs/heads, refs/tags, refs/remotes/<name>
    git_refs_stale: bool,                    // a refs folder appeared: re-arm git_ref_monitors
    git_monitored_path: *mut c_char,         // the .git directory git_monitor watches
    dir_dirty: bool,                         // pending directory event
    git_dirty: bool,                         // pending git status update
    refresh_source: c_uint,                  // debounce timeout id, 0 = idle
}

unsafe extern "C" fn object_unref(o: *mut c_void) {
    gobject::g_object_unref(o.cast());
}

unsafe extern "C" fn vfs_watch_free_notify(w: *mut c_void) {
    drop(Box::from_raw(w.cast::<VfsWatch>()));
}

unsafe fn watch_get<'a>(app: *mut AppData) -> &'a mut FsWatch {
    if (*app).fs_watch.is_null() {
        let w = Box::new(FsWatch {
            dir_monitors: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal),
                                                      Some(gffi::g_free), Some(object_unref)),
            remote_dirs: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal),
                                                     Some(gffi::g_free), Some(vfs_watch_free_notify)),
            file_monitor: null_mut(),
            remote_file: None,
            git_monitor: null_mut(),
            git_ref_monitors: null_mut(),
            git_refs_stale: false,
            git_monitored_path: null_mut(),
            dir_dirty: false,
            git_dirty: false,
            refresh_source: 0,
        });
        (*app).fs_watch = Box::into_raw(w).cast();
    }
    &mut *((*app).fs_watch as *mut FsWatch)
}

unsafe fn cancel_monitor(monitor: &mut *mut gio::GFileMonitor) {
    if !monitor.is_null() {
        gio::g_file_monitor_cancel(*monitor);
        gobject::g_object_unref((*monitor).cast());
        *monitor = null_mut();
    }
}

unsafe fn editors(app: *mut AppData) -> Vec<*mut EditorTab> {
    let mut out = Vec::new();
    let mut l = (*app).editors;
    while !l.is_null() {
        out.push((*l).data.cast());
        l = (*l).next;
    }
    out
}

unsafe extern "C" fn deferred_refresh(data: *mut c_void) -> Gboolean {
    let app = data as *mut AppData;
    let w = watch_get(app);
    w.refresh_source = 0;
    if w.git_refs_stale {
        w.git_refs_stale = false;
        arm_git_ref_monitors(app, w);
    }

    let dir_changed = w.dir_dirty;
    let git_changed = w.git_dirty;
    w.dir_dirty = false;
    w.git_dirty = false;
    if dir_changed {
        app_emit(app, APP_EVENT_FILES_CHANGED); // rescans git badges too
    } else if git_changed {
        app_emit(app, APP_EVENT_GIT_STATUS_CHANGED);
    }
    if git_changed {
        git_tab_reload(app); // .git changed: commits may have been added
    } else if dir_changed {
        git_tab_update(app, (*app).base_dir);
    }
    if (*app).file_dirty != FALSE {
        (*app).file_dirty = FALSE;
        // Do not overwrite preview if the viewed file is an open buffer being edited
        let mut keep_preview = false;
        // Nor when its editor tab keeps it (tab menu: Update Preview unchecked)
        for tab in editors(app) {
            if preview_state_path(app).is_null() {
                break;
            }
            if !tab.is_null() && (*tab).preview_paused != FALSE && gffi::g_strcmp0((*tab).path, preview_state_path(app)) == 0 {
                keep_preview = true;
                break;
            }
        }
        if !preview_state_path(app).is_null() && !keep_preview {
            let cfg = gffi::g_get_user_config_dir();
            if !cfg.is_null() && gffi::g_str_has_prefix(preview_state_path(app), cfg) != FALSE {
                for tab in editors(app) {
                    if !tab.is_null() && gffi::g_strcmp0((*tab).path, preview_state_path(app)) == 0 {
                        keep_preview = true;
                        break;
                    }
                }
            }
        }
        if !preview_state_path(app).is_null() && !keep_preview {
            app_emit(app, APP_EVENT_PREVIEW_STALE);
        }
    }
    gffi::G_SOURCE_REMOVE
}

/// Run the debounced refresh of pending dir/file/git changes
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn schedule_refresh(app: *mut AppData) {
    let w = watch_get(app);
    if w.refresh_source == 0 {
        w.refresh_source = gffi::g_timeout_add(150, Some(deferred_refresh), app.cast());
    }
}

unsafe fn file_path(file: *mut gio::GFile) -> Option<Vec<u8>> {
    crate::glib::take(gio::g_file_get_path(file))
}

fn in_git(path: &[u8]) -> bool {
    path.windows(6).any(|w| w == b"/.git/") || path.ends_with(b"/.git")
}

type ChangedHandler = unsafe extern "C" fn(*mut gio::GFileMonitor, *mut gio::GFile, *mut gio::GFile, c_int, *mut c_void);

unsafe fn connect_changed(mon: *mut gio::GFileMonitor, handler: ChangedHandler, app: *mut AppData) {
    gobject::g_signal_connect_data(mon.cast(), c"changed".as_ptr(),
                                   Some(std::mem::transmute::<ChangedHandler, unsafe extern "C" fn()>(handler)),
                                   app.cast(), None, 0);
}

unsafe extern "C" fn on_dir_changed(_monitor: *mut gio::GFileMonitor, file: *mut gio::GFile, _other: *mut gio::GFile,
                                    event_type: c_int, data: *mut c_void) {
    let app = data as *mut AppData;

    // Ignore events for .git directory, git internals, and temporary lock/swap files
    if !file.is_null() {
        if let Some(name) = crate::glib::take(gio::g_file_get_basename(file)) {
            if name == b".git" || name.ends_with(b".lock") || name.ends_with(b".tmp") || name.ends_with(b"~") {
                return;
            }
        }
        if file_path(file).is_some_and(|p| in_git(&p)) {
            return;
        }
    }

    match event_type {
        gio::G_FILE_MONITOR_EVENT_CREATED
        | gio::G_FILE_MONITOR_EVENT_DELETED
        | gio::G_FILE_MONITOR_EVENT_MOVED
        | gio::G_FILE_MONITOR_EVENT_RENAMED
        | gio::G_FILE_MONITOR_EVENT_MOVED_IN
        | gio::G_FILE_MONITOR_EVENT_MOVED_OUT => {
            watch_get(app).dir_dirty = true;
            schedule_refresh(app);
        }
        gio::G_FILE_MONITOR_EVENT_CHANGED
        | gio::G_FILE_MONITOR_EVENT_CHANGES_DONE_HINT
        | gio::G_FILE_MONITOR_EVENT_ATTRIBUTE_CHANGED => {
            watch_get(app).git_dirty = true;
            if !file.is_null() && !preview_state_path(app).is_null() {
                let p = gio::g_file_get_path(file);
                if !p.is_null() && gffi::g_strcmp0(p, preview_state_path(app)) == 0 {
                    (*app).file_dirty = TRUE;
                }
                gffi::g_free(p.cast());
            }
            schedule_refresh(app);
        }
        _ => {}
    }
}

unsafe extern "C" fn on_file_changed(_monitor: *mut gio::GFileMonitor, file: *mut gio::GFile, _other: *mut gio::GFile,
                                     event_type: c_int, data: *mut c_void) {
    let app = data as *mut AppData;
    if !file.is_null() && file_path(file).is_some_and(|p| in_git(&p)) {
        return;
    }
    match event_type {
        gio::G_FILE_MONITOR_EVENT_CHANGED
        | gio::G_FILE_MONITOR_EVENT_CHANGES_DONE_HINT
        | gio::G_FILE_MONITOR_EVENT_DELETED => {
            (*app).file_dirty = TRUE;
            watch_get(app).git_dirty = true;
            schedule_refresh(app);
        }
        _ => {}
    }
}

unsafe extern "C" fn on_git_dir_changed(_monitor: *mut gio::GFileMonitor, file: *mut gio::GFile,
                                        _other: *mut gio::GFile, event_type: c_int, data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }
    if !file.is_null() {
        // Ignore temporary lock files created and destroyed during git commands
        if crate::glib::take(gio::g_file_get_basename(file)).is_some_and(|n| n.ends_with(b".lock")) {
            return;
        }
        // A new remote (first push or fetch) or refs folder: watch it too
        if event_type == gio::G_FILE_MONITOR_EVENT_CREATED || event_type == gio::G_FILE_MONITOR_EVENT_MOVED_IN {
            let path = gio::g_file_get_path(file);
            if !path.is_null() && !libc::strstr(path, c"/refs".as_ptr()).is_null()
                && gffi::g_file_test(path, gffi::G_FILE_TEST_IS_DIR) != FALSE
            {
                watch_get(app).git_refs_stale = true;
            }
            gffi::g_free(path.cast());
        }
    }
    watch_get(app).git_dirty = true;
    schedule_refresh(app);
}

unsafe fn monitor_dir(path: *const c_char) -> *mut gio::GFileMonitor {
    let gf = gio::g_file_new_for_path(path);
    let mut err: *mut gffi::GError = null_mut();
    let mut mon = gio::g_file_monitor_directory(gf, gio::G_FILE_MONITOR_NONE, null_mut(), &mut err);
    if !err.is_null() {
        gffi::g_error_free(err);
        mon = null_mut();
    }
    gobject::g_object_unref(gf.cast());
    mon
}

unsafe fn watch_git_subdir(app: *mut AppData, git_dir: *const c_char, sub: *const c_char) -> *mut gio::GFileMonitor {
    let path = gffi::g_build_filename(git_dir, sub, null::<c_char>());
    let mut mon = null_mut();
    if gffi::g_file_test(path, gffi::G_FILE_TEST_IS_DIR) != FALSE {
        mon = monitor_dir(path);
        if !mon.is_null() {
            connect_changed(mon, on_git_dir_changed, app);
        }
    }
    gffi::g_free(path.cast());
    mon
}

unsafe extern "C" fn cancel_ref_monitor(data: *mut c_void) {
    gio::g_file_monitor_cancel(data.cast());
    gobject::g_object_unref(data.cast());
}

unsafe fn add_git_ref_monitor(app: *mut AppData, w: &mut FsWatch, git_dir: *const c_char, sub: *const c_char) {
    let mon = watch_git_subdir(app, git_dir, sub);
    if !mon.is_null() {
        gffi::g_ptr_array_add(w.git_ref_monitors, mon.cast());
    }
}

unsafe fn clear_ref_monitors(w: &mut FsWatch) {
    let a = std::mem::replace(&mut w.git_ref_monitors, null_mut());
    if !a.is_null() {
        gffi::g_ptr_array_unref(a);
    }
}

/// A push only rewrites refs/remotes/<remote>/<branch>, a fetch too: watch every
/// remote's folder, not only the local branches and tags.
unsafe fn arm_git_ref_monitors(app: *mut AppData, w: &mut FsWatch) {
    clear_ref_monitors(w);
    if w.git_monitored_path.is_null() {
        return;
    }
    w.git_ref_monitors = gffi::g_ptr_array_new_with_free_func(Some(cancel_ref_monitor));
    let git_dir = w.git_monitored_path;
    add_git_ref_monitor(app, w, git_dir, c"refs".as_ptr());
    add_git_ref_monitor(app, w, git_dir, c"refs/heads".as_ptr());
    add_git_ref_monitor(app, w, git_dir, c"refs/tags".as_ptr());
    add_git_ref_monitor(app, w, git_dir, c"refs/remotes".as_ptr());
    let remotes = gffi::g_build_filename(git_dir, c"refs".as_ptr(), c"remotes".as_ptr(), null::<c_char>());
    let dir = gffi::g_dir_open(remotes, 0, null_mut());
    if !dir.is_null() {
        loop {
            let name = gffi::g_dir_read_name(dir);
            if name.is_null() {
                break;
            }
            let sub = gffi::g_build_filename(c"refs".as_ptr(), c"remotes".as_ptr(), name, null::<c_char>());
            add_git_ref_monitor(app, w, git_dir, sub);
            gffi::g_free(sub.cast());
        }
        gffi::g_dir_close(dir);
    }
    gffi::g_free(remotes.cast());
}

unsafe fn stop_git_monitor(w: &mut FsWatch) {
    cancel_monitor(&mut w.git_monitor);
    clear_ref_monitors(w);
    w.git_refs_stale = false;
    gffi::g_free(w.git_monitored_path.cast());
    w.git_monitored_path = null_mut();
}

unsafe fn sync_git_monitor(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let w = watch_get(app);
    let git_root = if (*app).base_dir.is_null() { null_mut() } else { find_git_root(crate::glib::cstr((*app).base_dir).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r)) };
    let git_dir = if git_root.is_null() { null_mut() } else { git_resolve_dir(crate::glib::cstr(git_root).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r)) };
    gffi::g_free(git_root.cast());
    if git_dir.is_null() {
        stop_git_monitor(w);
        return;
    }
    if !w.git_monitor.is_null() && gffi::g_strcmp0(w.git_monitored_path, git_dir) == 0 {
        gffi::g_free(git_dir.cast());
        return;
    }
    stop_git_monitor(w);
    w.git_monitored_path = git_dir;
    w.git_monitor = monitor_dir(git_dir);
    if !w.git_monitor.is_null() {
        connect_changed(w.git_monitor, on_git_dir_changed, app);
    }
    arm_git_ref_monitors(app, w);
}


unsafe fn add_single_dir_monitor(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() || *path == 0 {
        return;
    }
    let w = watch_get(app);
    if gffi::g_hash_table_contains(w.dir_monitors, path.cast()) != FALSE
        || gffi::g_hash_table_contains(w.remote_dirs, path.cast()) != FALSE
    {
        return;
    }
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        // no monitor sees a remote change: its date is polled
        // A remote folder's date changed: an entry came, went or was renamed
        // SAFETY: the application outlives its watches
        let watch = vfs_watch_new(crate::glib::cstr(path).unwrap_or_default(), Box::new(move || unsafe {
            watch_get(app).dir_dirty = true;
            schedule_refresh(app);
        }));
        gffi::g_hash_table_insert(w.remote_dirs, gffi::g_strdup(path).cast(), Box::into_raw(Box::new(watch)).cast());
        return;
    }
    if gffi::g_file_test(path, gffi::G_FILE_TEST_IS_DIR) == FALSE {
        return;
    }
    let mon = monitor_dir(path);
    if !mon.is_null() {
        connect_changed(mon, on_dir_changed, app);
        gffi::g_hash_table_insert(w.dir_monitors, gffi::g_strdup(path).cast(), mon.cast());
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
    let w = &mut *((*app).fs_watch as *mut FsWatch);
    if w.refresh_source != 0 {
        gffi::g_source_remove(w.refresh_source);
        w.refresh_source = 0;
    }
    stop_git_monitor(w);
    cancel_monitor(&mut w.file_monitor);
    w.remote_file = None;
    gffi::g_hash_table_destroy(w.remote_dirs);
    for (_, value) in crate::glib::hash_table_pairs(w.dir_monitors.cast()) {
        if !value.is_null() {
            gio::g_file_monitor_cancel(value.cast());
        }
    }
    gffi::g_hash_table_destroy(w.dir_monitors);
    drop(Box::from_raw((*app).fs_watch as *mut FsWatch));
    (*app).fs_watch = null_mut();
}

/// Rescan the git status soon, as if .git had changed (window focused again)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn fs_watch_git_changed(app: *mut AppData) {
    watch_get(app).git_dirty = true;
    schedule_refresh(app);
}

/// Drop a pending directory event (the explorer reloads the listing anyway)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn fs_watch_forget_dir_changes(app: *mut AppData) {
    watch_get(app).dir_dirty = false;
}

unsafe fn is_dir_or_remote(p: *const c_char) -> bool {
    vfs_is_remote(crate::glib::cstr(p).unwrap_or_default()) || gffi::g_file_test(p, gffi::G_FILE_TEST_IS_DIR) != FALSE
}

/// Watch base_dir and every expanded directory (app->expanded_paths)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn sync_directory_monitors(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let w = watch_get(app);

    // Collect all paths that should currently be monitored:
    // base_dir and all existing expanded subdirectories
    let needed = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None);
    // A remote folder is taken as there: no wait per folder (its watch tells)
    if !(*app).base_dir.is_null() && is_dir_or_remote((*app).base_dir) {
        gffi::g_hash_table_add(needed, gffi::g_strdup((*app).base_dir).cast());
    }

    if !(*app).expanded_paths.is_null() {
        let mut iter: gffi::GHashTableIter = std::mem::zeroed();
        gffi::g_hash_table_iter_init(&mut iter, (*app).expanded_paths.cast());
        let mut key: *mut c_void = null_mut();
        while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            let p = key as *const c_char;
            if is_dir_or_remote(p) {
                gffi::g_hash_table_add(needed, gffi::g_strdup(p).cast());
            } else {
                // Prune non-existent directory path from expanded_paths
                gffi::g_hash_table_iter_remove(&mut iter);
            }
        }
    }

    // Remove monitors that are no longer needed
    let mut miter: gffi::GHashTableIter = std::mem::zeroed();
    let (mut mkey, mut mvalue): (*mut c_void, *mut c_void) = (null_mut(), null_mut());
    gffi::g_hash_table_iter_init(&mut miter, w.dir_monitors);
    while gffi::g_hash_table_iter_next(&mut miter, &mut mkey, &mut mvalue) != FALSE {
        if gffi::g_hash_table_contains(needed, mkey) == FALSE {
            if !mvalue.is_null() {
                gio::g_file_monitor_cancel(mvalue.cast());
            }
            gffi::g_hash_table_iter_remove(&mut miter);
        }
    }

    gffi::g_hash_table_iter_init(&mut miter, w.remote_dirs);
    while gffi::g_hash_table_iter_next(&mut miter, &mut mkey, null_mut()) != FALSE {
        if gffi::g_hash_table_contains(needed, mkey) == FALSE {
            gffi::g_hash_table_iter_remove(&mut miter);
        }
    }

    // Add monitors for any needed paths not yet monitored
    let mut niter: gffi::GHashTableIter = std::mem::zeroed();
    let mut nkey: *mut c_void = null_mut();
    gffi::g_hash_table_iter_init(&mut niter, needed);
    while gffi::g_hash_table_iter_next(&mut niter, &mut nkey, null_mut()) != FALSE {
        add_single_dir_monitor(app, nkey as *const c_char);
    }

    gffi::g_hash_table_destroy(needed);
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
    let w = watch_get(app);
    cancel_monitor(&mut w.file_monitor);
    w.remote_file = None;
    if !path.is_null() && vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        // SAFETY: the application outlives its watches
        w.remote_file = Some(vfs_watch_new(crate::glib::cstr(path).unwrap_or_default(), Box::new(move || unsafe {
            (*app).file_dirty = TRUE;
            schedule_refresh(app);
        })));
    } else if !path.is_null() {
        let f = gio::g_file_new_for_path(path);
        let mut err: *mut gffi::GError = null_mut();
        w.file_monitor = gio::g_file_monitor(f, gio::G_FILE_MONITOR_NONE, null_mut(), &mut err);
        if !err.is_null() {
            gffi::g_error_free(err);
            w.file_monitor = null_mut();
        } else {
            connect_changed(w.file_monitor, on_file_changed, app);
        }
        gobject::g_object_unref(f.cast());
    }
}
