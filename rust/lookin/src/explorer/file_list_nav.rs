//! The files view's navigation and actions (explorer/file_list.rs):
//! entering a folder, the parent, the history, revealing a path, the
//! refreshes, the views toggled, Enter on a row, the file actions. The
//! listing itself is in file_list.rs.
//!
//! Written on the C API of GTK, as the C was.

use crate::explorer::bookmarks::bookmarks_refresh;
use crate::explorer::bookmarks_menu::bookmarks_activate_selected;
use crate::editor::editor::editor_open_file;
use crate::media::video::video_preview_stop;
use crate::media::video_tab::video_tab_open;
use crate::media::audio::audio_preview_stop;
use crate::preview::preview_state::{preview_state_kind, preview_state_path, preview_state_set_file};
use crate::explorer::remote::remote_refresh;
use crate::explorer::remote_menu::remote_activate_selected;
use crate::search::search::{search_clear_explorer, search_forget_viewer_match};
use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{app_static, App, AppData};
use crate::core::file_types::{file_kind_is_media, file_kind_of_path};
use crate::core::vfs::vfs_file_test;
use crate::explorer::archive_tree::{archive_tree_is_archive, archive_tree_resolve};
use crate::explorer::explorer_row::{ExplorerRow, RowObj};
use crate::explorer::explorer_tree::explorer_tree_toggle_expanded;
use crate::explorer::file_actions::{file_action_new_file, file_action_new_folder, file_action_rename_selected,
                                    file_action_trash_selected};
use crate::explorer::tree_nav::cancel_dir_scan;
use crate::explorer::file_list::{cancel_git_status_scan, start_async_dir_scan, toggle_sidebar_view,
                                 SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_GAMES,
                                 SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};
use crate::explorer::file_moves::file_moves_undo;
use crate::core::app_events::APP_EVENT_LAYOUT_REBUILT;
use crate::explorer::fs_watch::{fs_watch_forget_dir_changes, monitor_directory, monitor_file};
use crate::explorer::nav_history::{nav_history_back, nav_history_folder_changed, nav_history_forward, nav_history_go,
                                   nav_history_selection};
use crate::explorer::tree_nav::{explorer_set_view, select_row, tree_nav_selected};
use crate::games::games::{games_activate_selected, games_refresh};
use crate::glib::{self as g, Gboolean, FALSE, TRUE};
use crate::notes::notes::notes_refresh;
use crate::notes::notes_actions::notes_activate_selected;
use crate::theme::text_style::{set_view_monospace, set_view_text_padding};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null;

/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
use crate::core::app_types::SORT_COUNT;
use crate::core::file_types::FILE_KIND_VIDEO;

type Row = *mut ExplorerRow;

/// The type of row is one of types (row a live row)
unsafe fn type_is(row: Row, types: &[&CStr]) -> bool {
    let ty = g::cstr((*row).type_);
    types.iter().any(|t| ty == Some(t.to_bytes()))
}

unsafe fn reload_directory_with_selection(app: App, new_dir: &[u8], select_name: Option<&[u8]>) {
    if !vfs_file_test(new_dir, FILE_TEST_IS_DIR) {
        return;
    }
    if !app.preview_cancellable.ptr().is_null() {
        gio::g_cancellable_cancel(app.preview_cancellable.ptr());
        app.preview_cancellable.clear();
    }

    // A copy: new_dir may be app->base_dir (or a string the reload frees,
    // such as a row's path), which is freed below before the scan reads it
    let new_dir = new_dir.to_vec();
    let old_dir = app.base_dir.get();
    app.base_dir.set(Some(&g::canonicalize_filename(&new_dir, None)));
    if !app.switching_ws.get() {
        let sel = tree_nav_selected(app.as_raw());
        nav_history_folder_changed(app.as_raw(), old_dir.as_deref(), app.base_dir.get().as_deref(),
                                   if sel.is_null() { None } else { crate::glib::cstr((*sel).path) });
    }
    app.dir_scan_pending.set(true);
    if !app.switching_ws.get() && app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
        if let Some(ws) = app.workspaces.get(app.current_ws.get() as usize) {
            ws.selected_path.clear();
            ws.selected_path.clear();
        }
    }

    // Clear prior search term
    search_clear_explorer(app.as_raw());

    // Reset expanded paths when changing root directory
    app.expanded_paths.borrow_mut().clear();

    app_emit(app.as_raw(), APP_EVENT_CHROME_CHANGED);

    // Clear right pane
    audio_preview_stop(app.as_raw());
    video_preview_stop(app.as_raw());
    if !app.preview_stack.ptr().is_null() {
        gtk::gtk_stack_set_visible_child_name(app.preview_stack.ptr().cast(), c"text".as_ptr());
    }
    gtk::gtk_text_view_set_wrap_mode(app.text_view.ptr().cast(), gtk::GTK_WRAP_NONE);
    set_view_text_padding(app.text_view.ptr());
    set_view_monospace(app.text_view.ptr(), FALSE);
    gtk::gtk_text_buffer_set_text(app.buffer.ptr(), c"".as_ptr(), -1);
    search_forget_viewer_match(app.as_raw());

    // Stop monitoring previous viewed file
    preview_state_set_file(app.as_raw(), null(), null());
    app.file_dirty.set(false);
    fs_watch_forget_dir_changes(app.as_raw());
    monitor_file(app.as_raw(), null());
    monitor_directory(app.as_raw());

    // Scan directory asynchronously off the UI thread
    start_async_dir_scan(app.as_raw(), &new_dir, None, select_name, false, false, false);
}

