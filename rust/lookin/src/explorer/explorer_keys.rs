//! Keys of the explorer panel (explorer/explorer_keys.rs): navigation of
//! the global mode (nav_keys.rs), then the view actions (a, d, r, o...),
//! the same in every mode.

#![forbid(unsafe_code)]

use crate::chrome::help::toggle_help_panel;
use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Explorer};
use crate::core::file_types::file_kind_of_path;
use crate::core::file_types::FileKind;
use crate::core::nav_keys::NavAction;
use crate::core::nav_keys::NavPrefix;
use crate::core::vfs::vfs_file_test;
use crate::core::view_modes::SidebarView;
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::editor::editor::open_dedicated;
use crate::explorer::bookmarks::{bookmarks_add_from_context, bookmarks_toggle_sort};
use crate::explorer::bookmarks_menu::{bookmarks_activate_selected, bookmarks_handle_key};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::{
    activate_selected_entry, create_new_file_in_tree, create_new_folder_in_tree, cycle_sort_mode, go_back_directory,
    go_forward_directory, go_to_parent_directory, reload_directory, rename_selected_in_tree, toggle_bookmarks_view,
    toggle_hidden_files, toggle_notes_view, trash_selected_in_tree, undo_last_file_move,
};
use crate::explorer::remote_menu::remote_handle_key;
use crate::media::audio::audio_preview_toggle_play;
use crate::media::image_preview::image_preview_zoom_key;
use crate::media::video::{video_preview_seek_key, video_preview_toggle_play};
use crate::notes::notes::notes_handle_key;
use crate::notes::notes_actions::{notes_edit_selected, notes_toggle_sort};
use crate::preview::preview_state::{self, preview_state_kind, preview_state_raw, preview_state_set_raw};
use crate::search::deep_search_tab::deep_search_tab_show;
use crate::search::search::{do_search, show_search};
use crate::widgets::focus_route;
use crate::widgets::panels::{app_nav_style, fullscreen_toggle};
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;

/// G_FILE_TEST_IS_DIR
const FILE_TEST_IS_DIR: i32 = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as i32;
/// GDK modifiers
/// The selected row's type is `type_`
fn selected_is(row: &Option<RowObj>, type_: &str) -> bool {
    row.as_ref().is_some_and(|r| r.is(type_))
}

impl RowObj {
    /// Rows with children the arrow keys and space expand: directories,
    /// bookmark folders, notebooks, the notes trash, remote folders and game folders
    fn is_container_kind(&self) -> bool {
        ["dir", "bm_folder", "notebook", "trash", "remote_folder"].iter().any(|t| self.is(t))
            || self.is_archive()
            || self.is("arc_dir")
            || self.is("game_folder")
    }
}

impl Explorer {
    /// Files view (not bookmarks / notes / remote)
    fn is_files_view(&self) -> bool {
        self.view() == SidebarView::Files
    }
}

/// The path of the file shown in the preview
fn previewed_path(app: App) -> Option<Vec<u8>> {
    preview_state::path(app)
}

/// The selected row is a file the editor takes (text, not media or binary)
fn selected_is_text_file(app: App) -> bool {
    let Some(row) = app.explorer.selected_row().filter(|r| r.is("file")) else { return false };
    let path = row.path_bytes();
    let kind = if previewed_path(app).as_deref() == Some(path.as_slice()) {
        preview_state_kind(app)
    } else {
        file_kind_of_path(&path, &row.name_bytes())
    };
    kind.is_text()
}

impl Explorer {
    /// The selected folder, the selected file's folder, else the folder shown;
    /// None when it is no folder
    fn selected_folder(&self) -> Option<Vec<u8>> {
        let row = self.selected_row();
        let path = row.as_ref().map(|r| r.path_bytes()).unwrap_or_default();
        let path = if selected_is(&row, "dir") && !path.is_empty() {
            path
        } else if selected_is(&row, "file") && !path.is_empty() {
            crate::glib::dirname(&path)
        } else {
            self.base_dir.get()?
        };
        vfs_file_test(&path, FILE_TEST_IS_DIR).then_some(path)
    }
}

