//! Keys of the explorer panel (explorer/explorer_keys.rs): navigation of
//! the global mode (nav_keys.rs), then the view actions (a, d, r, o...),
//! the same in every mode.

use crate::search::deep_search_tab::deep_search_tab_show;
use crate::editor::editor::editor_open_dedicated;
use crate::chrome::help::toggle_help_panel;
use crate::media::video::{video_preview_seek_key, video_preview_toggle_play};
use crate::media::audio::audio_preview_toggle_play;
use crate::preview::preview_state::{preview_state_kind, preview_state_name, preview_state_path, preview_state_raw,
                                 preview_state_set_raw};
use crate::search::search::{do_search, show_search};
use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL,
                              APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::AppData;
use crate::core::file_types::{file_kind_is_renderable, file_kind_is_text, file_kind_of_path};
use crate::core::vfs::vfs_file_test;
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::explorer::archive_tree::archive_tree_row_is_archive;
use crate::explorer::bookmarks::{bookmarks_add_from_context, bookmarks_toggle_sort};
use crate::explorer::bookmarks_menu::{bookmarks_activate_selected, bookmarks_handle_key};
use crate::explorer::explorer_row::{explorer_row_child, explorer_row_get_parent, explorer_row_is,
                                    explorer_row_n_children, ExplorerRow};
use crate::explorer::explorer_tree::{explorer_tree_is_expanded, explorer_tree_set_expanded,
                                     explorer_tree_toggle_expanded};
use crate::explorer::file_list_nav::{
    activate_selected_entry, create_new_file_in_tree, create_new_folder_in_tree, cycle_sort_mode, go_back_directory,
    go_forward_directory, go_to_parent_directory, reload_directory, rename_selected_in_tree, toggle_bookmarks_view, toggle_hidden_files,
    toggle_notes_view, trash_selected_in_tree, undo_last_file_move,
};
use crate::explorer::nav_keys::{self as nav, nav_keys_lookup};
use crate::explorer::remote_menu::remote_handle_key;
use crate::explorer::tree_nav::{
    bottom_selected_row, center_selected_row, page_down_rows, page_up_rows, select_first_row, select_last_row,
    select_next_row, select_prev_row, select_row, top_selected_row, tree_nav_selected,
};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::media::image_preview::image_preview_zoom_key;
use crate::notes::notes::notes_handle_key;
use crate::notes::notes_actions::{notes_edit_selected, notes_toggle_sort};
use crate::widgets::focus_route::focus_route_step_tab;
use crate::widgets::panels::{app_nav_style, toggle_fullscreen};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;

use crate::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_NOTES};
use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_VIDEO};
/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
/// GDK modifiers
use gtk4::gdk::ffi::GDK_CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK;
/// GDK keys
const KEY_SPACE: c_uint = 0x020;
const KEY_QUESTION: c_uint = 0x03f;
const KEY_A_UPPER: c_uint = 0x041;
const KEY_D_UPPER: c_uint = 0x044;
const KEY_F_UPPER: c_uint = 0x046;
const KEY_H_UPPER: c_uint = 0x048;
const KEY_I_UPPER: c_uint = 0x049;
const KEY_L_UPPER: c_uint = 0x04c;
const KEY_M_UPPER: c_uint = 0x04d;
const KEY_P_UPPER: c_uint = 0x050;
const KEY_R_UPPER: c_uint = 0x052;
const KEY_S_UPPER: c_uint = 0x053;
const KEY_U_UPPER: c_uint = 0x055;
const KEY_A: c_uint = gtk4::gdk::ffi::GDK_KEY_a as c_uint;
const KEY_D: c_uint = gtk4::gdk::ffi::GDK_KEY_d as c_uint;
const KEY_E: c_uint = gtk4::gdk::ffi::GDK_KEY_e as c_uint;
const KEY_F: c_uint = gtk4::gdk::ffi::GDK_KEY_f as c_uint;
const KEY_I: c_uint = gtk4::gdk::ffi::GDK_KEY_i as c_uint;
const KEY_M: c_uint = gtk4::gdk::ffi::GDK_KEY_m as c_uint;
const KEY_O: c_uint = gtk4::gdk::ffi::GDK_KEY_o as c_uint;
const KEY_P: c_uint = gtk4::gdk::ffi::GDK_KEY_p as c_uint;
const KEY_R: c_uint = gtk4::gdk::ffi::GDK_KEY_r as c_uint;
const KEY_U: c_uint = gtk4::gdk::ffi::GDK_KEY_u as c_uint;
const KEY_BACKSPACE: c_uint = 0xff08;
const KEY_RETURN: c_uint = 0xff0d;
const KEY_ESCAPE: c_uint = 0xff1b;
const KEY_UP: c_uint = 0xff52;
const KEY_KP_ENTER: c_uint = 0xff8d;
const KEY_KP_UP: c_uint = 0xff97;
const KEY_KP_DELETE: c_uint = 0xff9f;
const KEY_F2: c_uint = gtk4::gdk::ffi::GDK_KEY_F2 as c_uint;
const KEY_DELETE: c_uint = 0xffff;
const KEY_ISO_ENTER: c_uint = 0xfe34;

