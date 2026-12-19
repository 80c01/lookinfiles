//! Moves of files and folders in the files view (explorer/file_moves.rs):
//! rename, move to the trash, with the editor tabs and expanded folders
//! following, and undo of the last one. On a remote machine (vfs.rs) they go
//! over SFTP.
//!
//! AppData stays a raw pointer until step 6: the functions taking `app`
//! want NULL or the application.

use crate::core::app_events::notice;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_delete_tree, vfs_is_remote, vfs_rename, vfs_stat};
use crate::editor::editor_modes::editor_tab_label_update;
use crate::editor::editor_watch::editor_watch_retarget;
use crate::explorer::trash_restore::restore;
use crate::gettext::tr;
use crate::glib::{self as g, basename, dirname, path_from_bytes};
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use std::ffi::c_void;
use std::ptr::null_mut;

#[derive(PartialEq)]
enum UndoKind {
    Trash,
    Move,
}

/// AppData.file_undo
struct FileUndo {
    kind: UndoKind,
    from: Vec<u8>, // trashed path, or the path before the move
    to: Vec<u8>,   // the path after the move (empty for a trash)
}

/// The undo step of the application, taken out of it
fn take_undo(app: *mut AppData) -> Option<Box<FileUndo>> {
    if app.is_null() {
        return None;
    }
    // SAFETY: the application (step 6); file_undo NULL or a box of
    // remember(), owned by the application and handed over here
    unsafe {
        let u = std::mem::replace(&mut (*app).file_undo, null_mut());
        (!u.is_null()).then(|| Box::from_raw(u.cast::<FileUndo>()))
    }
}

fn remember(app: *mut AppData, kind: UndoKind, from: &[u8], to: &[u8]) {
    drop(take_undo(app));
    let u = Box::new(FileUndo { kind, from: from.to_vec(), to: to.to_vec() });
    // SAFETY: the application (step 6), its undo emptied above; it owns the box
    unsafe { (*app).file_undo = Box::into_raw(u).cast() };
}

/// Add a copy of path to the expanded folders (when the table exists;
/// `app` the application)
pub fn expand_folder(app: *mut AppData, path: &[u8]) {
    // SAFETY: the application (step 6); expanded_paths NULL or a table of
    // g_malloc'd strings that owns its keys
    unsafe {
        if !(*app).expanded_paths.is_null() {
            glib::ffi::g_hash_table_add((*app).expanded_paths, g::strdup(path).cast());
        }
    }
}

/// path is an expanded folder
fn is_expanded(app: *mut AppData, path: &[u8]) -> bool {
    let c = g::cstring(path);
    // SAFETY: the application (step 6); expanded_paths NULL or a string table
    unsafe {
        !(*app).expanded_paths.is_null() && glib::ffi::g_hash_table_contains((*app).expanded_paths, c.as_ptr().cast()) != 0
    }
}

/// The folder files are listed from
fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application (step 6); base_dir NULL or a C string
    unsafe { g::cstr((*app).base_dir).map(<[u8]>::to_vec) }
}

/// old_path became new_path: retarget the editor tabs on it (or inside it)
fn retarget_editor_tabs(app: *mut AppData, old: &[u8], new_path: &[u8]) {
    // SAFETY: the application (step 6); its editors a list of NULL or live
    // tabs whose path and name are NULL or g_malloc'd strings they own
    unsafe {
        let mut l = (*app).editors;
        while !l.is_null() {
            let tab = (*l).data as *mut EditorTab;
            l = (*l).next;
            let Some(path) = tab.as_ref().and_then(|t| g::cstr(t.path)) else { continue };
            let same = path == old;
            let inside = path.starts_with(old) && matches!(path.get(old.len()), Some(b'/') | Some(b'\\'));
            if !same && !inside {
                continue;
            }
            let moved = [new_path, &path[old.len()..]].concat();
            glib::ffi::g_free((*tab).path.cast());
            (*tab).path = g::strdup(&moved);
            glib::ffi::g_free((*tab).name.cast());
            (*tab).name = g::strdup(basename(&moved));
            editor_tab_label_update(tab);
            editor_watch_retarget(tab);
        }
    }
}

/// The text of a translated message
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The error of a vfs call that takes a GError location: Err when it
/// returns FALSE ("unknown error" when it sets none)
fn vfs_result(call: impl FnOnce(*mut *mut c_void) -> g::Gboolean) -> Result<(), glib::Error> {
    let mut err: *mut c_void = null_mut();
    if call(&mut err) != 0 {
        return Ok(());
    }
    if err.is_null() {
        return Err(glib::Error::new(gio::IOErrorEnum::Failed, &tr_text("unknown error")));
    }
    // SAFETY: a GError the call set, handed over
    Err(unsafe { glib::translate::from_glib_full(err.cast::<glib::ffi::GError>()) })
}

