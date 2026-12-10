//! Where the user has been (src/explorer/nav_history.h): the folders each
//! workspace's explorer showed (back / forward), and the recent folders and
//! files of every session (recent.ini, Alt+R, quick open).

use crate::code::jump_list::{jump_list_back, jump_list_forward, jump_list_free, jump_list_go_to, jump_list_length,
                             jump_list_new, jump_list_nth, jump_list_position, jump_list_push, JumpList,
                             JumpLocation};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::vfs::vfs_file_test;
use crate::glib::{self as g, cstr, Gboolean, GPtrArray, MainThreadCell, FALSE};
use crate::workspace::session_store::{recent_default_path, recent_list_add, recent_list_load, recent_list_save,
                                      RecentList};
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_uint};
use std::ptr::null_mut;

const FOLDER_HISTORY_MAX: u32 = 100;
const SELECTION_MAX: c_uint = 200;
const G_FILE_TEST_IS_DIR: i32 = 1 << 2;

/// VirtualLayout.dir_history
struct FolderHistory {
    folders: *mut JumpList,
    selection: *mut gffi::GHashTable, // folder -> name of the entry selected when left
}

struct State {
    recent: *mut RecentList, // loaded on first use
    walking: bool,           // the next folder change is a back / forward
}

static STATE: MainThreadCell<State> = MainThreadCell(std::cell::UnsafeCell::new(State { recent: null_mut(),
                                                                                        walking: false }));

unsafe fn state() -> &'static mut State {
    &mut *STATE.0.get()
}

unsafe fn recent_get() -> *mut RecentList {
    let s = state();
    if s.recent.is_null() {
        let path = recent_default_path();
        s.recent = recent_list_load(path);
        gffi::g_free(path.cast());
    }
    s.recent
}

unsafe fn recent_save() {
    let path = recent_default_path();
    recent_list_save(recent_get(), path, null_mut());
    gffi::g_free(path.cast());
}

unsafe fn history_of(app: *mut AppData) -> *mut FolderHistory {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return null_mut();
    }
    let ws = &mut (*app).workspaces[(*app).current_ws as usize];
    if ws.dir_history.is_null() {
        let h = Box::new(FolderHistory {
            folders: jump_list_new(FOLDER_HISTORY_MAX),
            selection: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal),
                                                   Some(gffi::g_free), Some(gffi::g_free)),
        });
        ws.dir_history = Box::into_raw(h).cast();
    }
    ws.dir_history.cast()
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
///
/// # Safety
/// `app` NULL or the application, the strings NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn nav_history_folder_changed(app: *mut AppData, old_dir: *const c_char, new_dir: *const c_char,
                                                    selected: *const c_char) {
    if app.is_null() || new_dir.is_null() || gffi::g_strcmp0(old_dir, new_dir) == 0 {
        return;
    }
    let h = history_of(app);
    if !h.is_null() && !old_dir.is_null() {
        if !state().walking {
            jump_list_push((*h).folders, old_dir, 0, 0);
        }
        if let Some(name) = entry_name(cstr(old_dir), cstr(selected)) {
            if gffi::g_hash_table_size((*h).selection) >= SELECTION_MAX {
                gffi::g_hash_table_remove_all((*h).selection);
            }
            gffi::g_hash_table_replace((*h).selection, gffi::g_strdup(old_dir).cast(), g::strdup(&name).cast());
        }
    }
    state().walking = false;
    recent_list_add((*recent_get()).folders, new_dir);
    recent_save();
}

/// A file was opened in an editor tab or chosen in quick open
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn nav_history_file_opened(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() || gffi::g_path_is_absolute(path) == FALSE {
        return;
    }
    recent_list_add((*recent_get()).files, path);
    recent_save();
}

/// Index of the folder shown: the length when not walking the history
unsafe fn current_index(h: *mut FolderHistory) -> u32 {
    let len = jump_list_length((*h).folders);
    let pos = jump_list_position((*h).folders);
    if pos < len {
        pos
    } else {
        len
    }
}

