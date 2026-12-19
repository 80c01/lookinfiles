//! Where the user has been (explorer/nav_history.rs): the folders each
//! workspace's explorer showed (back / forward), and the recent folders and
//! files of every session (recent.ini, Alt+R, quick open).

use crate::code::jump_list::JumpList;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::vfs::vfs_file_test;
use crate::glib::cstr;
use crate::workspace::session_store::{recent_default_path, recent_list_add, recent_list_load, recent_list_save,
                                      RecentList};
use std::cell::Cell;
use std::collections::HashMap;

const FOLDER_HISTORY_MAX: u32 = 100;
const SELECTION_MAX: usize = 200;
const G_FILE_TEST_IS_DIR: i32 = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as i32;

/// VirtualLayout.dir_history
struct FolderHistory {
    folders: JumpList,
    /// folder -> name of the entry selected when left
    selection: HashMap<Vec<u8>, Vec<u8>>,
}

thread_local! {
    /// The recent folders, loaded on first use
    static RECENT: std::cell::RefCell<Option<RecentList>> = const { std::cell::RefCell::new(None) };
    /// The next folder change is a back / forward
    static WALKING: Cell<bool> = const { Cell::new(false) };
}

/// f on the recent lists (loaded at the first call)
fn with_recent<R>(f: impl FnOnce(&mut RecentList) -> R) -> R {
    RECENT.with_borrow_mut(|r| f(r.get_or_insert_with(|| recent_list_load(&recent_default_path()))))
}

fn recent_save() {
    with_recent(|r| {
        let _ = recent_list_save(r, &recent_default_path());
    });
}

/// The history of the current workspace (made on first use), None without
/// one
fn history_of<'a>(app: *mut AppData) -> Option<&'a mut FolderHistory> {
    // SAFETY: the application's data (step 6): a workspace's dir_history is
    // NULL or the FolderHistory made here, freed by
    // nav_history_workspace_removed(); used on the main thread, one call at
    // a time
    unsafe {
        if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
            return None;
        }
        let ws = &mut (*app).workspaces[(*app).current_ws as usize];
        if ws.dir_history.is_null() {
            let h = Box::new(FolderHistory { folders: JumpList::new(FOLDER_HISTORY_MAX), selection: HashMap::new() });
            ws.dir_history = Box::into_raw(h).cast();
        }
        Some(&mut *(ws.dir_history as *mut FolderHistory))
    }
}

/// The folder the explorer shows (app->base_dir)
fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application's data (step 6): NULL or a C string
    unsafe { cstr((*app).base_dir).map(<[u8]>::to_vec) }
}

/// The entry of dir holding path (dir/a/b -> "a"), or None
fn entry_name(dir: Option<&[u8]>, path: Option<&[u8]>) -> Option<Vec<u8>> {
    let (dir, path) = (dir?, path?);
    let n = dir.len();
    if n == 0 || !path.starts_with(dir) {
        return None;
    }
    let mut rest = &path[n..];
    if dir[n - 1] != b'/' {
        if rest.first() != Some(&b'/') {
            return None;
        }
        rest = &rest[1..];
    }
    let end = rest.iter().position(|&c| c == b'/');
    if rest.is_empty() || end == Some(0) {
        return None;
    }
    Some(rest[..end.unwrap_or(rest.len())].to_vec())
}

/// The explorer's folder changed (file_list.c): history and recent folders
pub fn nav_history_folder_changed(app: *mut AppData, old_dir: Option<&[u8]>, new_dir: Option<&[u8]>,
                                  selected: Option<&[u8]>) {
    let Some(new_dir) = new_dir else { return };
    if app.is_null() || old_dir == Some(new_dir) {
        return;
    }
    if let (Some(h), Some(old_dir)) = (history_of(app), old_dir) {
        if !WALKING.get() {
            h.folders.push(old_dir, 0, 0);
        }
        if let Some(name) = entry_name(Some(old_dir), selected) {
            if h.selection.len() >= SELECTION_MAX {
                h.selection.clear();
            }
            h.selection.insert(old_dir.to_vec(), name);
        }
    }
    WALKING.set(false);
    with_recent(|r| recent_list_add(&mut r.folders, new_dir));
    recent_save();
}

