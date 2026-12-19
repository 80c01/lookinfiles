//! Right-click menu of the files view (explorer/files_menu.rs): open,
//! open in the side panel (the dedicated editor panel), open with the
//! default application, rename, move to the trash, copy the path, bookmark,
//! open a terminal in a folder; on an empty area, new file / folder and
//! undo. Same labels and keys as the toolbar tooltips and the README
//! tables. Also the mouse's back / forward buttons (folder history).
//!
//! Written on the C API of GTK, as the C was.

use crate::preview::browser::{browser_available, browser_open};
use crate::search::deep_search_tab::deep_search_tab_show;
use crate::preview::diff_tab::{diff_tab_open_files, diff_tab_open_head, diff_tab_select_for_compare,
                            diff_tab_selected_for_compare};
use crate::editor::editor::editor_open_dedicated;
use crate::preview::preview_state::{preview_state_kind, preview_state_path};
use crate::terminal::terminal::terminal_open;
use crate::core::vfs::vfs_is_remote;
use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::core::file_types::{file_kind_is_text, file_kind_of_path, is_html_file};
use crate::core::path_copy::{path_copy, path_copy_has_relative};
use crate::core::remote_path::remote_path_refuse;
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::explorer::bookmarks::bookmarks_add_from_context;
use crate::explorer::explorer_row::{explorer_row_is, ExplorerRow};
use crate::explorer::explorer_tree::{explorer_tree_row_at, explorer_tree_unselect_all};
use crate::explorer::file_list_nav::{
    activate_selected_entry, create_new_file_in_tree, create_new_folder_in_tree, go_back_directory,
    go_forward_directory, rename_selected_in_tree, trash_selected_in_tree, undo_last_file_move,
};
use crate::explorer::file_moves::file_moves_can_undo;
use crate::explorer::tree_nav::select_row;
use crate::git::git_state::git_state_covers;
use crate::git::git_tab::git_tab_show_history;
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE};
use crate::widgets::panels::app_nav_style;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

use crate::core::app_types::SIDEBAR_VIEW_FILES;
use crate::core::file_types::FILE_KIND_BINARY;
use crate::core::path_copy::{PATH_COPY_ABSOLUTE, PATH_COPY_NAME, PATH_COPY_RELATIVE};
use crate::explorer::nav_keys::{NAV_STYLE_EMACS, NAV_STYLE_VIM};
const GDK_BUTTON_SECONDARY: c_uint = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint;

#[derive(Clone, Copy, PartialEq)]
#[repr(C)]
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

const ACTIONS: [Action; 20] = [
    Action::Open, Action::OpenSide, Action::OpenDefaultApp, Action::OpenBrowser, Action::Rename, Action::Trash,
    Action::CopyName, Action::CopyRelative, Action::CopyPath, Action::Bookmark, Action::Terminal, Action::DiskUsage,
    Action::DeepSearch, Action::NewFile, Action::NewFolder, Action::Undo, Action::CompareSelect, Action::CompareWith,
    Action::CompareHead, Action::GitHistory,
];