/// Step until an existing folder (deleted ones are skipped)
unsafe fn walk(app: *mut AppData, back: bool) -> *mut c_char {
    let h = history_of(app);
    if h.is_null() || (*app).base_dir.is_null() {
        return null_mut();
    }
    loop {
        let loc: *const JumpLocation = if back {
            jump_list_back((*h).folders, (*app).base_dir, 0, 0)
        } else {
            jump_list_forward((*h).folders)
        };
        if loc.is_null() {
            return null_mut();
        }
        if gffi::g_strcmp0((*loc).path, (*app).base_dir) != 0 && vfs_file_test((*loc).path, G_FILE_TEST_IS_DIR) != FALSE {
            state().walking = true;
            return gffi::g_strdup((*loc).path);
        }
    }
}

/// Folder before the current one in this workspace's history, or NULL
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn nav_history_back(app: *mut AppData) -> *mut c_char {
    walk(app, true)
}

/// Folder after the current one in this workspace's history, or NULL
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn nav_history_forward(app: *mut AppData) -> *mut c_char {
    walk(app, false)
}

/// Several folders back / forward at once: the folder to show, or NULL
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn nav_history_go(app: *mut AppData, back: Gboolean, steps: c_uint) -> *mut c_char {
    let h = history_of(app);
    if h.is_null() || (*app).base_dir.is_null() || steps == 0 {
        return null_mut();
    }
    let cur = current_index(h);
    let out_of_range = if back != FALSE {
        steps > cur
    } else {
        cur.wrapping_add(steps) >= jump_list_length((*h).folders)
    };
    if out_of_range {
        return null_mut();
    }
    let index = if back != FALSE { cur - steps } else { cur.wrapping_add(steps) };
    let target = jump_list_nth((*h).folders, index);
    if target.is_null() || vfs_file_test((*target).path, G_FILE_TEST_IS_DIR) == FALSE {
        return null_mut();
    }
    let loc = jump_list_go_to((*h).folders, index, (*app).base_dir, 0, 0);
    if loc.is_null() {
        return null_mut();
    }
    let walking = gffi::g_strcmp0((*loc).path, (*app).base_dir) != 0;
    state().walking = walking;
    if walking {
        gffi::g_strdup((*loc).path)
    } else {
        null_mut()
    }
}

/// Whether there is a folder before / after the current one
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn nav_history_can_go(app: *mut AppData, back: Gboolean) -> Gboolean {
    let h = history_of(app);
    if h.is_null() {
        return FALSE;
    }
    let cur = current_index(h);
    (if back != FALSE { cur > 0 } else { cur.wrapping_add(1) < jump_list_length((*h).folders) }) as Gboolean
}

/// The folders before / after the current one, nearest first
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn nav_history_folders(app: *mut AppData, back: Gboolean) -> *mut GPtrArray {
    let out = gffi::g_ptr_array_new_with_free_func(Some(gffi::g_free));
    let h = history_of(app);
    if h.is_null() {
        return out.cast();
    }
    let cur = current_index(h);
    let len = jump_list_length((*h).folders);
    let indexes: Vec<u32> = if back != FALSE { (0..cur).rev().collect() } else { (cur + 1..len).collect() };
    for i in indexes {
        gffi::g_ptr_array_add(out, gffi::g_strdup((*jump_list_nth((*h).folders, i)).path).cast());
    }
    out.cast()
}

/// Name of the entry of dir selected when the explorer left it, or NULL
///
/// # Safety
/// `app` NULL or the application, `dir` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn nav_history_selection(app: *mut AppData, dir: *const c_char) -> *const c_char {
    let h = history_of(app);
    if !h.is_null() && !dir.is_null() {
        gffi::g_hash_table_lookup((*h).selection, dir.cast()) as *const c_char
    } else {
        null_mut()
    }
}

/// Recent folders and files, most recent first (loaded on first use)
///
/// # Safety
/// The main thread.
#[no_mangle]
pub unsafe extern "C" fn nav_history_recent(_app: *mut AppData) -> *const RecentList {
    recent_get()
}

/// Free the history of a workspace being removed
///
/// # Safety
/// `ws` NULL or a workspace.
#[no_mangle]
pub unsafe extern "C" fn nav_history_workspace_removed(ws: *mut VirtualLayout) {
    if !ws.is_null() && !(*ws).dir_history.is_null() {
        let h = Box::from_raw((*ws).dir_history as *mut FolderHistory);
        jump_list_free(h.folders);
        gffi::g_hash_table_destroy(h.selection);
        (*ws).dir_history = null_mut();
    }
}
