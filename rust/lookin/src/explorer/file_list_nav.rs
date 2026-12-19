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
use crate::core::app_types::AppData;
use crate::core::file_types::{file_kind_is_media, file_kind_of_path};
use crate::core::vfs::vfs_file_test;
use crate::explorer::archive_tree::{archive_tree_resolve, archive_tree_row_is_archive};
use crate::explorer::explorer_row::ExplorerRow;
use crate::explorer::explorer_tree::explorer_tree_toggle_expanded;
use crate::explorer::file_actions::{file_action_new_file, file_action_new_folder, file_action_rename_selected,
                                    file_action_trash_selected};
use crate::explorer::file_list::{cancel_git_status_scan, same, start_async_dir_scan, toggle_sidebar_view,
                                 SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_GAMES,
                                 SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};
use crate::explorer::file_moves::file_moves_undo;
use crate::core::app_events::APP_EVENT_LAYOUT_REBUILT;
use crate::explorer::fs_watch::{fs_watch_forget_dir_changes, monitor_directory, monitor_file};
use crate::explorer::nav_history::{nav_history_back, nav_history_folder_changed, nav_history_forward, nav_history_go,
                                   nav_history_selection};
use crate::explorer::tree_nav::{explorer_set_view, select_row, tree_nav_selected};
use crate::games::games::{games_activate_selected, games_refresh};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::notes::notes::notes_refresh;
use crate::notes::notes_actions::notes_activate_selected;
use crate::theme::text_style::{set_view_monospace, set_view_text_padding};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
use crate::core::app_types::SORT_COUNT;
use crate::core::file_types::FILE_KIND_VIDEO;

type Row = *mut ExplorerRow;

unsafe fn type_is(row: Row, types: &[&CStr]) -> bool {
    types.iter().any(|t| same((*row).type_, t.as_ptr()))
}

unsafe fn reload_directory_with_selection(app: *mut AppData, new_dir: *const c_char, select_name: *const c_char) {
    if !vfs_file_test(crate::glib::cstr(new_dir).unwrap_or_default(), FILE_TEST_IS_DIR) {
        return;
    }
    if !(*app).preview_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).preview_cancellable);
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }

    // A copy: new_dir may be app->base_dir (or a string the reload frees,
    // such as a row's path), which is freed below before the scan reads it
    let new_dir = gffi::g_strdup(new_dir);
    let old_dir = (*app).base_dir;
    (*app).base_dir = gffi::g_canonicalize_filename(new_dir, null());
    if (*app).switching_ws == FALSE {
        let sel = tree_nav_selected(app);
        nav_history_folder_changed(app, crate::glib::cstr(old_dir), crate::glib::cstr((*app).base_dir),
                                   if sel.is_null() { None } else { crate::glib::cstr((*sel).path) });
    }
    gffi::g_free(old_dir.cast());
    (*app).dir_scan_pending = TRUE;
    if (*app).switching_ws == FALSE && (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
        if let Some(ws) = (&mut (*app).workspaces).get_mut((*app).current_ws as usize) {
            gffi::g_free(ws.selected_path.cast());
            ws.selected_path = null_mut();
        }
    }

    // Clear prior search term
    search_clear_explorer(app);

    // Reset expanded paths when changing root directory
    if !(*app).expanded_paths.is_null() {
        gffi::g_hash_table_remove_all((*app).expanded_paths);
    }

    app_emit(app, APP_EVENT_CHROME_CHANGED);

    // Clear right pane
    audio_preview_stop(app);
    video_preview_stop(app);
    if !(*app).preview_stack.is_null() {
        gtk::gtk_stack_set_visible_child_name((*app).preview_stack.cast(), c"text".as_ptr());
    }
    gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_NONE);
    set_view_text_padding((*app).text_view);
    set_view_monospace((*app).text_view, FALSE);
    gtk::gtk_text_buffer_set_text((*app).buffer, c"".as_ptr(), -1);
    search_forget_viewer_match(app);

    // Stop monitoring previous viewed file
    preview_state_set_file(app, null(), null());
    (*app).file_dirty = FALSE;
    fs_watch_forget_dir_changes(app);
    monitor_file(app, null());
    monitor_directory(app);

    // Scan directory asynchronously off the UI thread
    start_async_dir_scan(app, new_dir, null(), select_name, false, false, false);
    gffi::g_free(new_dir.cast());
}

