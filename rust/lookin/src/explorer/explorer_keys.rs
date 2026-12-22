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
use crate::core::app_types::{AppData, app_static, App};
use crate::core::file_types::{file_kind_is_renderable, file_kind_is_text, file_kind_of_path};
use crate::core::vfs::vfs_file_test;
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::explorer::archive_tree::archive_tree_is_archive;
use crate::explorer::bookmarks::{bookmarks_add_from_context, bookmarks_toggle_sort};
use crate::explorer::bookmarks_menu::{bookmarks_activate_selected, bookmarks_handle_key};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::{
    activate_selected_entry, create_new_file_in_tree, create_new_folder_in_tree, cycle_sort_mode, go_back_directory,
    go_forward_directory, go_to_parent_directory, reload_directory, rename_selected_in_tree, toggle_bookmarks_view, toggle_hidden_files,
    toggle_notes_view, trash_selected_in_tree, undo_last_file_move,
};
use crate::explorer::nav_keys::{self as nav, nav_keys_lookup};
use crate::explorer::remote_menu::remote_handle_key;
use crate::explorer::tree_nav::{
    bottom_selected_row, center_selected_row, page_down_rows, page_up_rows, select_first_row, select_last_row,
    select_next_row, select_prev_row, top_selected_row, explorer_view, tree_nav_select, tree_nav_selected_row,
    tree_nav_tree,
};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::media::image_preview::image_preview_zoom_key;
use crate::notes::notes::notes_handle_key;
use crate::notes::notes_actions::{notes_edit_selected, notes_toggle_sort};
use crate::widgets::focus_route::focus_route_step_tab;
use crate::widgets::panels::{app_nav_style, toggle_fullscreen};
use gtk4::ffi as gtk;
use std::ffi::{c_int, c_uint, c_void};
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

/// The selected row's type is `type_`
fn selected_is(row: &Option<RowObj>, type_: &str) -> bool {
    row.as_ref().is_some_and(|r| r.is(type_))
}

/// Rows with children the arrow keys and space expand: directories,
/// bookmark folders, notebooks, the notes trash, remote folders and game folders
fn is_container_row(row: &RowObj) -> bool {
    ["dir", "bm_folder", "notebook", "trash", "remote_folder"].iter().any(|t| row.is(t))
        || archive_tree_is_archive(row) || row.is("arc_dir") || row.is("game_folder")
}

/// Files view (not bookmarks / notes / remote)
fn is_files_view(app: App) -> bool {
    explorer_view(app) == Some(SIDEBAR_VIEW_FILES)
}

/// The path of the file shown in the preview
fn previewed_path(app: App) -> Option<Vec<u8>> {
    // SAFETY: the application (step 6); the path a C string or NULL
    unsafe { crate::glib::cstr(preview_state_path(app)).map(<[u8]>::to_vec) }
}

/// The selected row is a file the editor takes (text, not media or binary)
fn selected_is_text_file(app: App) -> bool {
    let Some(row) = tree_nav_selected_row(app).filter(|r| r.is("file")) else { return false };
    let path = row.path_bytes();
    let kind = if previewed_path(app).as_deref() == Some(path.as_slice()) {
        // SAFETY: the application (step 6)
        unsafe { preview_state_kind(app) }
    } else {
        file_kind_of_path(&path, &row.name_bytes())
    };
    file_kind_is_text(kind)
}

/// The selected folder, the selected file's folder, else the folder shown;
/// None when it is no folder
fn selected_folder(app: App) -> Option<std::ffi::CString> {
    let row = tree_nav_selected_row(app);
    let path = row.as_ref().map(|r| r.path_bytes()).unwrap_or_default();
    let path = if selected_is(&row, "dir") && !path.is_empty() {
        path
    } else if selected_is(&row, "file") && !path.is_empty() {
        crate::glib::dirname(&path)
    } else {
        app.base_dir.get()?
    };
    vfs_file_test(&path, FILE_TEST_IS_DIR).then(|| crate::glib::cstring(&path))
}

/// Shift+S: the disk usage of the selected folder
fn show_disk_usage(app: App) {
    if let Some(path) = selected_folder(app) {
        // SAFETY: the application (step 6), a C string
        unsafe { disk_usage_tab_show(app.as_raw(), path.as_ptr()) };
    }
}

/// Shift+F: a deep search in the selected folder
fn show_deep_search(app: App) {
    if let Some(path) = selected_folder(app) {
        // SAFETY: the application (step 6), a C string
        unsafe { deep_search_tab_show(app.as_raw(), path.as_ptr()) };
    }
}