/// A file was opened in an editor tab or chosen in quick open
pub fn nav_history_file_opened(app: *mut AppData, path: Option<&[u8]>) {
    let Some(path) = path else { return };
    if app.is_null() || !crate::glib::path_is_absolute(path) {
        return;
    }
    with_recent(|r| recent_list_add(&mut r.files, path));
    recent_save();
}

/// Index of the folder shown: the length when not walking the history
fn current_index(h: &FolderHistory) -> u32 {
    let len = h.folders.len();
    let pos = h.folders.position();
    if pos < len {
        pos
    } else {
        len
    }
}

/// Step until an existing folder (deleted ones are skipped)
fn walk(app: *mut AppData, back: bool) -> Option<Vec<u8>> {
    let h = history_of(app)?;
    let base = base_dir(app)?;
    loop {
        let folders = &mut h.folders;
        let loc = if back { folders.back(Some(&base), 0, 0) } else { folders.forward() }?;
        if loc.path != base && vfs_file_test(&loc.path, G_FILE_TEST_IS_DIR) {
            WALKING.set(true);
            return Some(loc.path.clone());
        }
    }
}

/// Folder before the current one in this workspace's history
pub fn nav_history_back(app: *mut AppData) -> Option<Vec<u8>> {
    walk(app, true)
}

/// Folder after the current one in this workspace's history
pub fn nav_history_forward(app: *mut AppData) -> Option<Vec<u8>> {
    walk(app, false)
}

/// Several folders back / forward at once: the folder to show
pub fn nav_history_go(app: *mut AppData, back: bool, steps: u32) -> Option<Vec<u8>> {
    let h = history_of(app)?;
    let base = base_dir(app)?;
    if steps == 0 {
        return None;
    }
    let cur = current_index(h);
    let out_of_range = if back { steps > cur } else { cur.wrapping_add(steps) >= h.folders.len() };
    if out_of_range {
        return None;
    }
    let index = if back { cur - steps } else { cur.wrapping_add(steps) };
    let target = h.folders.nth(index)?;
    if !vfs_file_test(&target.path, G_FILE_TEST_IS_DIR) {
        return None;
    }
    let loc = h.folders.go_to(index, Some(&base), 0, 0)?;
    let walking = loc.path != base;
    WALKING.set(walking);
    walking.then(|| loc.path.clone())
}

/// Whether there is a folder before / after the current one
pub fn nav_history_can_go(app: *mut AppData, back: bool) -> bool {
    let Some(h) = history_of(app) else { return false };
    let cur = current_index(h);
    if back {
        cur > 0
    } else {
        cur.wrapping_add(1) < h.folders.len()
    }
}

/// The folders before / after the current one, nearest first
pub fn nav_history_folders(app: *mut AppData, back: bool) -> Vec<Vec<u8>> {
    let Some(h) = history_of(app) else { return Vec::new() };
    let cur = current_index(h);
    let len = h.folders.len();
    let indexes: Vec<u32> = if back { (0..cur).rev().collect() } else { (cur + 1..len).collect() };
    indexes.into_iter().filter_map(|i| h.folders.nth(i).map(|loc| loc.path.clone())).collect()
}

/// Name of the entry of dir selected when the explorer left it
pub fn nav_history_selection(app: *mut AppData, dir: Option<&[u8]>) -> Option<Vec<u8>> {
    history_of(app)?.selection.get(dir?).cloned()
}

/// Recent folders and files, most recent first (loaded on first use)
pub fn nav_history_recent(_app: *mut AppData) -> RecentList {
    with_recent(|r| r.clone())
}

/// Free the history of a workspace being removed
pub fn nav_history_workspace_removed(ws: Option<&mut VirtualLayout>) {
    if let Some(ws) = ws.filter(|ws| !ws.dir_history.is_null()) {
        // SAFETY: the FolderHistory made by history_of()
        drop(unsafe { Box::from_raw(ws.dir_history as *mut FolderHistory) });
        ws.dir_history = std::ptr::null_mut();
    }
}