/// path exists (over SFTP for a remote machine's file, vfs.rs); a broken
/// link exists
pub fn file_moves_exists(path: &[u8]) -> bool {
    if vfs_is_remote(path) {
        let c = g::cstring(path);
        // SAFETY: a C string; no entry wanted, no cancellable
        return vfs_result(|err| unsafe { vfs_stat(c.as_ptr(), null_mut(), null_mut(), err) }).is_ok();
    }
    path_from_bytes(path).symlink_metadata().is_ok()
}

/// A local rename (g_rename())
fn rename_local(from: &[u8], to: &[u8]) -> Result<(), glib::Error> {
    std::fs::rename(path_from_bytes(from), path_from_bytes(to)).map_err(|e| {
        #[cfg(unix)]
        {
            let errno = e.raw_os_error().unwrap_or(0);
            glib::Error::new(gio::functions::io_error_from_errno(errno), &String::from_utf8_lossy(&g::strerror(errno)))
        }
        #[cfg(not(unix))]
        {
            glib::Error::new(gio::IOErrorEnum::Failed, &e.to_string())
        }
    })
}

/// Plain move, the tabs and the expansion following
fn move_path(app: *mut AppData, from: &[u8], to: &[u8]) -> Result<(), glib::Error> {
    if file_moves_exists(to) {
        let message = format!("“{}” already exists", String::from_utf8_lossy(basename(to)));
        return Err(glib::Error::new(gio::IOErrorEnum::Exists, &message));
    }
    if vfs_is_remote(from) || vfs_is_remote(to) {
        let (f, t) = (g::cstring(from), g::cstring(to));
        // SAFETY: C strings (over SFTP)
        vfs_result(|err| unsafe { vfs_rename(f.as_ptr(), t.as_ptr(), 0, err) })?;
    } else {
        rename_local(from, to)?;
    }
    retarget_editor_tabs(app, from, to);
    if is_expanded(app, from) {
        expand_folder(app, to);
    }
    Ok(())
}

/// Rename or move from to to (same filesystem); remembered for undo
/// (`app` the application)
pub fn file_moves_rename(app: *mut AppData, from: &[u8], to: &[u8]) -> Result<(), glib::Error> {
    move_path(app, from, to)?;
    remember(app, UndoKind::Move, from, to);
    let msg = g::printf_strs(&tr("Renamed “%1$s” to “%2$s”"), &[basename(from), basename(to)]);
    notice(app, Some(&msg), true);
    Ok(())
}

/// Move path to the trash; remembered for undo, with a status bar message
/// (`app` the application)
pub fn file_moves_trash(app: *mut AppData, path: &[u8]) -> Result<(), glib::Error> {
    gio::File::for_path(path_from_bytes(path)).trash(None::<&gio::Cancellable>)?;
    remember(app, UndoKind::Trash, path, b"");
    let msg = g::printf_strs(&tr("Moved “%s” to the trash"), &[basename(path)]);
    notice(app, Some(&msg), true);
    Ok(())
}

/// Delete path (a folder with all it holds) on a remote machine, which has
/// no trash: for good, not remembered for undo; a status bar message
/// (`app` the application)
pub fn file_moves_delete_remote(app: *mut AppData, path: &[u8]) -> Result<(), glib::Error> {
    let c = g::cstring(path);
    // SAFETY: a C string
    vfs_result(|err| unsafe { vfs_delete_tree(c.as_ptr(), err) })?;
    let msg = g::printf_strs(&tr("Deleted “%s”"), &[basename(path)]);
    notice(app, Some(&msg), false);
    Ok(())
}

/// A trash or move can be undone (`app` NULL or the application)
pub fn file_moves_can_undo(app: *mut AppData) -> bool {
    // SAFETY: NULL or the application (step 6)
    !app.is_null() && unsafe { !(*app).file_undo.is_null() }
}

/// Undo the last trash or move. Returns the path to select, or None when
/// nothing was done; the outcome is told in the status bar (`app` NULL or
/// the application).
pub fn file_moves_undo(app: *mut AppData) -> Option<Vec<u8>> {
    // One step only: a failed undo is not retried either
    let Some(u) = take_undo(app) else {
        notice(app, Some(tr("Nothing to undo").to_bytes()), false);
        return None;
    };
    let result = if u.kind == UndoKind::Trash {
        restore(&u.from).map_err(|(_, msg)| msg)
    } else {
        move_path(app, &u.to, &u.from).map_err(|e| e.message().as_bytes().to_vec())
    };
    let msg = match &result {
        Ok(()) => {
            let format = if u.kind == UndoKind::Trash {
                tr("Restored “%s” from the trash")
            } else {
                tr("Renamed back to “%s”")
            };
            g::printf_strs(&format, &[basename(&u.from)])
        }
        Err(reason) => g::printf_strs(&tr("Cannot undo: %s"), &[reason]),
    };
    if result.is_ok() {
        // Show the restored entry even if its folder was collapsed
        let parent = dirname(&u.from);
        if base_dir(app).as_deref() != Some(&parent[..]) {
            expand_folder(app, &parent);
        }
    }
    notice(app, Some(&msg), false);
    result.ok().map(|()| u.from)
}