/// Shift+S: the disk usage of the selected folder
fn show_disk_usage(app: App) {
    if let Some(path) = app.explorer.selected_folder() {
        disk_usage_tab_show(app, &path);
    }
}

/// Shift+F: a deep search in the selected folder
fn show_deep_search(app: App) {
    if let Some(path) = app.explorer.selected_folder() {
        deep_search_tab_show(app, &path);
    }
}

/// Right / l / C-f: open a bookmark, expand a folder or step into its first child
fn step_forward(app: App) {
    let (Some(tree), Some(row)) = (app.explorer.tree(), app.explorer.selected_row()) else { return };
    if row.is("bookmark") {
        bookmarks_activate_selected(app);
    } else if row.is_container_kind() {
        if !tree.is_expanded(&row) {
            tree.set_expanded(&row, true);
        } else if let Some(first) = row.child(0) {
            app.explorer.select(&first);
        }
    }
}

impl Explorer {
    /// Left / h / C-b: collapse a folder or jump to the parent row
    fn step_backward(&self) {
        let (Some(tree), Some(row)) = (self.tree(), self.selected_row()) else { return };
        if row.is_container_kind() && tree.is_expanded(&row) {
            tree.set_expanded(&row, false);
        } else if let Some(parent) = row.parent() {
            self.select(&parent);
        }
    }
}

/// Vim t / Emacs C-o: edit the selected file in the dedicated editor panel
fn open_selected_dedicated(app: App, focus_editor: bool) {
    let Some(row) = app.explorer.selected_row().filter(|r| r.is("file") && !r.path_bytes().is_empty()) else { return };
    // copies: the row may go away while opening
    let (name, full) = (row.name_bytes().to_vec(), row.path_bytes().to_vec());
    open_dedicated(app, Some(&name), Some(&full), app.explorer.tree_view.get().filter(|_| !focus_editor));
}

/// The next / previous tab of the preview notebook; the focus stays
fn step_preview_tab(app: App, step: i32) {
    if let Some(nb) = app.frame.notebook.get() {
        focus_route::step_tab(app, &nb, step, false);
    }
}

fn run_nav(app: App, action: NavAction) {
    match action {
        NavAction::Down => app.explorer.select_next_row(),
        NavAction::Up => app.explorer.select_prev_row(),
        NavAction::Forward => step_forward(app),
        NavAction::Backward => app.explorer.step_backward(),
        NavAction::First => app.explorer.select_first(),
        NavAction::Last => app.explorer.select_last_row(),
        NavAction::PageDown => app.explorer.page_down_rows(),
        NavAction::PageUp => app.explorer.page_up_rows(),
        NavAction::Center => app.explorer.center_selected_row(),
        NavAction::Top => app.explorer.top_selected_row(),
        NavAction::Bottom => app.explorer.bottom_selected_row(),
        NavAction::Recenter => {
            // Emacs C-l: center, top, bottom in turn
            match app.nav.recenter_step.get() {
                1 => app.explorer.top_selected_row(),
                2 => app.explorer.bottom_selected_row(),
                _ => app.explorer.center_selected_row(),
            }
            app.nav.recenter_step.set((app.nav.recenter_step.get() + 1) % 3);
        }
        NavAction::Search => show_search(app, false, false),
        NavAction::SearchBackward => show_search(app, false, true),
        NavAction::SearchNext => do_search(app, 1),
        NavAction::SearchPrev => do_search(app, -1),
        NavAction::PanelNext => app_emit(app, AppEvent::FocusNextPanel),
        NavAction::PanelPrev => app_emit(app, AppEvent::FocusPrevPanel),
        NavAction::TabClose => app_emit(app, AppEvent::CloseTab),
        NavAction::OpenDedicated => open_selected_dedicated(app, true),
        NavAction::DisplayDedicated => open_selected_dedicated(app, false),
        // The tabs of the preview notebook; the explorer keeps the focus
        NavAction::TabNext => {
            step_preview_tab(app, 1);
        }
        NavAction::TabPrev => {
            step_preview_tab(app, -1);
        }
        _ => {} // NavAction::Pending, NavAction::Cancel
    }
    if action != NavAction::Recenter {
        app.nav.recenter_step.set(0);
    }
}

