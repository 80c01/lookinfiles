//! The files view's navigation and actions (explorer/file_list.rs):
//! entering a folder, the parent, the history, revealing a path, the
//! refreshes, the views toggled, Enter on a row, the file actions. The
//! listing itself is in file_list.rs.

#![forbid(unsafe_code)]

use crate::core::app_events::APP_EVENT_LAYOUT_REBUILT;
use crate::core::app_events::{app_emit, app_layout_begin, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::App;
use crate::core::file_types::{file_kind_is_media, file_kind_of_path};
use crate::core::vfs::vfs_file_test;
use crate::editor::editor::editor_open;
use crate::explorer::archive_tree::{archive_tree_is_archive, archive_tree_resolve};
use crate::explorer::bookmarks::bookmarks_refresh;
use crate::explorer::bookmarks_menu::bookmarks_activate_selected;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_actions::{
    file_action_new_file, file_action_new_folder, file_action_rename_selected, file_action_trash_selected,
};
use crate::explorer::file_list::{
    cancel_git_status_scan, start_async_dir_scan, toggle_sidebar_view, SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES,
    SIDEBAR_VIEW_GAMES, SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE,
};
use crate::explorer::file_moves::file_moves_undo;
use crate::explorer::fs_watch::{fs_watch_forget_dir_changes, monitor_directory, watch_file};
use crate::explorer::nav_history::{
    nav_history_back, nav_history_folder_changed, nav_history_forward, nav_history_go, nav_history_selection,
};
use crate::explorer::remote::remote_refresh;
use crate::explorer::remote_menu::remote_activate_selected;
use crate::explorer::tree_nav::cancel_dir_scan;
use crate::explorer::tree_nav::{explorer_set_view, tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use crate::games::games::{games_activate_selected, games_refresh};
use crate::glib::{self as g, Gboolean, FALSE};
use crate::media::audio::audio_preview_stop;
use crate::media::video::video_preview_stop;
use crate::media::video_tab::video_tab_open;
use crate::notes::notes::notes_refresh;
use crate::notes::notes_actions::notes_activate_selected;
use crate::preview::preview_state::{self, preview_state_kind};
use crate::search::search::{search_clear_explorer, search_forget_viewer_match};
use crate::theme::text_style::{view_monospace, view_text_padding};
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};

/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
use crate::core::app_types::SORT_COUNT;
use crate::core::file_types::FILE_KIND_VIDEO;

/// The type of row is one of types
fn type_is(row: &RowObj, types: &[&str]) -> bool {
    types.iter().any(|t| row.is(t))
}

fn reload_directory_with_selection(app: App, new_dir: &[u8], select_name: Option<&[u8]>) {
    if !vfs_file_test(new_dir, FILE_TEST_IS_DIR) {
        return;
    }
    if let Some(cancellable) = app.preview_cancellable.take() {
        cancellable.cancel();
    }

    // A copy: new_dir may be app->base_dir (or a string the reload frees,
    // such as a row's path), which is freed below before the scan reads it
    let new_dir = new_dir.to_vec();
    let old_dir = app.base_dir.get();
    app.base_dir.set(Some(&g::canonicalize_filename(&new_dir, None)));
    if !app.switching_ws.get() {
        let sel = tree_nav_selected_row(app).map(|r| r.path_bytes());
        nav_history_folder_changed(app, old_dir.as_deref(), app.base_dir.get().as_deref(), sel.as_deref());
    }
    app.dir_scan_pending.set(true);
    if !app.switching_ws.get() && app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
        if let Some(ws) = app.workspaces.get(app.current_ws.get() as usize) {
            ws.selected_path.clear();
        }
    }

    // Clear prior search term
    search_clear_explorer(app);

    // Reset expanded paths when changing root directory
    app.expanded_paths.borrow_mut().clear();

    app_emit(app, APP_EVENT_CHROME_CHANGED);

    // Clear right pane
    audio_preview_stop(app);
    video_preview_stop(app);
    if let Some(stack) = app.preview_stack.get().and_downcast::<gtk4::Stack>() {
        stack.set_visible_child_name("text");
    }
    if let Some(view) = app.text_view.get().and_downcast::<gtk4::TextView>() {
        view.set_wrap_mode(gtk4::WrapMode::None);
        view_text_padding(&view);
        view_monospace(&view, false);
    }
    if let Some(buffer) = app.buffer.get() {
        buffer.set_text("");
    }
    search_forget_viewer_match(app);

    // Stop monitoring previous viewed file
    preview_state::set_file(app, None, None);
    app.file_dirty.set(false);
    fs_watch_forget_dir_changes(app);
    watch_file(app, None);
    monitor_directory(app);

    // Scan directory asynchronously off the UI thread
    start_async_dir_scan(app, &new_dir, None, select_name, false, false, false);
}

/// Navigate to a new directory (Enter / Backspace)
pub fn reload_directory(app: App, new_dir: &[u8]) {
    reload_directory_with_selection(app, new_dir, None);
}

