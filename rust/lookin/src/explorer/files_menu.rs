//! Right-click menu of the files view (explorer/files_menu.rs): open,
//! open in the side panel (the dedicated editor panel), open with the
//! default application, rename, move to the trash, copy the path, bookmark,
//! open a terminal in a folder; on an empty area, new file / folder and
//! undo. Same labels and keys as the toolbar tooltips and the README
//! tables. Also the mouse's back / forward buttons (folder history).

use crate::preview::browser::{browser_available, browser_open};
use crate::search::deep_search_tab::deep_search_tab_show;
use crate::preview::diff_tab::{diff_tab_open_files, diff_tab_open_head, diff_tab_select_for_compare,
                            diff_tab_selected_for_compare};
use crate::editor::editor::editor_open_dedicated;
use crate::preview::preview_state::{preview_state_kind, preview_state_path};
use crate::terminal::terminal::terminal_open;
use crate::core::vfs::vfs_is_remote;
use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, app_static, App};
use crate::core::file_types::{file_kind_is_text, file_kind_of_path, is_html_file};
use crate::core::path_copy::{has_relative, path_copy, path_copy_has_relative};
use crate::core::remote_path;
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::explorer::bookmarks::bookmarks_add_from_context;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::{
    activate_selected_entry, create_new_file_in_tree, create_new_folder_in_tree, go_back_directory,
    go_forward_directory, rename_selected_in_tree, trash_selected_in_tree, undo_last_file_move,
};
use crate::explorer::file_moves::file_moves_can_undo;
use crate::explorer::tree_nav::{tree_nav_select, tree_nav_tree};
use crate::git::git_state::{git_state_covers, git_state_in};
use crate::git::git_tab::git_tab_show_history;
use crate::gettext::{tr, tr_static};
use crate::glib::FALSE;
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::rc::Rc;
use std::ptr::{null, null_mut};

use crate::core::app_types::SIDEBAR_VIEW_FILES;
use crate::core::file_types::FILE_KIND_BINARY;
use crate::core::path_copy::{PATH_COPY_ABSOLUTE, PATH_COPY_NAME, PATH_COPY_RELATIVE};
use crate::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_VIM};
const GDK_BUTTON_SECONDARY: c_uint = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Open,
    OpenSide,
    OpenDefaultApp,
    OpenBrowser,
    Rename,
    Trash,
    CopyName,
    CopyRelative,
    CopyPath,
    Bookmark,
    Terminal,
    DiskUsage,
    DeepSearch,
    NewFile,
    NewFolder,
    Undo,
    CompareSelect,
    CompareWith,
    CompareHead,
    GitHistory,
}

unsafe extern "C" fn on_launch_done(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let app = data.cast::<AppData>();
    let mut err: *mut gffi::GError = null_mut();
    let err_out = (&mut err as *mut *mut gffi::GError).cast();
    if crate::test_hooks::gtk_file_launcher_launch_finish(source.cast(), res.cast(), err_out) == FALSE {
        if gffi::g_error_matches(err, gtk::gtk_dialog_error_quark(), gtk::GTK_DIALOG_ERROR_DISMISSED) == FALSE {
            let msg = gffi::g_strdup_printf(tr_static("Cannot open with the default application: %s"), (*err).message);
            app_notice(app, msg, FALSE);
            gffi::g_free(msg.cast());
        }
        gffi::g_clear_error(&mut err);
    }
    gobject::g_object_unref(source);
}

unsafe fn open_default_app(app: App, path: *const c_char) {
    if !path.is_null()
        && remote_path::refuse(app.as_raw(), crate::glib::cstr(path).unwrap_or_default(),
                               &tr("Opening with another application is not available on a remote machine yet").into_bytes())
    {
        return;
    }
    let file = gio::g_file_new_for_path(path);
    let launcher = gtk::gtk_file_launcher_new(file);
    crate::test_hooks::gtk_file_launcher_launch(launcher.cast(), app.window.ptr().cast(), null_mut(), Some(on_launch_done),
                                                app.as_raw().cast());
    gobject::g_object_unref(file.cast());
}