/// Video or audio preview shown: play / pause it
fn toggle_media(app: App) -> bool {
    if preview_state::name(app).is_none() || preview_state_raw(app) {
        return false;
    }
    if preview_state_kind(app) == FileKind::Video {
        video_preview_toggle_play(app);
        return true;
    }
    if preview_state_kind(app) == FileKind::Audio {
        audio_preview_toggle_play(app);
        return true;
    }
    false
}

/// The keys that act on the entries of the list: sort, create, rename, trash,
/// search
fn handle_entry_key(app: App, keyval: Key, state: ModifierType) -> bool {
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.contains(ModifierType::ALT_MASK);
    match keyval {
        // Toggle hidden files (files view only)
        Key::I | Key::i => {
            if app.explorer.is_files_view() {
                toggle_hidden_files(app);
            }
            true
        }
        // Cycle the sort of the current view
        Key::o => {
            if app.explorer.view.get() == SidebarView::Bookmarks {
                bookmarks_toggle_sort(app);
            } else if app.explorer.view.get() == SidebarView::Notes {
                notes_toggle_sort(app);
            } else if app.explorer.is_files_view() {
                cycle_sort_mode(app); // name -> date -> size -> ext
            }
            true
        }
        // Ctrl+D: bookmark selected entry; d: move selected file to trash
        Key::d | Key::D => {
            if ctrl {
                bookmarks_add_from_context(app);
                return true;
            }
            if keyval == Key::d && app.explorer.is_files_view() {
                trash_selected_in_tree(app);
                return true;
            }
            false
        }
        // Delete: move selected file or folder to trash
        Key::Delete | Key::KP_Delete => {
            if app.explorer.is_files_view() {
                trash_selected_in_tree(app);
                return true;
            }
            false
        }
        // Ctrl+A: switch files / bookmarks views; a / Shift+A: new file / folder
        Key::a | Key::A => {
            if ctrl {
                toggle_bookmarks_view(app);
                return true;
            }
            if app.explorer.is_files_view() {
                if keyval == Key::A {
                    create_new_folder_in_tree(app);
                } else {
                    create_new_file_in_tree(app);
                }
                return true;
            }
            false
        }
        // e: open the selected text file in the editor (like the preview's e)
        Key::e => {
            if app.explorer.is_files_view() && !ctrl && selected_is_text_file(app) {
                activate_selected_entry(app);
                return true;
            }
            false
        }
        // Ctrl+U: toggle notes view in explorer panel; u: undo trash / rename
        Key::u | Key::U => {
            if ctrl {
                toggle_notes_view(app);
                return true;
            }
            if keyval == Key::u && app.explorer.is_files_view() {
                undo_last_file_move(app);
                return true;
            }
            false
        }
        // r / F2: rename the selected file (Ctrl+R / r: edit the note)
        Key::r | Key::R => {
            if ctrl || app.explorer.view.get() == SidebarView::Notes {
                if app.explorer.view.get() == SidebarView::Notes {
                    notes_edit_selected(app);
                }
                return true;
            }
            if keyval == Key::r && app.explorer.is_files_view() {
                rename_selected_in_tree(app);
                return true;
            }
            false
        }
        Key::F2 => {
            if app.explorer.view.get() == SidebarView::Notes {
                notes_edit_selected(app);
            } else if app.explorer.is_files_view() {
                rename_selected_in_tree(app);
            }
            true
        }
        // Shift+S: disk usage of the selected folder (files view)
        Key::S => {
            if app.explorer.is_files_view() && !ctrl && !alt {
                show_disk_usage(app);
                return true;
            }
            false
        }
        // Shift+F: deep search in the selected folder (files view)
        Key::F => {
            if app.explorer.is_files_view() && !ctrl && !alt {
                show_deep_search(app);
                return true;
            }
            false
        }
        _ => false,
    }
}