/// Right / l / C-f: open a bookmark, expand a folder or step into its first child
fn step_forward(app: App) {
    let (Some(tree), Some(row)) = (tree_nav_tree(app), tree_nav_selected_row(app)) else { return };
    if row.is("bookmark") {
        bookmarks_activate_selected(app);
    } else if is_container_row(&row) {
        if !tree.is_expanded(&row) {
            tree.set_expanded(&row, true);
        } else if let Some(first) = row.child(0) {
            tree_nav_select(app, &first);
        }
    }
}

/// Left / h / C-b: collapse a folder or jump to the parent row
fn step_backward(app: App) {
    let (Some(tree), Some(row)) = (tree_nav_tree(app), tree_nav_selected_row(app)) else { return };
    if is_container_row(&row) && tree.is_expanded(&row) {
        tree.set_expanded(&row, false);
    } else if let Some(parent) = row.parent() {
        tree_nav_select(app, &parent);
    }
}

/// Vim t / Emacs C-o: edit the selected file in the dedicated editor panel
fn open_selected_dedicated(app: App, focus_editor: bool) {
    let Some(row) = tree_nav_selected_row(app).filter(|r| r.is("file") && !r.path_bytes().is_empty()) else { return };
    // copies: the row may go away while opening
    let (name, full) = (crate::glib::cstring(&row.name_bytes()), crate::glib::cstring(&row.path_bytes()));
    // SAFETY: the application (step 6), C strings
    unsafe { editor_open_dedicated(app.as_raw(), name.as_ptr(), full.as_ptr(), if focus_editor { null_mut() } else { app.tree_view.ptr() }) };
}

fn run_nav(app: App, action: c_int) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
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
                match app.nav_recenter_step.get() {
                    1 => top_selected_row(app),
                    2 => bottom_selected_row(app),
                    _ => center_selected_row(app),
                }
                app.nav_recenter_step.set((app.nav_recenter_step.get() + 1) % 3);
            }
            nav::SEARCH => show_search(app.as_raw(), false, false),
            nav::SEARCH_BACKWARD => show_search(app.as_raw(), false, true),
            nav::SEARCH_NEXT => do_search(app.as_raw(), 1),
            nav::SEARCH_PREV => do_search(app.as_raw(), -1),
            nav::PANEL_NEXT => app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL),
            nav::PANEL_PREV => app_emit(app, APP_EVENT_FOCUS_PREV_PANEL),
            nav::TAB_CLOSE => app_emit(app, APP_EVENT_CLOSE_TAB),
            nav::OPEN_DEDICATED => open_selected_dedicated(app, true),
            nav::DISPLAY_DEDICATED => open_selected_dedicated(app, false),
            // The tabs of the preview notebook; the explorer keeps the focus
            nav::TAB_NEXT => {
                focus_route_step_tab(app, app.notebook.ptr().cast(), 1, FALSE);
            }
            nav::TAB_PREV => {
                focus_route_step_tab(app, app.notebook.ptr().cast(), -1, FALSE);
            }
            _ => {} // NAV_PENDING, NAV_CANCEL
        }
        if action != nav::RECENTER {
            app.nav_recenter_step.set(0);
        }
    }
}

/// Video or audio preview shown: play / pause it
fn toggle_media(app: App) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if preview_state_name(app).is_null() || preview_state_raw(app) != FALSE {
            return false;
        }
        if preview_state_kind(app) == FILE_KIND_VIDEO {
            video_preview_toggle_play(app.as_raw());
            return true;
        }
        if preview_state_kind(app) == FILE_KIND_AUDIO {
            audio_preview_toggle_play(app.as_raw());
            return true;
        }
        false
    }
}

