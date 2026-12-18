//! Moves of files and folders in the files view (explorer/file_moves.rs):
//! rename, move to the trash, with the editor tabs and expanded folders
//! following, and undo of the last one. On a remote machine (vfs.rs) they go
//! over SFTP.

use crate::editor::editor_modes::editor_tab_label_update;
use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_delete_tree, vfs_is_remote, vfs_rename, vfs_stat};
use crate::editor::editor_watch::editor_watch_retarget;
use crate::explorer::trash_restore::restore;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, CStr};
use std::ptr::{null, null_mut};

extern "C" {
    fn g_rename(oldfilename: *const c_char, newfilename: *const c_char) -> std::ffi::c_int;
}

#[derive(PartialEq)]
enum UndoKind {
    Trash,
    Move,
}

/// AppData.file_undo
struct FileUndo {
    kind: UndoKind,
    from: *mut c_char, // trashed path, or the path before the move
    to: *mut c_char,   // the path after the move (NULL for a trash)
}

unsafe fn file_undo_free(u: *mut FileUndo) {
    if !u.is_null() {
        let u = Box::from_raw(u);
        gffi::g_free(u.from.cast());
        gffi::g_free(u.to.cast());
    }
}

unsafe fn remember(app: *mut AppData, kind: UndoKind, from: *const c_char, to: *const c_char) {
    file_undo_free((*app).file_undo.cast());
    let u = Box::new(FileUndo { kind, from: gffi::g_strdup(from), to: gffi::g_strdup(to) });
    (*app).file_undo = Box::into_raw(u).cast();
}

unsafe fn forget(app: *mut AppData) {
    file_undo_free((*app).file_undo.cast());
    (*app).file_undo = null_mut();
}

/// old_path became new_path: retarget the editor tabs on it (or inside it)
unsafe fn retarget_editor_tabs(app: *mut AppData, old_path: *const c_char, new_path: *const c_char) {
    let old = CStr::from_ptr(old_path).to_bytes();
    let old_len = old.len();
    let mut l = (*app).editors;
    while !l.is_null() {
        let tab = (*l).data as *mut EditorTab;
        l = (*l).next;
        if tab.is_null() || (*tab).path.is_null() {
            continue;
        }
        let path = CStr::from_ptr((*tab).path).to_bytes();
        let same = path == old;
        let inside = path.starts_with(old) && matches!(path.get(old_len), Some(b'/') | Some(b'\\'));
        if !same && !inside {
            continue;
        }
        let moved = gffi::g_strconcat(new_path, (*tab).path.add(old_len), null::<c_char>());
        gffi::g_free((*tab).path.cast());
        (*tab).path = moved;
        gffi::g_free((*tab).name.cast());
        (*tab).name = gffi::g_path_get_basename(moved);
        editor_tab_label_update(tab);
        editor_watch_retarget(tab);
    }
}

/// path exists (over SFTP for a remote machine's file, vfs.rs)
///
/// # Safety
/// `path` a C string.
pub unsafe extern "C" fn file_moves_exists(path: *const c_char) -> Gboolean {
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        let mut err: *mut gffi::GError = null_mut();
        let found = vfs_stat(path, null_mut(), null_mut(), (&mut err as *mut *mut gffi::GError).cast());
        if !err.is_null() {
            gffi::g_error_free(err);
        }
        return found;
    }
    gffi::g_file_test(path, gffi::G_FILE_TEST_EXISTS | gffi::G_FILE_TEST_IS_SYMLINK)
}

/// Plain move, the tabs and the expansion following
unsafe fn move_path(app: *mut AppData, from: *const c_char, to: *const c_char, error: *mut *mut gffi::GError) -> bool {
    if file_moves_exists(to) != FALSE {
        let name = gffi::g_path_get_basename(to);
        gffi::g_set_error(error, gio::g_io_error_quark(), gio::G_IO_ERROR_EXISTS, c"“%s” already exists".as_ptr(), name);
        gffi::g_free(name.cast());
        return false;
    }
    let remote = vfs_is_remote(crate::glib::cstr(from).unwrap_or_default()) || vfs_is_remote(crate::glib::cstr(to).unwrap_or_default());
    if remote && vfs_rename(from, to, FALSE, error.cast()) == FALSE {
        return false; // over SFTP
    }
    if !remote && g_rename(from, to) != 0 {
        let saved = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        gffi::g_set_error(error, gio::g_io_error_quark(), gio::g_io_error_from_errno(saved), c"%s".as_ptr(),
                          gffi::g_strerror(saved));
        return false;
    }
    retarget_editor_tabs(app, from, to);
    if !(*app).expanded_paths.is_null() && gffi::g_hash_table_contains((*app).expanded_paths.cast(), from.cast()) != FALSE {
        gffi::g_hash_table_add((*app).expanded_paths.cast(), gffi::g_strdup(to).cast());
    }
    true
}