type Row = *mut ExplorerRow;

unsafe fn is(row: Row, type_: &CStr) -> bool {
    explorer_row_is(row, type_.as_ptr()) != FALSE
}

/// Rows with children the arrow keys and space expand: directories,
/// bookmark folders, notebooks, the notes trash, remote folders and game folders
unsafe fn is_container_row(row: Row) -> bool {
    is(row, c"dir") || is(row, c"bm_folder") || is(row, c"notebook") || is(row, c"trash") || is(row, c"remote_folder")
        || archive_tree_row_is_archive(row) != FALSE || is(row, c"arc_dir") || is(row, c"game_folder")
}

/// Files view (not bookmarks / notes / remote)
unsafe fn is_files_view(app: *mut AppData) -> bool {
    (*app).sidebar_view == SIDEBAR_VIEW_FILES
}

/// The selected row is a file the editor takes (text, not media or binary)
unsafe fn selected_is_text_file(app: *mut AppData) -> bool {
    let row = tree_nav_selected(app);
    if !is(row, c"file") {
        return false;
    }
    let kind = if gffi::g_strcmp0((*row).path, preview_state_path(app)) == 0 {
        preview_state_kind(app)
    } else {
        file_kind_of_path(crate::glib::cstr((*row).path).unwrap_or_default(), crate::glib::cstr((*row).name).unwrap_or_default())
    };
    file_kind_is_text(kind)
}

/// The selected folder, the selected file's folder, else the folder shown;
/// NULL when it is no folder. Free with g_free().
unsafe fn selected_folder(app: *mut AppData) -> *mut c_char {
    let row = tree_nav_selected(app);
    let mut path: *mut c_char = if is(row, c"dir") && *(*row).path != 0 {
        gffi::g_strdup((*row).path)
    } else if is(row, c"file") && *(*row).path != 0 {
        gffi::g_path_get_dirname((*row).path)
    } else if !(*app).base_dir.is_null() {
        gffi::g_strdup((*app).base_dir)
    } else {
        null_mut()
    };
    if !path.is_null() && !vfs_file_test(crate::glib::cstr(path).unwrap_or_default(), FILE_TEST_IS_DIR) {
        gffi::g_free(path.cast());
        path = null_mut();
    }
    path
}

/// Shift+S: the disk usage of the selected folder
unsafe fn show_disk_usage(app: *mut AppData) {
    let path = selected_folder(app);
    if !path.is_null() {
        disk_usage_tab_show(app, path);
    }
    gffi::g_free(path.cast());
}

/// Shift+F: a deep search in the selected folder
unsafe fn show_deep_search(app: *mut AppData) {
    let path = selected_folder(app);
    if !path.is_null() {
        deep_search_tab_show(app, path);
    }
    gffi::g_free(path.cast());
}

/// Right / l / C-f: open a bookmark, expand a folder or step into its first child
unsafe fn step_forward(app: *mut AppData) {
    let row = tree_nav_selected(app);
    if is(row, c"bookmark") {
        bookmarks_activate_selected(app);
    } else if is_container_row(row) {
        if explorer_tree_is_expanded((*app).tree, row) == FALSE {
            explorer_tree_set_expanded((*app).tree, row, TRUE);
        } else if explorer_row_n_children(row) > 0 {
            select_row(app, explorer_row_child(row, 0));
        }
    }
}