/// Open a location: enter a directory, or enter a file's directory and
/// select the file
pub fn navigate_to_path(app: App, path: &[u8]) {
    if vfs_file_test(path, FILE_TEST_IS_DIR) {
        reload_directory_with_selection(app, path, None);
        return;
    }
    reload_directory_with_selection(app, &g::dirname(path), Some(g::basename(path)));
}

/// Refresh the list while preserving selected entry and open expansions
pub fn refresh_listing_with_path(app: App, select_path: Option<&[u8]>) {
    match app.sidebar_view.get() {
        // Bookmarks live in memory: rebuild synchronously, keeping the selected item
        SIDEBAR_VIEW_BOOKMARKS => bookmarks_refresh(app),
        // Notes live in memory & manifest: rebuild synchronously, keeping selected item
        SIDEBAR_VIEW_NOTES => notes_refresh(app),
        // Remote machines live in memory & config: rebuild synchronously
        SIDEBAR_VIEW_REMOTE => remote_refresh(app),
        SIDEBAR_VIEW_GAMES => games_refresh(app),
        _ => {
            start_async_dir_scan(
                app,
                app.base_dir.get().as_deref().unwrap_or_default(),
                select_path,
                None,
                false,
                false,
                false,
            );
            app_emit(app, APP_EVENT_CHROME_CHANGED);
        }
    }
}

/// Show path in the files view and select it: its folders are expanded
/// when it is under the current directory, else its folder becomes the root
pub fn reveal_path_in_tree(app: App, path: &[u8]) {
    if !app.base_dir.is_set() {
        return;
    }
    if let Some(left) = app.left_vbox.get().filter(|w| !w.get_visible()) {
        left.set_visible(true);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    let base = app.base_dir.get().unwrap_or_default();
    let base = base.as_slice();
    let n = base.len();
    let sep = |c: u8| c == b'/' || c == b'\\';
    let inside = path.starts_with(base) && n > 0 && (path.get(n).is_some_and(|&c| sep(c)) || sep(base[n - 1]));
    if !inside {
        navigate_to_path(app, path);
        return;
    }
    // Expand every folder between the root and the entry
    let mut dir = g::dirname(path);
    while dir.len() > n && dir.starts_with(base) {
        app.expanded_paths.borrow_mut().insert(dir.clone());
        dir = g::dirname(&dir);
    }
    // Unlike a plain refresh, the revealed entry is previewed
    start_async_dir_scan(app, base, Some(path), None, false, true, false);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Drop the directory and git scans in progress (their rows are being put
/// aside)
pub fn cancel_listing_scans(app: App) {
    cancel_dir_scan(app);
    app.dir_scan_pending.set(false);
    cancel_git_status_scan(app);
}

/// Re-read the files view in a worker thread and rebuild the rows only if
/// the directory changed, keeping the selection (rows restored by a
/// workspace switch)
pub fn check_listing(app: App) {
    if app.sidebar_view.get() != SIDEBAR_VIEW_FILES || !app.base_dir.is_set() {
        return;
    }
    start_async_dir_scan(app, &app.base_dir.get().unwrap_or_default(), None, None, true, false, false);
}

/// Refresh the list, its selection kept
pub fn refresh_listing(app: App) {
    let cur_path = tree_nav_selected_row(app).map(|r| r.path_bytes());
    refresh_listing_with_path(app, cur_path.as_deref());
}

/// Toggle visibility of hidden files (dot-prefixed)
pub fn toggle_hidden_files(app: App) {
    app.show_hidden.set(!app.show_hidden.get());
    refresh_listing(app);
}

/// Cycle sort mode: name -> date -> size -> extension
pub fn cycle_sort_mode(app: App) {
    app.sort_mode.set((app.sort_mode.get() + 1) % SORT_COUNT);
    refresh_listing(app);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

pub fn toggle_bookmarks_view(app: App) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_BOOKMARKS);
}

pub fn toggle_notes_view(app: App) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_NOTES);
}

pub fn toggle_remote_view(app: App) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_REMOTE);
}

pub fn toggle_games_view(app: App) {
    toggle_sidebar_view(app, SIDEBAR_VIEW_GAMES);
}

/// Enter / double-click on a list entry: toggle directory expand/collapse
/// or open editor tab
pub fn activate_selected_entry(app: App) {
    let Some(tree) = tree_nav_tree(app) else { return };
    let Some(row) = tree.selected() else { return };
    let view = app.sidebar_view.get();
    if type_is(&row, &["note", "notebook", "trash", "trash_note", "buffer"]) {
        notes_activate_selected(app);
    } else if type_is(&row, &["bookmark", "bm_folder"]) {
        bookmarks_activate_selected(app);
    } else if row.is("remote") || view == SIDEBAR_VIEW_REMOTE {
        remote_activate_selected(app);
    } else if type_is(&row, &["game", "game_folder"]) || view == SIDEBAR_VIEW_GAMES {
        games_activate_selected(app); // opens or closes a folder
    } else if type_is(&row, &["dir", "arc_dir"]) || archive_tree_is_archive(&row) {
        tree.toggle_expanded(&row);
    } else if row.is("arc_file") {
        if let Some(cached) = archive_tree_resolve(app, &row) {
            editor_open(app, &row.name_bytes(), &cached);
        }
    } else if row.is("file") && !row.path_is("") {
        activate_file(app, &row.name_bytes(), &row.path_bytes());
    }
}