/// Keys that are not navigation: view actions, the same in every mode
fn handle_action_key(app: App, keyval: Key, state: ModifierType) -> bool {
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.contains(ModifierType::ALT_MASK);
    match keyval {
        Key::space => {
            match (app.explorer.tree(), app.explorer.selected_row()) {
                (Some(tree), Some(row)) if row.is_container_kind() => tree.toggle_expanded(&row),
                (_, Some(_)) => {
                    toggle_media(app);
                }
                _ => {}
            }
            true
        }
        Key::p | Key::P => toggle_media(app),
        // Enter selected directory or open editor tab
        Key::Return | Key::KP_Enter | Key::ISO_Enter => {
            if ctrl {
                // Ctrl+Enter: enter directory as root
                if let Some(row) = app.explorer.selected_row().filter(|r| r.is("dir")) {
                    reload_directory(app, &row.path_bytes());
                }
            } else {
                activate_selected_entry(app);
            }
            true
        }
        Key::BackSpace => {
            go_to_parent_directory(app);
            true
        }
        // Alt+Up: parent directory (plain Up is a navigation key)
        Key::Up | Key::KP_Up => {
            if alt && !ctrl {
                go_to_parent_directory(app);
                return true;
            }
            false
        }
        // Shift+H / Shift+L: folder shown before / after (files view)
        Key::H | Key::L => {
            if app.explorer.is_files_view() && !ctrl && !alt {
                if keyval == Key::H {
                    go_back_directory(app);
                } else {
                    go_forward_directory(app);
                }
                return true;
            }
            false
        }
        // ?: toggle internal keybindings help panel
        Key::question => {
            if ctrl {
                return false;
            }
            toggle_help_panel(app);
            true
        }
        // f alone: fullscreen (Ctrl+F is a navigation key)
        Key::f => {
            if ctrl {
                return false;
            }
            fullscreen_toggle(&app.frame.window);
            true
        }
        Key::m | Key::M => {
            if preview_state::name(app).is_some() && preview_state_kind(app).is_renderable() {
                preview_state_set_raw(app, !preview_state_raw(app));
                app_emit(app, AppEvent::LayoutChanged);
                if preview_state::path(app).is_some() {
                    app_emit(app, AppEvent::PreviewStale);
                }
                return true;
            }
            false
        }
        Key::Escape => {
            if app.frame.help_window.get().is_some_and(|w| w.get_visible()) {
                toggle_help_panel(app);
                return true;
            }
            false
        }
        _ => handle_entry_key(app, keyval, state),
    }
}

/// A key pressed in the explorer's list; true when taken
pub fn on_tree_key_press(app: App, keyval: Key, state: ModifierType) -> bool {
    // Consume trailing Return/Space immediately following secret unlock
    if app.games.just_unlocked.get() {
        app.games.just_unlocked.set(false);
        if matches!(keyval, Key::Return | Key::KP_Enter | Key::ISO_Enter | Key::space) {
            return true;
        }
    }

    // Left / Right on a video shown in the preview: seek (h / l still navigate)
    if app.nav.prefix.get() == NavPrefix::None
        && app.explorer.selected_row().is_some_and(|r| r.is("file") && Some(r.path_bytes()) == previewed_path(app))
        && video_preview_seek_key(app, keyval, state)
    {
        return true;
    }

    let prefix = app.nav.prefix.get();
    let mut next = NavPrefix::None;
    let action = app_nav_style(app).lookup(prefix, keyval, state, Some(&mut next));

    // The key after C-x / Ctrl+W / M-g belongs to the prefix, whatever it is
    if prefix == NavPrefix::CtrlX || prefix == NavPrefix::CtrlW || prefix == NavPrefix::MetaG {
        app.nav.prefix.set(next);
        run_nav(app, action);
        return true;
    }

    // Bookmark manager keys (add, new folder, edit, delete, reorder)
    if bookmarks_handle_key(app, keyval, state) {
        return true;
    }

    // Notes manager keys (new note, new notebook, edit, move, delete, restore, reorder)
    if notes_handle_key(app, keyval, state) {
        return true;
    }

    // Remote manager keys (connect, terminal, add, edit, delete)
    if remote_handle_key(app, keyval, state) {
        return true;
    }

    // Zoom of the previewed image, PDF or slides (+ / - / 0)
    if !state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK) && image_preview_zoom_key(app, keyval) {
        app.nav.prefix.set(NavPrefix::None);
        return true;
    }

    app.nav.prefix.set(next);
    if action != NavAction::None {
        run_nav(app, action);
        return true;
    }
    app.nav.recenter_step.set(0);
    handle_action_key(app, keyval, state)
}