/// The name of path, for the side panel's tab
fn side_name(path: &CStr) -> CString {
    crate::glib::cstring(&crate::glib::basename(path.to_bytes()))
}

/// The file: URI of path
fn file_uri(path: &CStr) -> Option<CString> {
    let uri = glib::filename_to_uri(crate::glib::path_from_bytes(path.to_bytes()), None).ok()?;
    Some(crate::glib::cstring(uri.as_bytes()))
}

/// Run a menu action on path (after the popover is gone: actions may open
/// modal dialogs)
fn run_action(app: App, action: Action, path_c: &CStr) {
    let path = path_c.as_ptr();
    // SAFETY: the application's data (step 6), alive while its window is; a
    // C string
    unsafe {
        match action {
            Action::Open => activate_selected_entry(app.as_raw()),
            Action::OpenSide => {
                editor_open_dedicated(app.as_raw(), side_name(path_c).as_ptr(), path, null_mut());
            }
            Action::OpenDefaultApp => open_default_app(app, path),
            Action::OpenBrowser => {
                if let Some(uri) = file_uri(path_c) {
                    browser_open(app.as_raw(), uri.as_ptr());
                }
            }
            Action::Rename => rename_selected_in_tree(app.as_raw()),
            Action::Trash => trash_selected_in_tree(app.as_raw()),
            Action::CopyName => path_copy(app.as_raw(), path, PATH_COPY_NAME),
            Action::CopyRelative => path_copy(app.as_raw(), path, PATH_COPY_RELATIVE),
            Action::CopyPath => path_copy(app.as_raw(), path, PATH_COPY_ABSOLUTE),
            Action::Bookmark => bookmarks_add_from_context(app.as_raw()),
            Action::Terminal => terminal_open(app.as_raw(), false, crate::glib::cstr(path)),
            Action::DiskUsage => disk_usage_tab_show(app.as_raw(), path),
            Action::DeepSearch => deep_search_tab_show(app.as_raw(), path),
            Action::NewFile => create_new_file_in_tree(app.as_raw()),
            Action::NewFolder => create_new_folder_in_tree(app.as_raw()),
            Action::Undo => undo_last_file_move(app.as_raw()),
            Action::CompareSelect => diff_tab_select_for_compare(app.as_raw(), path),
            Action::CompareWith => {
                let sel = diff_tab_selected_for_compare(app.as_raw());
                if !sel.is_null() {
                    diff_tab_open_files(app.as_raw(), sel, path);
                }
            }
            Action::CompareHead => diff_tab_open_head(app.as_raw(), path, null()),
            Action::GitHistory => git_tab_show_history(app.as_raw(), path),
        }
    }
}

/// The menu being filled: its box, its popover, the application and the
/// path it was opened on (an entry, or the folder shown)
struct Menu {
    bx: gtk4::Box,
    popover: gtk4::Popover,
    app: App,
    path: Rc<CString>,
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn menu_item(m: &Menu, text: &str, hint: Option<&str>, action: Action) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);
    if let Some(hint) = hint {
        let key = gtk4::Label::new(Some(hint));
        key.add_css_class("dim-label");
        row.append(&key);
    }
    btn.set_child(Some(&row));
    let (app, path) = (m.app, m.path.clone());
    btn.connect_clicked(glib::clone!(
        #[weak(rename_to = popover)]
        m.popover,
        move |_| {
            let path = (*path).clone();
            popover.popdown();
            glib::idle_add_local_once(move || run_action(app, action, &path));
        }
    ));
    m.bx.append(&btn);
}

fn menu_separator(m: &Menu) {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(3);
    sep.set_margin_bottom(3);
    m.bx.append(&sep);
}

/// Key of "open in the side panel" in the global mode (Vim t, Emacs C-o)
fn side_panel_key(app: App) -> Option<&'static str> {
    // SAFETY: the application's data (step 6)
    match unsafe { app_nav_style(app.as_raw()) } {
        NAV_STYLE_VIM => Some("t"),
        NAV_STYLE_EMACS => Some("C-o"),
        _ => None,
    }
}