/// Enter on a file: a video tab, the preview (other media) or the editor
fn activate_file(app: App, name: &[u8], path: &[u8]) {
    let previewed = preview_state::is_path(app, path);
    let kind = if previewed { preview_state_kind(app) } else { file_kind_of_path(path, name) };
    if kind == FILE_KIND_VIDEO {
        // A tab of its own, moved like an editor tab (Space plays it in the preview)
        video_tab_open(app, name, path);
    } else if file_kind_is_media(kind) {
        if let Some(viewer) = app.viewer_box.get().filter(|v| !v.get_visible()) {
            app_layout_begin(app);
            viewer.set_visible(true);
            app_emit(app, APP_EVENT_CHROME_CHANGED);
            app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        }
        if let Some(notebook) = app.notebook.get().and_downcast::<gtk4::Notebook>() {
            notebook.set_current_page(Some(0));
        }
    } else {
        editor_open(app, name, path);
    }
}

/// explorer_tree "row-activated" (double click): same action as Enter
pub fn on_row_activated(app: App, row: &RowObj) {
    if tree_nav_selected_row(app).as_ref() != Some(row) {
        tree_nav_select(app, row);
    }
    activate_selected_entry(app);
}

/// Run a file action, then refresh the tree selecting what it returned
fn run_file_action(app: App, action: fn(App) -> Option<Vec<u8>>) {
    if let Some(select) = action(app) {
        refresh_listing_with_path(app, Some(&select));
    }
}

/// a: a new file in the files view
pub fn create_new_file_in_tree(app: App) {
    run_file_action(app, file_action_new_file);
}

/// Shift+A: a new folder in the files view
pub fn create_new_folder_in_tree(app: App) {
    run_file_action(app, file_action_new_folder);
}

/// F2 / r: rename the entry selected
pub fn rename_selected_in_tree(app: App) {
    run_file_action(app, file_action_rename_selected);
}

/// d / Delete: trash the entry selected
pub fn trash_selected_in_tree(app: App) {
    run_file_action(app, file_action_trash_selected);
}

/// Shift+H / Shift+L, mouse back / forward, the top bar arrows: the folder
/// shown steps before / after
fn walk_history(app: App, back: bool, steps: c_uint) {
    let dir = if steps > 1 {
        nav_history_go(app, back, steps)
    } else if back {
        nav_history_back(app)
    } else {
        nav_history_forward(app)
    };
    let Some(dir) = dir else {
        // English, as the C has them (not marked for translation)
        let text: &[u8] = if steps > 1 {
            b"That folder no longer exists"
        } else if back {
            b"No earlier folder"
        } else {
            b"No later folder"
        };
        notice(app, Some(text), false);
        return; // the view shown stays
    };
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    // The entry selected when the folder was left; else, coming back to a
    // folder from one of its subfolders, that subfolder
    let base = app.base_dir.get().unwrap_or_default();
    let select = nav_history_selection(app, Some(dir.as_slice()))
        .or_else(|| (g::dirname(&base) == dir).then(|| g::basename(&base).to_vec()));
    reload_directory_with_selection(app, &dir, select.as_deref());
}

/// Shift+H (mouse back): the folder shown before in this workspace
pub fn go_back_directory(app: App) {
    walk_history(app, true, 1);
}

/// Shift+L (mouse forward): the folder shown after in this workspace
pub fn go_forward_directory(app: App) {
    walk_history(app, false, 1);
}

/// Several folders back / forward at once (the top bar history menu)
pub fn go_history_directory(app: App, back: Gboolean, steps: c_uint) {
    if steps > 0 {
        walk_history(app, back != FALSE, steps);
    }
}

/// u / Undo in the status bar: undo the last trash or rename
pub fn undo_last_file_move(app: App) {
    run_file_action(app, file_moves_undo);
}

/// Backspace / Alt+Up: parent directory, or back to the files view from
/// the other views
pub fn go_to_parent_directory(app: App) {
    {
        if explorer_set_view(app, SIDEBAR_VIEW_FILES) != FALSE {
            refresh_listing(app);
            return;
        }
        let Some(base) = app.base_dir.get() else { return };
        let parent = g::dirname(&base);
        if parent != base {
            // Remember directory left to highlight it again in parent
            reload_directory_with_selection(app, &parent, Some(g::basename(&base)));
        }
    }
}