/// Left / h / C-b: collapse a folder or jump to the parent row
unsafe fn step_backward(app: *mut AppData) {
    let row = tree_nav_selected(app);
    if is_container_row(row) && explorer_tree_is_expanded((*app).tree, row) != FALSE {
        explorer_tree_set_expanded((*app).tree, row, FALSE);
    } else if !row.is_null() && !explorer_row_get_parent(row).is_null() {
        select_row(app, explorer_row_get_parent(row));
    }
}

/// Vim t / Emacs C-o: edit the selected file in the dedicated editor panel
unsafe fn open_selected_dedicated(app: *mut AppData, focus_editor: bool) {
    let row = tree_nav_selected(app);
    if !is(row, c"file") || (*row).path.is_null() || *(*row).path == 0 {
        return;
    }
    let name = gffi::g_strdup((*row).name); // the row may go away while opening
    let full = gffi::g_strdup((*row).path);
    editor_open_dedicated(app, name, full, if focus_editor { null_mut() } else { (*app).tree_view });
    gffi::g_free(name.cast());
    gffi::g_free(full.cast());
}

unsafe fn run_nav(app: *mut AppData, action: c_int) {
    match action {
        nav::DOWN => select_next_row(app),
        nav::UP => select_prev_row(app),
        nav::FORWARD => step_forward(app),
        nav::BACKWARD => step_backward(app),
        nav::FIRST => select_first_row(app),
        nav::LAST => select_last_row(app),
        nav::PAGE_DOWN => page_down_rows(app),
        nav::PAGE_UP => page_up_rows(app),
        nav::CENTER => center_selected_row(app),
        nav::TOP => top_selected_row(app),
        nav::BOTTOM => bottom_selected_row(app),
        nav::RECENTER => {
            // Emacs C-l: center, top, bottom in turn
            match (*app).nav_recenter_step {
                1 => top_selected_row(app),
                2 => bottom_selected_row(app),
                _ => center_selected_row(app),
            }
            (*app).nav_recenter_step = ((*app).nav_recenter_step + 1) % 3;
        }
        nav::SEARCH => show_search(app, FALSE, FALSE),
        nav::SEARCH_BACKWARD => show_search(app, FALSE, TRUE),
        nav::SEARCH_NEXT => do_search(app, 1),
        nav::SEARCH_PREV => do_search(app, -1),
        nav::PANEL_NEXT => app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
        nav::PANEL_PREV => app_emit(app, APP_EVENT_FOCUS_PREV_PANEL),
        nav::TAB_CLOSE => app_emit(app, APP_EVENT_CLOSE_TAB),
        nav::OPEN_DEDICATED => open_selected_dedicated(app, true),
        nav::DISPLAY_DEDICATED => open_selected_dedicated(app, false),
        // The tabs of the preview notebook; the explorer keeps the focus
        nav::TAB_NEXT => {
            focus_route_step_tab(app, (*app).notebook.cast(), 1, FALSE);
        }
        nav::TAB_PREV => {
            focus_route_step_tab(app, (*app).notebook.cast(), -1, FALSE);
        }
        _ => {} // NAV_PENDING, NAV_CANCEL
    }
    if action != nav::RECENTER {
        (*app).nav_recenter_step = 0;
    }
}

/// Video or audio preview shown: play / pause it
unsafe fn toggle_media(app: *mut AppData) -> bool {
    if preview_state_name(app).is_null() || preview_state_raw(app) != FALSE {
        return false;
    }
    if preview_state_kind(app) == FILE_KIND_VIDEO {
        video_preview_toggle_play(app);
        return true;
    }
    if preview_state_kind(app) == FILE_KIND_AUDIO {
        audio_preview_toggle_play(app);
        return true;
    }
    false
}