/// Navigate to a new directory (Enter / Backspace)
///
/// # Safety
/// `app` the application, `new_dir` NULL or a C string.
pub unsafe extern "C" fn reload_directory(app: *mut AppData, new_dir: *const c_char) {
    let app = app_static(app);
    reload_directory_with_selection(app, g::cstr(new_dir).unwrap_or_default(), None);
}

/// Open a location: enter a directory, or enter a file's directory and
/// select the file
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn navigate_to_path(app: *mut AppData, path: *const c_char) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if path.is_null() {
        return;
    }
    let path = CStr::from_ptr(path).to_bytes();
    if vfs_file_test(path, FILE_TEST_IS_DIR) {
        reload_directory_with_selection(app, path, None);
        return;
    }
    reload_directory_with_selection(app, &g::dirname(path), Some(g::basename(path)));
}

/// Refresh the list while preserving selected entry and open expansions
///
/// # Safety
/// `app` the application, `select_path` NULL or a C string.
pub unsafe extern "C" fn refresh_listing_with_path(app: *mut AppData, select_path: *const c_char) {
    let app = app_static(app);
    match app.sidebar_view.get() {
        // Bookmarks live in memory: rebuild synchronously, keeping the selected item
        SIDEBAR_VIEW_BOOKMARKS => bookmarks_refresh(app.as_raw()),
        // Notes live in memory & manifest: rebuild synchronously, keeping selected item
        SIDEBAR_VIEW_NOTES => notes_refresh(app.as_raw()),
        // Remote machines live in memory & config: rebuild synchronously
        SIDEBAR_VIEW_REMOTE => remote_refresh(app.as_raw()),
        SIDEBAR_VIEW_GAMES => games_refresh(app.as_raw()),
        _ => {
            start_async_dir_scan(app.as_raw(), app.base_dir.get().as_deref().unwrap_or_default(), crate::glib::cstr(select_path), None, false, false, false);
            app_emit(app.as_raw(), APP_EVENT_CHROME_CHANGED);
        }
    }
}

/// Show path in the files view and select it: its folders are expanded
/// when it is under the current directory, else its folder becomes the root
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn reveal_path_in_tree(app: *mut AppData, path: *const c_char) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if path.is_null() || !app.base_dir.is_set() {
        return;
    }
    if !app.left_vbox.ptr().is_null() && gtk::gtk_widget_get_visible(app.left_vbox.ptr()) == FALSE {
        gtk::gtk_widget_set_visible(app.left_vbox.ptr(), TRUE);
        app_emit(app.as_raw(), APP_EVENT_LAYOUT_REBUILT);
    }
    explorer_set_view(app.as_raw(), SIDEBAR_VIEW_FILES);
    let base = app.base_dir.get().unwrap_or_default();
    let base = base.as_slice();
    let p = CStr::from_ptr(path).to_bytes();
    let n = base.len();
    let sep = |c: u8| c == b'/' || c == b'\\';
    let inside = p.starts_with(base) && n > 0 && (p.get(n).is_some_and(|&c| sep(c)) || sep(base[n - 1]));
    if !inside {
        navigate_to_path(app.as_raw(), path);
        return;
    }
    // Expand every folder between the root and the entry
    let mut dir = g::dirname(p);
    while dir.len() > n && dir.starts_with(base) {
        app.expanded_paths.borrow_mut().insert(dir.clone());
        dir = g::dirname(&dir);
    }
    // Unlike a plain refresh, the revealed entry is previewed
    start_async_dir_scan(app.as_raw(), base, Some(p), None, false, true, false);
    app_emit(app.as_raw(), APP_EVENT_CHROME_CHANGED);
}