struct Run {
    app: *mut AppData,
    action: Action,
    /// the entry the menu was opened on (or the folder shown)
    path: *mut c_char,
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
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

unsafe fn open_default_app(app: *mut AppData, path: *const c_char) {
    if remote_path_refuse(app, path, tr_static("Opening with another application is not available on a remote machine yet"))
        != FALSE
    {
        return;
    }
    let file = gio::g_file_new_for_path(path);
    let launcher = gtk::gtk_file_launcher_new(file);
    crate::test_hooks::gtk_file_launcher_launch(launcher.cast(), (*app).window.cast(), null_mut(), Some(on_launch_done),
                                                app.cast());
    gobject::g_object_unref(file.cast());
}

unsafe fn open_side(app: *mut AppData, path: *const c_char) {
    let name = gffi::g_path_get_basename(path);
    editor_open_dedicated(app, name, path, null_mut());
    gffi::g_free(name.cast());
}

unsafe fn open_browser(app: *mut AppData, path: *const c_char) {
    let uri = gffi::g_filename_to_uri(path, null(), null_mut());
    if !uri.is_null() {
        browser_open(app, uri);
    }
    gffi::g_free(uri.cast());
}

unsafe extern "C" fn run_action(data: *mut c_void) -> Gboolean {
    let r = Box::from_raw(data.cast::<Run>());
    let (app, path) = (r.app, r.path);
    match r.action {
        Action::Open => activate_selected_entry(app),
        Action::OpenSide => open_side(app, path),
        Action::OpenDefaultApp => open_default_app(app, path),
        Action::OpenBrowser => open_browser(app, path),
        Action::Rename => rename_selected_in_tree(app),
        Action::Trash => trash_selected_in_tree(app),
        Action::CopyName => path_copy(app, path, PATH_COPY_NAME),
        Action::CopyRelative => path_copy(app, path, PATH_COPY_RELATIVE),
        Action::CopyPath => path_copy(app, path, PATH_COPY_ABSOLUTE),
        Action::Bookmark => bookmarks_add_from_context(app),
        Action::Terminal => terminal_open(app, false, crate::glib::cstr(path)),
        Action::DiskUsage => disk_usage_tab_show(app, path),
        Action::DeepSearch => deep_search_tab_show(app, path),
        Action::NewFile => create_new_file_in_tree(app),
        Action::NewFolder => create_new_folder_in_tree(app),
        Action::Undo => undo_last_file_move(app),
        Action::CompareSelect => diff_tab_select_for_compare(app, path),
        Action::CompareWith => {
            let sel = diff_tab_selected_for_compare(app);
            if !sel.is_null() {
                diff_tab_open_files(app, sel, path);
            }
        }
        Action::CompareHead => diff_tab_open_head(app, path, null()),
        Action::GitHistory => git_tab_show_history(app, path),
    }
    gffi::g_free(path.cast());
    FALSE // G_SOURCE_REMOVE
}

unsafe extern "C" fn on_item_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let popover = data.cast::<gtk::GtkWidget>();
    let index = gobject::g_object_get_data(btn.cast(), c"action".as_ptr()) as usize;
    let r = Box::new(Run {
        app: gobject::g_object_get_data(btn.cast(), c"app".as_ptr()).cast(),
        action: ACTIONS[index.min(ACTIONS.len() - 1)],
        path: gffi::g_strdup(gobject::g_object_get_data(popover.cast(), c"path".as_ptr()).cast()),
    });
    gtk::gtk_popover_popdown(popover.cast());
    // Run after the popover is gone: actions may open modal dialogs
    gffi::g_idle_add(Some(run_action), Box::into_raw(r).cast());
}

unsafe fn menu_item(bx: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData, text: *const c_char,
                    hint: *const c_char, action: Action) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, gffi::GTRUE);
    gtk::gtk_box_append(row.cast(), label);
    if !hint.is_null() {
        let key = gtk::gtk_label_new(hint);
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gobject::g_object_set_data(btn.cast(), c"app".as_ptr(), app.cast());
    let index = ACTIONS.iter().position(|&a| a == action).unwrap_or(0);
    gobject::g_object_set_data(btn.cast(), c"action".as_ptr(), index as *mut c_void);
    connect(btn.cast(), c"clicked", on_item_clicked as *const (), popover.cast());
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe fn menu_separator(bx: *mut gtk::GtkWidget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 3);
    gtk::gtk_widget_set_margin_bottom(sep, 3);
    gtk::gtk_box_append(bx.cast(), sep);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    FALSE // G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gffi::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

/// Key of "open in the side panel" in the global mode (Vim t, Emacs C-o)
unsafe fn side_panel_key(app: *mut AppData) -> *const c_char {
    match app_nav_style(app) {
        NAV_STYLE_VIM => c"t".as_ptr(),
        NAV_STYLE_EMACS => c"C-o".as_ptr(),
        _ => null(),
    }
}

/// Copy Name, Copy Git Relative Path (in a git repository) and Copy Path
unsafe fn copy_items(bx: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData, path: *const c_char) {
    menu_item(bx, popover, app, tr_static("Copy Name"), null(), Action::CopyName);
    if path_copy_has_relative(path) != FALSE {
        menu_item(bx, popover, app, tr_static("Copy Git Relative Path"), null(), Action::CopyRelative);
    }
    menu_item(bx, popover, app, tr_static("Copy Path"), null(), Action::CopyPath);
}

/// path is in the repository of a remote machine's folder shown (its root
/// read by the explorer's git status there: no .git to look at here)
unsafe fn in_remote_repository(app: *mut AppData, path: *const c_char) -> bool {
    vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) && git_state_covers((*app).git_state.cast(), path) != FALSE
}