/// Rename or move from to to (same filesystem); remembered for undo
///
/// # Safety
/// `app` the application, the paths C strings, `error` NULL or writable.
pub unsafe extern "C" fn file_moves_rename(app: *mut AppData, from: *const c_char, to: *const c_char,
                                           error: *mut *mut gffi::GError) -> Gboolean {
    if !move_path(app, from, to, error) {
        return FALSE;
    }
    remember(app, UndoKind::Move, from, to);
    let old_name = gffi::g_path_get_basename(from);
    let new_name = gffi::g_path_get_basename(to);
    let format = tr("Renamed “%1$s” to “%2$s”");
    let msg = gffi::g_strdup_printf(format.as_ptr(), old_name, new_name);
    app_notice(app, msg, TRUE);
    gffi::g_free(msg.cast());
    gffi::g_free(new_name.cast());
    gffi::g_free(old_name.cast());
    TRUE
}

/// Move path to the trash; remembered for undo, with a status bar message
///
/// # Safety
/// `app` the application, `path` a C string, `error` NULL or writable.
pub unsafe extern "C" fn file_moves_trash(app: *mut AppData, path: *const c_char, error: *mut *mut gffi::GError)
                                          -> Gboolean {
    let file = gio::g_file_new_for_path(path);
    let ok = gio::g_file_trash(file, null_mut(), error);
    gobject::g_object_unref(file.cast());
    if ok == FALSE {
        return FALSE;
    }
    remember(app, UndoKind::Trash, path, null());
    let name = gffi::g_path_get_basename(path);
    let format = tr("Moved “%s” to the trash");
    let msg = gffi::g_strdup_printf(format.as_ptr(), name);
    app_notice(app, msg, TRUE);
    gffi::g_free(msg.cast());
    gffi::g_free(name.cast());
    TRUE
}

/// Delete path (a folder with all it holds) on a remote machine, which has
/// no trash: for good, not remembered for undo; a status bar message
///
/// # Safety
/// `app` the application, `path` a C string, `error` NULL or writable.
pub unsafe extern "C" fn file_moves_delete_remote(app: *mut AppData, path: *const c_char,
                                                  error: *mut *mut gffi::GError) -> Gboolean {
    if vfs_delete_tree(path, error.cast()) == FALSE {
        return FALSE;
    }
    let name = gffi::g_path_get_basename(path);
    let format = tr("Deleted “%s”");
    let msg = gffi::g_strdup_printf(format.as_ptr(), name);
    app_notice(app, msg, FALSE);
    gffi::g_free(msg.cast());
    gffi::g_free(name.cast());
    TRUE
}

/// A trash or move can be undone
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn file_moves_can_undo(app: *mut AppData) -> Gboolean {
    (!app.is_null() && !(*app).file_undo.is_null()) as Gboolean
}

/// Undo the last trash or move. Returns the path to select (caller frees),
/// or NULL when nothing was done; the outcome is told in the status bar.
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn file_moves_undo(app: *mut AppData) -> *mut c_char {
    if file_moves_can_undo(app) == FALSE {
        app_notice(app, tr("Nothing to undo").as_ptr(), FALSE);
        return null_mut();
    }
    let u = (*app).file_undo as *mut FileUndo;
    let mut err: *mut gffi::GError = null_mut();
    let ok = if (*u).kind == UndoKind::Trash {
        match restore(crate::glib::cstr((*u).from).unwrap_or_default()) {
            Ok(()) => true,
            Err((code, msg)) => {
                let msg = crate::glib::cstring(&msg);
                gffi::g_set_error_literal(&mut err, gio::g_io_error_quark(), code, msg.as_ptr());
                false
            }
        }
    } else {
        move_path(app, (*u).to, (*u).from, &mut err)
    };
    let name = gffi::g_path_get_basename((*u).from);
    let msg = if ok {
        let format = if (*u).kind == UndoKind::Trash {
            tr("Restored “%s” from the trash")
        } else {
            tr("Renamed back to “%s”")
        };
        gffi::g_strdup_printf(format.as_ptr(), name)
    } else {
        let unknown = tr("unknown error");
        let format = tr("Cannot undo: %s");
        gffi::g_strdup_printf(format.as_ptr(), if err.is_null() { unknown.as_ptr() } else { (*err).message })
    };
    let select = if ok { gffi::g_strdup((*u).from) } else { null_mut() };
    if ok && !(*app).expanded_paths.is_null() {
        // Show the restored entry even if its folder was collapsed
        let parent = gffi::g_path_get_dirname((*u).from);
        if gffi::g_strcmp0(parent, (*app).base_dir) != 0 {
            gffi::g_hash_table_add((*app).expanded_paths.cast(), parent.cast());
        } else {
            gffi::g_free(parent.cast());
        }
    }
    forget(app); // one step only: a failed undo is not retried either
    app_notice(app, msg, FALSE);
    if !err.is_null() {
        gffi::g_error_free(err);
    }
    gffi::g_free(msg.cast());
    gffi::g_free(name.cast());
    select
}