/// Navigate to a new directory (Enter / Backspace)
///
/// # Safety
/// `app` the application, `new_dir` NULL or a C string.
pub unsafe extern "C" fn reload_directory(app: *mut AppData, new_dir: *const c_char) {
    reload_directory_with_selection(app, new_dir, null());
}

/// Open a location: enter a directory, or enter a file's directory and
/// select the file
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn navigate_to_path(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() {
        return;
    }
    if vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), FILE_TEST_IS_DIR) {
        reload_directory_with_selection(app, path, null());
        return;
    }
    let parent = gffi::g_path_get_dirname(path);
    let base = gffi::g_path_get_basename(path);
    reload_directory_with_selection(app, parent, base);
    gffi::g_free(base.cast());
    gffi::g_free(parent.cast());
}

/// Refresh the list while preserving selected entry and open expansions
///
/// # Safety
/// `app` the application, `select_path` NULL or a C string.
pub unsafe extern "C" fn refresh_listing_with_path(app: *mut AppData, select_path: *const c_char) {
    match (*app).sidebar_view {
        // Bookmarks live in memory: rebuild synchronously, keeping the selected item
        SIDEBAR_VIEW_BOOKMARKS => bookmarks_refresh(app),
        // Notes live in memory & manifest: rebuild synchronously, keeping selected item
        SIDEBAR_VIEW_NOTES => notes_refresh(app),
        // Remote machines live in memory & config: rebuild synchronously
        SIDEBAR_VIEW_REMOTE => remote_refresh(app),
        SIDEBAR_VIEW_GAMES => games_refresh(app),
        _ => {
            start_async_dir_scan(app, (*app).base_dir, select_path, null(), false, false, false);
            app_emit(app, APP_EVENT_CHROME_CHANGED);
        }
    }
}

/// Show path in the files view and select it: its folders are expanded
/// when it is under the current directory, else its folder becomes the root
///
/// # Safety
/// `app` NULL or the application, `path` NULL or a C string.
pub unsafe extern "C" fn reveal_path_in_tree(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() || (*app).base_dir.is_null() {
        return;
    }
    if !(*app).left_vbox.is_null() && gtk::gtk_widget_get_visible((*app).left_vbox) == FALSE {
        gtk::gtk_widget_set_visible((*app).left_vbox, TRUE);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    let base = CStr::from_ptr((*app).base_dir).to_bytes();
    let p = CStr::from_ptr(path).to_bytes();
    let n = base.len();
    let sep = |c: u8| c == b'/' || c == b'\\';
    let inside = p.starts_with(base) && n > 0 && (p.get(n).is_some_and(|&c| sep(c)) || sep(base[n - 1]));
    if !inside {
        navigate_to_path(app, path);
        return;
    }
    // Expand every folder between the root and the entry
    let mut dir = gffi::g_path_get_dirname(path);
    while !(*app).expanded_paths.is_null() && {
        let d = CStr::from_ptr(dir).to_bytes();
        d.len() > n && d.starts_with(base)
    } {
        gffi::g_hash_table_add((*app).expanded_paths, gffi::g_strdup(dir).cast());
        let up = gffi::g_path_get_dirname(dir);
        gffi::g_free(dir.cast());
        dir = up;
    }
    gffi::g_free(dir.cast());
    // Unlike a plain refresh, the revealed entry is previewed
    start_async_dir_scan(app, (*app).base_dir, path, null(), false, true, false);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Drop the directory and git scans in progress (their rows are being put
/// aside)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn cancel_listing_scans(app: *mut AppData) {
    if !(*app).dir_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).dir_cancellable);
        gobject::g_object_unref((*app).dir_cancellable.cast());
        (*app).dir_cancellable = null_mut();
    }
    (*app).dir_scan_pending = FALSE;
    cancel_git_status_scan(app);
}