/// The kind of the file of row: the preview's when it shows it
unsafe fn kind_of(app: *mut AppData, row: *mut ExplorerRow) -> c_int {
    if gffi::g_strcmp0((*row).path, preview_state_path(app)) == 0 {
        preview_state_kind(app)
    } else {
        file_kind_of_path(crate::glib::cstr((*row).path).unwrap_or_default(), crate::glib::cstr((*row).name).unwrap_or_default())
    }
}

unsafe fn fill_entry_menu(bx: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData, row: *mut ExplorerRow) {
    let is_dir = explorer_row_is(row, c"dir".as_ptr()) != FALSE;
    let kind = if is_dir { FILE_KIND_BINARY } else { kind_of(app, row) };
    let text = file_kind_is_text(kind);
    // e opens text files in the editor only: not shown for media or binaries
    menu_item(bx, popover, app, tr_static("Open"), if !is_dir && text { c"Enter / e" } else { c"Enter" }.as_ptr(),
              Action::Open);
    if !is_dir {
        if text {
            menu_item(bx, popover, app, tr_static("Open in Side Panel"), side_panel_key(app), Action::OpenSide);
        } else {
            menu_item(bx, popover, app, tr_static("Open With Default App"), null(), Action::OpenDefaultApp);
        }
        if browser_available() != FALSE && is_html_file(crate::glib::cstr((*row).name).unwrap_or_default()) {
            menu_item(bx, popover, app, tr_static("Open in Browser Tab"), null(), Action::OpenBrowser);
        }
    } else {
        menu_item(bx, popover, app, tr_static("Open Terminal Here"), null(), Action::Terminal);
        menu_item(bx, popover, app, tr_static("Disk Usage"), c"Shift+S".as_ptr(), Action::DiskUsage);
        menu_item(bx, popover, app, tr_static("Search Here"), c"Shift+F".as_ptr(), Action::DeepSearch);
    }
    menu_separator(bx);
    menu_item(bx, popover, app, tr_static("Rename…"), c"F2".as_ptr(), Action::Rename);
    menu_item(bx, popover, app, tr_static("Move to Trash…"), c"Delete".as_ptr(), Action::Trash);
    menu_separator(bx);
    copy_items(bx, popover, app, (*row).path);
    let in_repo = |app, path| path_copy_has_relative(path) != FALSE || in_remote_repository(app, path);
    // The kind looked at again, as the C did (the preview may have changed it)
    if !is_dir && file_kind_is_text(kind_of(app, row)) {
        menu_separator(bx);
        menu_item(bx, popover, app, tr_static("Select for Compare"), null(), Action::CompareSelect);
        let sel = diff_tab_selected_for_compare(app);
        if !sel.is_null() && gffi::g_strcmp0(sel, (*row).path) != 0 {
            let base = gffi::g_path_get_basename(sel);
            let lbl = gffi::g_strdup_printf(tr_static("Compare with “%s”"), base);
            menu_item(bx, popover, app, lbl, null(), Action::CompareWith);
            gffi::g_free(lbl.cast());
            gffi::g_free(base.cast());
        }
        if in_repo(app, (*row).path) {
            menu_item(bx, popover, app, tr_static("Compare with HEAD"), null(), Action::CompareHead);
        }
    }
    if in_repo(app, (*row).path) {
        menu_separator(bx);
        menu_item(bx, popover, app, tr_static("Git History"), null(), Action::GitHistory);
    }
    menu_separator(bx);
    menu_item(bx, popover, app, tr_static("Bookmark…"), c"Ctrl+D".as_ptr(), Action::Bookmark);
}