/// Drop the directory and git scans in progress (their rows are being put
/// aside)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn cancel_listing_scans(app: *mut AppData) {
    let app = app_static(app);
    cancel_dir_scan(app.as_raw());
    app.dir_scan_pending.set(false);
    cancel_git_status_scan(app.as_raw());
}

/// Re-read the files view in a worker thread and rebuild the rows only if
/// the directory changed, keeping the selection (rows restored by a
/// workspace switch)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn check_listing(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if app.sidebar_view.get() != SIDEBAR_VIEW_FILES || !app.base_dir.is_set() {
        return;
    }
    start_async_dir_scan(app.as_raw(), &app.base_dir.get().unwrap_or_default(), None, None, true, false, false);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn refresh_listing(app: *mut AppData) {
    let row = tree_nav_selected(app);
    let cur_path = row.as_ref().map(|r| g::cstring(g::cstr(r.path).unwrap_or_default()));
    refresh_listing_with_path(app, cur_path.as_ref().map_or(null(), |c| c.as_ptr()));
}

/// Toggle visibility of hidden files (dot-prefixed)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn toggle_hidden_files(app: *mut AppData) {
    let app = app_static(app);
    app.show_hidden.set(!app.show_hidden.get());
    refresh_listing(app.as_raw());
}

/// Cycle sort mode: name -> date -> size -> extension
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn cycle_sort_mode(app: *mut AppData) {
    let app = app_static(app);
    app.sort_mode.set((app.sort_mode.get() + 1) % SORT_COUNT);
    refresh_listing(app.as_raw());
    app_emit(app.as_raw(), APP_EVENT_STATUS_CHANGED);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn toggle_bookmarks_view(app: *mut AppData) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_BOOKMARKS);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn toggle_notes_view(app: *mut AppData) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_NOTES);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn toggle_remote_view(app: *mut AppData) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_REMOTE);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn toggle_games_view(app: *mut AppData) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_GAMES);
}

/// Enter / double-click on a list entry: toggle directory expand/collapse
/// or open editor tab
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn activate_selected_entry(app: *mut AppData) {
    let app = app_static(app);
    // A string of the row (NULL: empty), copied: the row may go away meanwhile
    let row_text = |p: *const c_char| g::cstring(g::cstr(p).unwrap_or_default());
    let row = tree_nav_selected(app.as_raw());
    if row.is_null() {
        return;
    }
    if type_is(row, &[c"note", c"notebook", c"trash", c"trash_note", c"buffer"]) {
        notes_activate_selected(app.as_raw());
    } else if type_is(row, &[c"bookmark", c"bm_folder"]) {
        bookmarks_activate_selected(app.as_raw());
    } else if type_is(row, &[c"remote"]) || app.sidebar_view.get() == SIDEBAR_VIEW_REMOTE {
        remote_activate_selected(app.as_raw());
    } else if type_is(row, &[c"game", c"game_folder"]) || app.sidebar_view.get() == SIDEBAR_VIEW_GAMES {
        if type_is(row, &[c"game_folder"]) {
            explorer_tree_toggle_expanded(app.tree.ptr().cast(), row);
        } else {
            games_activate_selected(app.as_raw());
        }
    } else if type_is(row, &[c"dir"]) || RowObj::from_raw(row).is_some_and(|r| archive_tree_is_archive(&r))
        || type_is(row, &[c"arc_dir"])
    {
        explorer_tree_toggle_expanded(app.tree.ptr().cast(), row);
    } else if type_is(row, &[c"arc_file"]) {
        if let Some(cached) = RowObj::from_raw(row).and_then(|r| archive_tree_resolve(app.as_raw(), &r)) {
            let (name, cached) = (row_text((*row).name), g::cstring(&cached));
            editor_open_file(app.as_raw(), name.as_ptr(), cached.as_ptr());
        }
    } else if type_is(row, &[c"file"]) && *(*row).path != 0 {
        let kind = if g::cstr((*row).path) == g::cstr(preview_state_path(app)) {
            preview_state_kind(app)
        } else {
            file_kind_of_path(crate::glib::cstr((*row).path).unwrap_or_default(), crate::glib::cstr((*row).name).unwrap_or_default())
        };
        if kind == FILE_KIND_VIDEO {
            // A tab of its own, moved like an editor tab (Space plays it in the preview)
            let (name, full) = (row_text((*row).name), row_text((*row).path));
            video_tab_open(app.as_raw(), name.to_bytes(), full.to_bytes());
        } else if file_kind_is_media(kind) {
            if !app.viewer_box.ptr().is_null() && gtk::gtk_widget_get_visible(app.viewer_box.ptr()) == FALSE {
                app_layout_begin(app.as_raw());
                gtk::gtk_widget_set_visible(app.viewer_box.ptr(), TRUE);
                app_emit(app.as_raw(), APP_EVENT_CHROME_CHANGED);
                app_emit(app.as_raw(), APP_EVENT_LAYOUT_REBUILT);
            }
            if !app.notebook.ptr().is_null() {
                gtk::gtk_notebook_set_current_page(app.notebook.ptr().cast(), 0);
            }
        } else {
            // copies: the row may go away while opening
            let (name, full) = (row_text((*row).name), row_text((*row).path));
            editor_open_file(app.as_raw(), name.as_ptr(), full.as_ptr());
        }
    }
}