/// Copy Name, Copy Git Relative Path (in a git repository) and Copy Path
fn copy_items(m: &Menu, path: &CStr) {
    menu_item(m, &tr_text("Copy Name"), None, Action::CopyName);
    if has_relative(path.to_bytes()) {
        menu_item(m, &tr_text("Copy Git Relative Path"), None, Action::CopyRelative);
    }
    menu_item(m, &tr_text("Copy Path"), None, Action::CopyPath);
}

/// path is in the repository of a remote machine's folder shown (its root
/// read by the explorer's git status there: no .git to look at here)
unsafe fn in_remote_repository(app: App, path: *const c_char) -> bool {
    vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) && git_state_covers(git_state_in(&app.ext), path) != FALSE
}

/// The kind of the file of row: the preview's when it shows it
///
/// # Safety
/// `app` the application.
unsafe fn kind_of(app: App, row: &RowObj) -> c_int {
    let path = row.path_bytes();
    if crate::glib::cstr(preview_state_path(app)) == Some(&path[..]) {
        preview_state_kind(app)
    } else {
        file_kind_of_path(&path, &row.name_bytes())
    }
}

/// # Safety
/// `m.app` the application, row a row of its files view.
unsafe fn fill_entry_menu(m: &Menu, row: &RowObj) {
    let app = m.app;
    let path = crate::glib::cstring(&row.path_bytes());
    let is_dir = row.is("dir");
    let kind = if is_dir { FILE_KIND_BINARY } else { kind_of(app, row) };
    let text = file_kind_is_text(kind);
    // e opens text files in the editor only: not shown for media or binaries
    menu_item(m, &tr_text("Open"), Some(if !is_dir && text { "Enter / e" } else { "Enter" }), Action::Open);
    if !is_dir {
        if text {
            menu_item(m, &tr_text("Open in Side Panel"), side_panel_key(app), Action::OpenSide);
        } else {
            menu_item(m, &tr_text("Open With Default App"), None, Action::OpenDefaultApp);
        }
        if browser_available() != FALSE && is_html_file(&row.name_bytes()) {
            menu_item(m, &tr_text("Open in Browser Tab"), None, Action::OpenBrowser);
        }
    } else {
        menu_item(m, &tr_text("Open Terminal Here"), None, Action::Terminal);
        menu_item(m, &tr_text("Disk Usage"), Some("Shift+S"), Action::DiskUsage);
        menu_item(m, &tr_text("Search Here"), Some("Shift+F"), Action::DeepSearch);
    }
    menu_separator(m);
    menu_item(m, &tr_text("Rename…"), Some("F2"), Action::Rename);
    menu_item(m, &tr_text("Move to Trash…"), Some("Delete"), Action::Trash);
    menu_separator(m);
    copy_items(m, &path);
    let in_repo = |app, path| path_copy_has_relative(path) != FALSE || in_remote_repository(app, path);
    // The kind looked at again, as the C did (the preview may have changed it)
    if !is_dir && file_kind_is_text(kind_of(app, row)) {
        menu_separator(m);
        menu_item(m, &tr_text("Select for Compare"), None, Action::CompareSelect);
        let sel = diff_tab_selected_for_compare(app.as_raw());
        if !sel.is_null() && crate::glib::cstr(sel) != Some(path.to_bytes()) {
            let base = crate::glib::basename(crate::glib::cstr(sel).unwrap_or_default());
            let lbl = crate::glib::printf_s(&tr("Compare with “%s”"), &base);
            menu_item(m, &String::from_utf8_lossy(&lbl), None, Action::CompareWith);
        }
        if in_repo(app, path.as_ptr()) {
            menu_item(m, &tr_text("Compare with HEAD"), None, Action::CompareHead);
        }
    }
    if in_repo(app, path.as_ptr()) {
        menu_separator(m);
        menu_item(m, &tr_text("Git History"), None, Action::GitHistory);
    }
    menu_separator(m);
    menu_item(m, &tr_text("Bookmark…"), Some("Ctrl+D"), Action::Bookmark);
}