unsafe fn fill_folder_menu(bx: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData) {
    menu_item(bx, popover, app, tr_static("New File…"), c"a".as_ptr(), Action::NewFile);
    menu_item(bx, popover, app, tr_static("New Folder…"), c"Shift+A".as_ptr(), Action::NewFolder);
    menu_separator(bx);
    menu_item(bx, popover, app, tr_static("Open Terminal Here"), null(), Action::Terminal);
    menu_item(bx, popover, app, tr_static("Disk Usage"), c"Shift+S".as_ptr(), Action::DiskUsage);
    menu_item(bx, popover, app, tr_static("Search Here"), c"Shift+F".as_ptr(), Action::DeepSearch);
    menu_item(bx, popover, app, tr_static("Bookmark…"), c"Ctrl+D".as_ptr(), Action::Bookmark);
    menu_separator(bx);
    copy_items(bx, popover, app, (*app).base_dir);
}

unsafe extern "C" fn on_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                    data: *mut c_void) {
    let app = data.cast::<AppData>();
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_FILES {
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);

    let row = explorer_tree_row_at((*app).tree, x, y);
    let mut entry = (explorer_row_is(row, c"dir".as_ptr()) != FALSE || explorer_row_is(row, c"file".as_ptr()) != FALSE)
        && *(*row).path != 0;
    // The "." row is the folder shown: its menu, not an entry's
    let is_self = entry && gffi::g_strcmp0((*row).path, (*app).base_dir) == 0;
    if entry {
        select_row(app, row);
        entry = !is_self;
    } else {
        explorer_tree_unselect_all((*app).tree);
    }

    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, (*app).tree_view.cast());
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gtk4::gdk::ffi::GdkRectangle { x: x as c_int, y: y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    let path = gffi::g_strdup(if entry { (*row).path } else { (*app).base_dir });
    gobject::g_object_set_data_full(popover.cast(), c"path".as_ptr(), path.cast(), Some(gffi::g_free));

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    if entry {
        fill_entry_menu(bx, popover, app, row);
    } else {
        fill_folder_menu(bx, popover, app);
    }
    if file_moves_can_undo(app) != FALSE {
        menu_separator(bx);
        menu_item(bx, popover, app, tr_static("Undo"), c"u".as_ptr(), Action::Undo);
    }
    gtk::gtk_popover_set_child(popover.cast(), bx);
    connect(popover.cast(), c"closed", on_popover_closed as *const (), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

/// The mouse's back / forward buttons: the folder shown before / after
unsafe extern "C" fn on_side_button(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                    data: *mut c_void) {
    let app = data.cast::<AppData>();
    let button = crate::test_hooks::gtk_gesture_single_get_current_button(gesture.cast());
    if button != 8 && button != 9 {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED); // left to the others
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if button == 8 {
        go_back_directory(app);
    } else {
        go_forward_directory(app);
    }
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn files_menu_attach(app: *mut AppData) {
    if app.is_null() || (*app).tree_view.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), GDK_BUTTON_SECONDARY);
    connect(click.cast(), c"pressed", on_right_click as *const (), app.cast());
    gtk::gtk_widget_add_controller((*app).tree_view.cast(), click.cast());

    let side = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(side.cast(), 0); // any button: 8 and 9 kept
    connect(side.cast(), c"pressed", on_side_button as *const (), app.cast());
    gtk::gtk_widget_add_controller((*app).tree_view.cast(), side.cast());
}