/// Keys that are not navigation: view actions, the same in every mode
fn handle_action_key(app: App, keyval: c_uint, state: c_uint) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let ctrl = state & GDK_CONTROL_MASK != 0;
        let alt = state & GDK_ALT_MASK != 0;
        match keyval {
            KEY_SPACE => {
                match (tree_nav_tree(app), tree_nav_selected_row(app)) {
                    (Some(tree), Some(row)) if is_container_row(&row) => tree.toggle_expanded(&row),
                    (_, Some(_)) => {
                        toggle_media(app);
                    }
                    _ => {}
                }
                true
            }
            KEY_P | KEY_P_UPPER => toggle_media(app),
            // Enter selected directory or open editor tab
            KEY_RETURN | KEY_KP_ENTER | KEY_ISO_ENTER => {
                if ctrl {
                    // Ctrl+Enter: enter directory as root
                    if let Some(row) = tree_nav_selected_row(app).filter(|r| r.is("dir")) {
                        let full = crate::glib::cstring(&row.path_bytes()); // the reload clears the tree
                        reload_directory(app, full.as_ptr());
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
                toggle_help_panel(app.as_raw());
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
                if app.sidebar_view.get() == SIDEBAR_VIEW_BOOKMARKS {
                    bookmarks_toggle_sort(app);
                } else if app.sidebar_view.get() == SIDEBAR_VIEW_NOTES {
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
                if ctrl || app.sidebar_view.get() == SIDEBAR_VIEW_NOTES {
                    if app.sidebar_view.get() == SIDEBAR_VIEW_NOTES {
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
                if app.sidebar_view.get() == SIDEBAR_VIEW_NOTES {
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
                toggle_fullscreen(app.window.ptr());
                true
            }
            KEY_M | KEY_M_UPPER => {
                if !preview_state_name(app).is_null() && file_kind_is_renderable(preview_state_kind(app)) {
                    preview_state_set_raw(app.as_raw(), (preview_state_raw(app) == FALSE) as Gboolean);
                    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
                    if !preview_state_path(app).is_null() {
                        app_emit(app, APP_EVENT_PREVIEW_STALE);
                    }
                    return true;
                }
                false
            }
            KEY_ESCAPE => {
                if !app.help_window.ptr().is_null() && gtk::gtk_widget_get_visible(app.help_window.ptr()) != FALSE {
                    toggle_help_panel(app.as_raw());
                    return true;
                }
                false
            }
            _ => false,
        }
    }
}

/// # Safety
/// `data` the application.
pub unsafe extern "C" fn on_tree_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                           _keycode: c_uint, state: c_uint, data: *mut c_void) -> Gboolean {
    let app = data.cast::<AppData>();

    // Consume trailing Return/Space immediately following secret unlock
    if (*app).game_mode_just_unlocked.get() {
        (*app).game_mode_just_unlocked.set(false);
        if matches!(keyval, KEY_RETURN | KEY_KP_ENTER | KEY_ISO_ENTER | KEY_SPACE) {
            return TRUE;
        }
    }

    // Left / Right on a video shown in the preview: seek (h / l still navigate)
    if (*app).nav_prefix.get() == nav::PREFIX_NONE
        && tree_nav_selected_row(app_static(app)).is_some_and(|r| r.is("file") && Some(r.path_bytes()) == previewed_path(app_static(app)))
        && video_preview_seek_key(app, keyval, state)
    {
        return TRUE;
    }

    let prefix = (*app).nav_prefix.get();
    let mut next = nav::PREFIX_NONE;
    let action = nav_keys_lookup(app_nav_style(app_static(app)), prefix, keyval, state, Some(&mut next));

    // The key after C-x / Ctrl+W / M-g belongs to the prefix, whatever it is
    if prefix == nav::PREFIX_CTRL_X || prefix == nav::PREFIX_CTRL_W || prefix == nav::PREFIX_META_G {
        (*app).nav_prefix.set(next);
        run_nav(app_static(app), action);
        return TRUE;
    }

    // Bookmark manager keys (add, new folder, edit, delete, reorder)
    if bookmarks_handle_key(app_static(app), keyval, state) {
        return TRUE;
    }

    // Notes manager keys (new note, new notebook, edit, move, delete, restore, reorder)
    if notes_handle_key(app_static(app), keyval, state) != FALSE {
        return TRUE;
    }

    // Remote manager keys (connect, terminal, add, edit, delete)
    if remote_handle_key(app_static(app), keyval, state) {
        return TRUE;
    }

    // Zoom of the previewed image, PDF or slides (+ / - / 0)
    if state & (GDK_CONTROL_MASK | GDK_ALT_MASK) == 0 && image_preview_zoom_key(app, keyval) {
        (*app).nav_prefix.set(nav::PREFIX_NONE);
        return TRUE;
    }

    (*app).nav_prefix.set(next);
    if action != nav::NONE {
        run_nav(app_static(app), action);
        return TRUE;
    }
    (*app).nav_recenter_step.set(0);
    handle_action_key(app_static(app), keyval, state) as Gboolean
}