/// Keys that are not navigation: view actions, the same in every mode
unsafe fn handle_action_key(app: *mut AppData, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & GDK_CONTROL_MASK != 0;
    let alt = state & GDK_ALT_MASK != 0;
    match keyval {
        KEY_SPACE => {
            let row = tree_nav_selected(app);
            if is_container_row(row) {
                explorer_tree_toggle_expanded((*app).tree, row);
            } else if !row.is_null() {
                toggle_media(app);
            }
            true
        }
        KEY_P | KEY_P_UPPER => toggle_media(app),
        // Enter selected directory or open editor tab
        KEY_RETURN | KEY_KP_ENTER | KEY_ISO_ENTER => {
            if ctrl {
                // Ctrl+Enter: enter directory as root
                let row = tree_nav_selected(app);
                if is(row, c"dir") {
                    let full = gffi::g_strdup((*row).path); // the reload clears the tree
                    reload_directory(app, full);
                    gffi::g_free(full.cast());
                }
            } else {
                activate_selected_entry(app);
            }
            true
        }
        KEY_BACKSPACE => {
            go_to_parent_directory(app);
            true
        }
        // Alt+Up: parent directory (plain Up is a navigation key)
        KEY_UP | KEY_KP_UP => {
            if alt && !ctrl {
                go_to_parent_directory(app);
                return true;
            }
            false
        }
        // Shift+H / Shift+L: folder shown before / after (files view)
        KEY_H_UPPER | KEY_L_UPPER => {
            if is_files_view(app) && !ctrl && !alt {
                if keyval == KEY_H_UPPER {
                    go_back_directory(app);
                } else {
                    go_forward_directory(app);
                }
                return true;
            }
            false
        }
        // ?: toggle internal keybindings help panel
        KEY_QUESTION => {
            if ctrl {
                return false;
            }
            toggle_help_panel(app);
            true
        }
        // Toggle hidden files (files view only)
        KEY_I_UPPER | KEY_I => {
            if is_files_view(app) {
                toggle_hidden_files(app);
            }
            true
        }
        // Cycle the sort of the current view
        KEY_O => {
            if (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS {
                bookmarks_toggle_sort(app);
            } else if (*app).sidebar_view == SIDEBAR_VIEW_NOTES {
                notes_toggle_sort(app);
            } else if is_files_view(app) {
                cycle_sort_mode(app); // name -> date -> size -> ext
            }
            true
        }
        // Ctrl+D: bookmark selected entry; d: move selected file to trash
        KEY_D | KEY_D_UPPER => {
            if ctrl {
                bookmarks_add_from_context(app);
                return true;
            }
            if keyval == KEY_D && is_files_view(app) {
                trash_selected_in_tree(app);
                return true;
            }
            false
        }
        // Delete: move selected file or folder to trash
        KEY_DELETE | KEY_KP_DELETE => {
            if is_files_view(app) {
                trash_selected_in_tree(app);
                return true;
            }
            false
        }
        // Ctrl+A: switch files / bookmarks views; a / Shift+A: new file / folder
        KEY_A | KEY_A_UPPER => {
            if ctrl {
                toggle_bookmarks_view(app);
                return true;
            }
            if is_files_view(app) {
                if keyval == KEY_A_UPPER {
                    create_new_folder_in_tree(app);
                } else {
                    create_new_file_in_tree(app);
                }
                return true;
            }
            false
        }
        // e: open the selected text file in the editor (like the preview's e)
        KEY_E => {
            if is_files_view(app) && !ctrl && selected_is_text_file(app) {
                activate_selected_entry(app);
                return true;
            }
            false
        }
        // Ctrl+U: toggle notes view in explorer panel; u: undo trash / rename
        KEY_U | KEY_U_UPPER => {
            if ctrl {
                toggle_notes_view(app);
                return true;
            }
            if keyval == KEY_U && is_files_view(app) {
                undo_last_file_move(app);
                return true;
            }
            false
        }
        // r / F2: rename the selected file (Ctrl+R / r: edit the note)
        KEY_R | KEY_R_UPPER => {
            if ctrl || (*app).sidebar_view == SIDEBAR_VIEW_NOTES {
                if (*app).sidebar_view == SIDEBAR_VIEW_NOTES {
                    notes_edit_selected(app);
                }
                return true;
            }
            if keyval == KEY_R && is_files_view(app) {
                rename_selected_in_tree(app);
                return true;
            }
            false
        }
        KEY_F2 => {
            if (*app).sidebar_view == SIDEBAR_VIEW_NOTES {
                notes_edit_selected(app);
            } else if is_files_view(app) {
                rename_selected_in_tree(app);
            }
            true
        }
        // Shift+S: disk usage of the selected folder (files view)
        KEY_S_UPPER => {
            if is_files_view(app) && !ctrl && !alt {
                show_disk_usage(app);
                return true;
            }
            false
        }
        // Shift+F: deep search in the selected folder (files view)
        KEY_F_UPPER => {
            if is_files_view(app) && !ctrl && !alt {
                show_deep_search(app);
                return true;
            }
            false
        }
        // f alone: fullscreen (Ctrl+F is a navigation key)
        KEY_F => {
            if ctrl {
                return false;
            }
            toggle_fullscreen((*app).window);
            true
        }
        KEY_M | KEY_M_UPPER => {
            if !preview_state_name(app).is_null() && file_kind_is_renderable(preview_state_kind(app)) {
                preview_state_set_raw(app, (preview_state_raw(app) == FALSE) as Gboolean);
                app_emit(app, APP_EVENT_LAYOUT_CHANGED);
                if !preview_state_path(app).is_null() {
                    app_emit(app, APP_EVENT_PREVIEW_STALE);
                }
                return true;
            }
            false
        }
        KEY_ESCAPE => {
            if !(*app).help_window.is_null() && gtk::gtk_widget_get_visible((*app).help_window) != FALSE {
                toggle_help_panel(app);
                return true;
            }
            false
        }
        _ => false,
    }
}

/// # Safety
/// `data` the application.
pub unsafe extern "C" fn on_tree_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                           _keycode: c_uint, state: c_uint, data: *mut c_void) -> Gboolean {
    let app = data.cast::<AppData>();

    // Consume trailing Return/Space immediately following secret unlock
    if (*app).game_mode_just_unlocked != FALSE {
        (*app).game_mode_just_unlocked = FALSE;
        if matches!(keyval, KEY_RETURN | KEY_KP_ENTER | KEY_ISO_ENTER | KEY_SPACE) {
            return TRUE;
        }
    }

    // Left / Right on a video shown in the preview: seek (h / l still navigate)
    if (*app).nav_prefix == nav::PREFIX_NONE
        && is(tree_nav_selected(app), c"file")
        && gffi::g_strcmp0((*tree_nav_selected(app)).path, preview_state_path(app)) == 0
        && video_preview_seek_key(app, keyval, state) != FALSE
    {
        return TRUE;
    }

    let prefix = (*app).nav_prefix;
    let mut next = nav::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app), prefix, keyval, state, Some(&mut next));

    // The key after C-x / Ctrl+W / M-g belongs to the prefix, whatever it is
    if prefix == nav::PREFIX_CTRL_X || prefix == nav::PREFIX_CTRL_W || prefix == nav::PREFIX_META_G {
        (*app).nav_prefix = next;
        run_nav(app, action);
        return TRUE;
    }

    // Bookmark manager keys (add, new folder, edit, delete, reorder)
    if bookmarks_handle_key(app, keyval, state) != FALSE {
        return TRUE;
    }

    // Notes manager keys (new note, new notebook, edit, move, delete, restore, reorder)
    if notes_handle_key(app, keyval, state) != FALSE {
        return TRUE;
    }

    // Remote manager keys (connect, terminal, add, edit, delete)
    if remote_handle_key(app, keyval, state) != FALSE {
        return TRUE;
    }

    // Zoom of the previewed image, PDF or slides (+ / - / 0)
    if state & (GDK_CONTROL_MASK | GDK_ALT_MASK) == 0 && image_preview_zoom_key(app, keyval) != FALSE {
        (*app).nav_prefix = nav::PREFIX_NONE;
        return TRUE;
    }

    (*app).nav_prefix = next;
    if action != nav::NONE {
        run_nav(app, action);
        return TRUE;
    }
    (*app).nav_recenter_step = 0;
    handle_action_key(app, keyval, state) as Gboolean
}