/// Re-read the files view in a worker thread and rebuild the rows only if
/// the directory changed, keeping the selection (rows restored by a
/// workspace switch)
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn check_listing(app: *mut AppData) {
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_FILES || (*app).base_dir.is_null() {
        return;
    }
    start_async_dir_scan(app, (*app).base_dir, null(), null(), true, false, false);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn refresh_listing(app: *mut AppData) {
    let row = tree_nav_selected(app);
    let cur_path = if row.is_null() { null_mut() } else { gffi::g_strdup((*row).path) };
    refresh_listing_with_path(app, cur_path);
    gffi::g_free(cur_path.cast());
}

/// Toggle visibility of hidden files (dot-prefixed)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn toggle_hidden_files(app: *mut AppData) {
    (*app).show_hidden = ((*app).show_hidden == FALSE) as Gboolean;
    refresh_listing(app);
}

/// Cycle sort mode: name -> date -> size -> extension
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn cycle_sort_mode(app: *mut AppData) {
    (*app).sort_mode = ((*app).sort_mode + 1) % SORT_COUNT;
    refresh_listing(app);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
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
    let row = tree_nav_selected(app);
    if row.is_null() {
        return;
    }
    if type_is(row, &[c"note", c"notebook", c"trash", c"trash_note", c"buffer"]) {
        notes_activate_selected(app);
    } else if type_is(row, &[c"bookmark", c"bm_folder"]) {
        bookmarks_activate_selected(app);
    } else if type_is(row, &[c"remote"]) || (*app).sidebar_view == SIDEBAR_VIEW_REMOTE {
        remote_activate_selected(app);
    } else if type_is(row, &[c"game", c"game_folder"]) || (*app).sidebar_view == SIDEBAR_VIEW_GAMES {
        if type_is(row, &[c"game_folder"]) {
            explorer_tree_toggle_expanded((*app).tree, row);
        } else {
            games_activate_selected(app);
        }
    } else if type_is(row, &[c"dir"]) || archive_tree_row_is_archive(row) != FALSE || type_is(row, &[c"arc_dir"]) {
        explorer_tree_toggle_expanded((*app).tree, row);
    } else if type_is(row, &[c"arc_file"]) {
        let cached = archive_tree_resolve(app, row);
        if !cached.is_null() {
            let name = gffi::g_strdup((*row).name);
            editor_open_file(app, name, cached);
            gffi::g_free(name.cast());
            gffi::g_free(cached.cast());
        }
    } else if type_is(row, &[c"file"]) && *(*row).path != 0 {
        let kind = if same((*row).path, preview_state_path(app)) {
            preview_state_kind(app)
        } else {
            file_kind_of_path(crate::glib::cstr((*row).path).unwrap_or_default(), crate::glib::cstr((*row).name).unwrap_or_default())
        };
        if kind == FILE_KIND_VIDEO {
            // A tab of its own, moved like an editor tab (Space plays it in the preview)
            let name = gffi::g_strdup((*row).name);
            let full = gffi::g_strdup((*row).path);
            video_tab_open(app, name, full);
            gffi::g_free(name.cast());
            gffi::g_free(full.cast());
        } else if file_kind_is_media(kind) {
            if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == FALSE {
                app_layout_begin(app);
                gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
                app_emit(app, APP_EVENT_CHROME_CHANGED);
                app_emit(app, APP_EVENT_LAYOUT_REBUILT);
            }
            if !(*app).notebook.is_null() {
                gtk::gtk_notebook_set_current_page((*app).notebook.cast(), 0);
            }
        } else {
            let name = gffi::g_strdup((*row).name); // the row may go away while opening
            let full = gffi::g_strdup((*row).path);
            editor_open_file(app, name, full);
            gffi::g_free(name.cast());
            gffi::g_free(full.cast());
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
unsafe fn run_file_action(app: *mut AppData, action: unsafe extern "C" fn(*mut AppData) -> *mut c_char) {
    let select = action(app);
    if !select.is_null() {
        refresh_listing_with_path(app, select);
        gffi::g_free(select.cast());
    }
}

/// a: a new file in the files view
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn create_new_file_in_tree(app: *mut AppData) {
    run_file_action(app, file_action_new_file);
}

/// Shift+A: a new folder in the files view
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn create_new_folder_in_tree(app: *mut AppData) {
    run_file_action(app, file_action_new_folder);
}

/// F2 / r: rename the entry selected
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn rename_selected_in_tree(app: *mut AppData) {
    run_file_action(app, file_action_rename_selected);
}

/// d / Delete: trash the entry selected
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn trash_selected_in_tree(app: *mut AppData) {
    run_file_action(app, file_action_trash_selected);
}

/// Shift+H / Shift+L, mouse back / forward, the top bar arrows: the folder
/// shown steps before / after
unsafe fn walk_history(app: *mut AppData, back: bool, steps: c_uint) {
    let dir = if steps > 1 {
        nav_history_go(app, back, steps)
    } else if back {
        nav_history_back(app)
    } else {
        nav_history_forward(app)
    };
    let dir = dir.map_or(null_mut(), |d| crate::glib::strdup(&d));
    if dir.is_null() {
        // English, as the C has them (not marked for translation)
        let text = if steps > 1 {
            c"That folder no longer exists"
        } else if back {
            c"No earlier folder"
        } else {
            c"No later folder"
        };
        app_notice(app, text.as_ptr(), FALSE);
        return; // the view shown stays
    }
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    // The entry selected when the folder was left; else, coming back to a
    // folder from one of its subfolders, that subfolder
    let mut select = nav_history_selection(app, crate::glib::cstr(dir)).map_or(null_mut(), |s| crate::glib::strdup(&s));
    let parent = gffi::g_path_get_dirname((*app).base_dir);
    if select.is_null() && same(parent, dir) {
        select = gffi::g_path_get_basename((*app).base_dir);
    }
    reload_directory_with_selection(app, dir, select);
    gffi::g_free(select.cast());
    gffi::g_free(parent.cast());
    gffi::g_free(dir.cast());
}

/// Shift+H (mouse back): the folder shown before in this workspace
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_back_directory(app: *mut AppData) {
    walk_history(app, true, 1);
}

/// Shift+L (mouse forward): the folder shown after in this workspace
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_forward_directory(app: *mut AppData) {
    walk_history(app, false, 1);
}

/// Several folders back / forward at once (the top bar history menu)
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_history_directory(app: *mut AppData, back: Gboolean, steps: c_uint) {
    if steps > 0 {
        walk_history(app, back != FALSE, steps);
    }
}

/// u / Undo in the status bar: undo the last trash or rename
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn undo_last_file_move(app: *mut AppData) {
    run_file_action(app, file_moves_undo);
}

/// Backspace / Alt+Up: parent directory, or back to the files view from
/// the other views
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn go_to_parent_directory(app: *mut AppData) {
    if explorer_set_view(app, SIDEBAR_VIEW_FILES) != FALSE {
        refresh_listing(app);
        return;
    }
    let parent = gffi::g_path_get_dirname((*app).base_dir);
    if !same(parent, (*app).base_dir) {
        // Remember directory left to highlight it again in parent
        let came_from = gffi::g_path_get_basename((*app).base_dir);
        reload_directory_with_selection(app, parent, came_from);
        gffi::g_free(came_from.cast());
    }
    gffi::g_free(parent.cast());
}