fn fill_folder_menu(m: &Menu, base_dir: &CStr) {
    menu_item(m, &tr_text("New File…"), Some("a"), Action::NewFile);
    menu_item(m, &tr_text("New Folder…"), Some("Shift+A"), Action::NewFolder);
    menu_separator(m);
    menu_item(m, &tr_text("Open Terminal Here"), None, Action::Terminal);
    menu_item(m, &tr_text("Disk Usage"), Some("Shift+S"), Action::DiskUsage);
    menu_item(m, &tr_text("Search Here"), Some("Shift+F"), Action::DeepSearch);
    menu_item(m, &tr_text("Bookmark…"), Some("Ctrl+D"), Action::Bookmark);
    menu_separator(m);
    copy_items(m, base_dir);
}

fn on_right_click(app: App, gesture: &gtk4::GestureClick, x: f64, y: f64) {
    // SAFETY: the application's data (step 6) and its tree, alive while its
    // window is
    unsafe {
        if app.sidebar_view.get() != SIDEBAR_VIEW_FILES {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);

        let base_dir = app.base_dir.cstring().unwrap_or_default();
        let tree = tree_nav_tree(app.as_raw());
        let row = tree.as_ref().and_then(|t| t.row_at(x, y)).filter(|r| (r.is("dir") || r.is("file")) && !r.path_bytes().is_empty());
        // The "." row is the folder shown: its menu, not an entry's
        let row = match (row, &tree) {
            (Some(row), _) => {
                tree_nav_select(app.as_raw(), &row);
                Some(row).filter(|r| r.path_bytes() != base_dir.to_bytes())
            }
            (None, Some(tree)) => {
                tree.unselect_all();
                None
            }
            (None, None) => None,
        };

        let popover = gtk4::Popover::new();
        let tree_view: gtk4::Widget = from_glib_none(app.tree_view.ptr());
        popover.set_parent(&tree_view);
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as c_int, y as c_int, 1, 1)));
        popover.set_halign(gtk4::Align::Start);
        let path = row.as_ref().map_or_else(|| base_dir.clone(), |r| crate::glib::cstring(&r.path_bytes()));
        let m = Menu { bx: gtk4::Box::new(gtk4::Orientation::Vertical, 0), popover, app, path: Rc::new(path) };
        match &row {
            Some(row) => fill_entry_menu(&m, row),
            None => fill_folder_menu(&m, &base_dir),
        }
        if file_moves_can_undo(app.as_raw()) {
            menu_separator(&m);
            menu_item(&m, &tr_text("Undo"), Some("u"), Action::Undo);
        }
        m.popover.set_child(Some(&m.bx));
        m.popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        m.popover.popup();
    }
}

/// The mouse's back / forward buttons: the folder shown before / after
fn on_side_button(app: App, gesture: &gtk4::GestureClick) {
    // SAFETY: a live gesture; the application's data (step 6)
    unsafe {
        let button = crate::test_hooks::gtk_gesture_single_get_current_button(gesture.as_ptr().cast());
        if button != 8 && button != 9 {
            gesture.set_state(gtk4::EventSequenceState::Denied); // left to the others
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if button == 8 {
            go_back_directory(app.as_raw());
        } else {
            go_forward_directory(app.as_raw());
        }
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn files_menu_attach(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if app.tree_view.ptr().is_null() {
        return;
    }
    let tree_view: gtk4::Widget = from_glib_none(app.tree_view.ptr());
    let click = gtk4::GestureClick::new();
    click.set_button(GDK_BUTTON_SECONDARY);
    click.connect_pressed(move |gesture, _n_press, x, y| on_right_click(app, gesture, x, y));
    tree_view.add_controller(click);

    let side = gtk4::GestureClick::new();
    side.set_button(0); // any button: 8 and 9 kept
    side.connect_pressed(move |gesture, _n_press, _x, _y| on_side_button(app, gesture));
    tree_view.add_controller(side);
}