/// explorer_tree "row-activated" (double click): same action as Enter
///
/// # Safety
/// `row` a row of the tree, `data` the application.
pub unsafe extern "C" fn on_row_activated(_tree: *mut c_void, row: Row, data: *mut c_void) {
    let app = data as *mut AppData;
    if tree_nav_selected(app) != row {
        select_row(app, row);
    }
    activate_selected_entry(app);
}

/// Run a file action, then refresh the tree selecting what it returned
unsafe fn run_file_action(app: App, action: fn(*mut AppData) -> Option<Vec<u8>>) {
    if let Some(select) = action(app.as_raw()) {
        let select = g::cstring(&select);
        refresh_listing_with_path(app.as_raw(), select.as_ptr());
    }
}

/// a: a new file in the files view
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn create_new_file_in_tree(app: *mut AppData) {
    let app = app_static(app);
    run_file_action(app, file_action_new_file);
}

/// Shift+A: a new folder in the files view
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn create_new_folder_in_tree(app: *mut AppData) {
    let app = app_static(app);
    run_file_action(app, file_action_new_folder);
}

/// F2 / r: rename the entry selected
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn rename_selected_in_tree(app: *mut AppData) {
    let app = app_static(app);
    run_file_action(app, file_action_rename_selected);
}

/// d / Delete: trash the entry selected
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn trash_selected_in_tree(app: *mut AppData) {
    let app = app_static(app);
    run_file_action(app, file_action_trash_selected);
}

/// Shift+H / Shift+L, mouse back / forward, the top bar arrows: the folder
/// shown steps before / after
unsafe fn walk_history(app: App, back: bool, steps: c_uint) {
    let dir = if steps > 1 {
        nav_history_go(app.as_raw(), back, steps)
    } else if back {
        nav_history_back(app.as_raw())
    } else {
        nav_history_forward(app.as_raw())
    };
    let Some(dir) = dir else {
        // English, as the C has them (not marked for translation)
        let text = if steps > 1 {
            c"That folder no longer exists"
        } else if back {
            c"No earlier folder"
        } else {
            c"No later folder"
        };
        app_notice(app.as_raw(), text.as_ptr(), FALSE);
        return; // the view shown stays
    };
    explorer_set_view(app.as_raw(), SIDEBAR_VIEW_FILES);
    // The entry selected when the folder was left; else, coming back to a
    // folder from one of its subfolders, that subfolder
    let base = app.base_dir.get().unwrap_or_default();
    let select = nav_history_selection(app.as_raw(), Some(dir.as_slice()))
        .or_else(|| (g::dirname(&base) == dir).then(|| g::basename(&base).to_vec()));
    reload_directory_with_selection(app, &dir, select.as_deref());
}

/// Shift+H (mouse back): the folder shown before in this workspace
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_back_directory(app: *mut AppData) {
    let app = app_static(app);
    walk_history(app, true, 1);
}

/// Shift+L (mouse forward): the folder shown after in this workspace
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_forward_directory(app: *mut AppData) {
    let app = app_static(app);
    walk_history(app, false, 1);
}

/// Several folders back / forward at once (the top bar history menu)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_history_directory(app: *mut AppData, back: Gboolean, steps: c_uint) {
    let app = app_static(app);
    if steps > 0 {
        walk_history(app, back != FALSE, steps);
    }
}

/// u / Undo in the status bar: undo the last trash or rename
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn undo_last_file_move(app: *mut AppData) {
    let app = app_static(app);
    run_file_action(app, file_moves_undo);
}

/// Backspace / Alt+Up: parent directory, or back to the files view from
/// the other views
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_to_parent_directory(app: *mut AppData) {
    let app = app_static(app);
    if explorer_set_view(app.as_raw(), SIDEBAR_VIEW_FILES) != FALSE {
        refresh_listing(app.as_raw());
        return;
    }
    let Some(base) = app.base_dir.get() else { return };
    let parent = g::dirname(&base);
    if parent != base {
        // Remember directory left to highlight it again in parent
        reload_directory_with_selection(app, &parent, Some(g::basename(&base)));
    }
}
