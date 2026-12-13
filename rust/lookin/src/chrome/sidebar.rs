//! Explorer panel header (src/chrome/sidebar.h): view switcher buttons
//! (files, bookmarks, notes, remote, games) and per-view action toolbars.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::remote_path::{remote_path_display, remote_path_display_name};
use crate::explorer::bookmarks::{
    bookmarks_add, bookmarks_any_expanded, bookmarks_delete_selected, bookmarks_edit_selected, bookmarks_new_folder,
    bookmarks_toggle_collapse_expand,
};
use crate::explorer::file_list::{files_any_expanded, toggle_collapse_expand_files};
use crate::explorer::file_list_nav::{
    activate_selected_entry, create_new_file_in_tree, create_new_folder_in_tree, toggle_bookmarks_view,
    toggle_games_view, toggle_hidden_files, toggle_notes_view, toggle_remote_view,
};
use crate::explorer::remote::{
    remote_add_dialog, remote_any_expanded, remote_delete_selected, remote_edit_dialog, remote_new_folder_dialog,
    remote_rescan, remote_toggle_collapse_expand,
};
use crate::explorer::remote_menu::{remote_open_terminal_selected, remote_toggle_connect_selected};
use crate::explorer::tree_nav::explorer_set_view;
use crate::gettext::tr_static;
use crate::notes::notes_actions::{
    notes_any_expanded, notes_delete_selected, notes_edit_selected, notes_new_note, notes_new_notebook,
    notes_toggle_collapse_expand,
};
use crate::theme::icons::{icon_button_new, icon_button_set_content};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio_ffi;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
const SIDEBAR_VIEW_NOTES: c_int = 2;
const SIDEBAR_VIEW_REMOTE: c_int = 3;
const SIDEBAR_VIEW_GAMES: c_int = 4;

/// Private to this file: the header's widgets updated by sidebar_header_update()
#[repr(C)]
struct SidebarHeader {
    title: *mut Widget,   // "EXPLORER" / "BOOKMARKS" / ...
    section: *mut Widget, // current folder (files view)
    files_btn: *mut Widget, // view switches
    bm_btn: *mut Widget,
    notes_btn: *mut Widget,
    remote_btn: *mut Widget,
    games_btn: *mut Widget,
    files_toolbar: *mut Widget, // action bar of each view
    bm_toolbar: *mut Widget,
    notes_toolbar: *mut Widget,
    remote_toolbar: *mut Widget,
    games_toolbar: *mut Widget,
    files_hidden_btn: *mut Widget, // hidden files toggle of the files view
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

unsafe fn grab_tree(app: *mut AppData) {
    if !(*app).tree_view.is_null() {
        gtk::gtk_widget_grab_focus((*app).tree_view);
    }
}

unsafe extern "C" fn on_sidebar_files_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }
    if explorer_set_view(app, SIDEBAR_VIEW_FILES) != FALSE {
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_FILES_CHANGED);
    } else {
        grab_tree(app);
    }
}

unsafe extern "C" fn on_sidebar_bm_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }
    if (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS {
        toggle_bookmarks_view(app);
    } else {
        grab_tree(app);
    }
}

unsafe extern "C" fn on_sidebar_notes_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }
    if (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
        toggle_notes_view(app);
    } else {
        grab_tree(app);
    }
}

unsafe extern "C" fn on_sidebar_remote_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }
    if (*app).sidebar_view != SIDEBAR_VIEW_REMOTE {
        toggle_remote_view(app);
    } else {
        grab_tree(app);
    }
}

unsafe extern "C" fn on_sidebar_games_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if app.is_null() {
        return;
    }
    if (*app).sidebar_view != SIDEBAR_VIEW_GAMES {
        toggle_games_view(app);
    } else {
        grab_tree(app);
    }
}

/// Clicking the view title ("EXPLORER", "BOOKMARKS"...) focuses the view's list
unsafe extern "C" fn on_sidebar_title_pressed(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                              data: *mut c_void) {
    let app = data as *mut AppData;
    if !app.is_null() {
        grab_tree(app);
    }
}

unsafe extern "C" fn on_sidebar_games_play_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if !app.is_null() {
        activate_selected_entry(app);
    }
}

/// A button's "clicked" handler calling `f(app)`
macro_rules! clicked {
    ($name:ident, $f:expr) => {
        unsafe extern "C" fn $name(_btn: *mut gtk::GtkButton, data: *mut c_void) {
            $f(data as *mut AppData);
        }
    };
}

clicked!(on_sidebar_remote_add_clicked, remote_add_dialog);
clicked!(on_sidebar_remote_new_folder_clicked, remote_new_folder_dialog);
clicked!(on_sidebar_remote_connect_clicked, remote_toggle_connect_selected);
clicked!(on_sidebar_remote_term_clicked, remote_open_terminal_selected);
clicked!(on_sidebar_remote_edit_clicked, remote_edit_dialog);
clicked!(on_sidebar_remote_delete_clicked, remote_delete_selected);
clicked!(on_sidebar_remote_refresh_clicked, remote_rescan);
clicked!(on_sidebar_files_new_file_clicked, create_new_file_in_tree);
clicked!(on_sidebar_files_new_folder_clicked, create_new_folder_in_tree);
clicked!(on_sidebar_files_hidden_clicked, toggle_hidden_files);
clicked!(on_sidebar_files_collapse_clicked, toggle_collapse_expand_files);
clicked!(on_sidebar_bm_add_clicked, bookmarks_add);
clicked!(on_sidebar_bm_new_folder_clicked, bookmarks_new_folder);
clicked!(on_sidebar_bm_edit_clicked, bookmarks_edit_selected);
clicked!(on_sidebar_bm_delete_clicked, bookmarks_delete_selected);
clicked!(on_sidebar_bm_collapse_clicked, bookmarks_toggle_collapse_expand);
clicked!(on_sidebar_notes_new_clicked, notes_new_note);
clicked!(on_sidebar_notes_new_notebook_clicked, notes_new_notebook);
clicked!(on_sidebar_notes_edit_clicked, notes_edit_selected);
clicked!(on_sidebar_notes_delete_clicked, notes_delete_selected);
clicked!(on_sidebar_remote_collapse_clicked, remote_toggle_collapse_expand);
clicked!(on_sidebar_notes_collapse_clicked, notes_toggle_collapse_expand);

// Collapse / expand toggles of the four toolbars. Each shows what a click
// does: pan-up "Collapse All" while something is expanded, else pan-down
// "Expand All". Refreshed (once per idle) whenever the explorer rows change.
const CB_FILES: usize = 0;
const CB_BOOKMARKS: usize = 1;
const CB_NOTES: usize = 2;
const CB_REMOTE: usize = 3;
const CB_COUNT: usize = 4;

struct CollapseButtons {
    app: *mut AppData,
    btn: [*mut Widget; CB_COUNT],
    collapse: [Gboolean; CB_COUNT], // state shown, valid once shown is TRUE
    shown: bool,
    model: *mut gio_ffi::GListModel, // watched list view model (ref)
    items_handler: c_ulong,
    idle_id: c_uint,
}


fn cb_tip(which: usize, collapse: bool) -> *const c_char {
    match (which, collapse) {
        (CB_BOOKMARKS, true) => tr_static("Collapse All Bookmark Folders"),
        (CB_BOOKMARKS, false) => tr_static("Expand All Bookmark Folders"),
        (CB_NOTES, true) => tr_static("Collapse All Notebooks"),
        (CB_NOTES, false) => tr_static("Expand All Notebooks"),
        (_, true) => tr_static("Collapse All Folders"),
        (_, false) => tr_static("Expand All Folders"),
    }
}

unsafe fn cb_any_expanded(app: *mut AppData, which: usize) -> Gboolean {
    match which {
        CB_FILES => files_any_expanded(app),
        CB_BOOKMARKS => bookmarks_any_expanded(app),
        CB_NOTES => notes_any_expanded(app),
        _ => remote_any_expanded(app),
    }
}

unsafe fn cb_update(cb: *mut CollapseButtons) {
    for i in 0..CB_COUNT {
        let collapse = cb_any_expanded((*cb).app, i);
        if (*cb).shown && (&(*cb).collapse)[i] == collapse {
            continue;
        }
        (&mut (*cb).collapse)[i] = collapse;
        let btn = (&(*cb).btn)[i];
        icon_button_set_content(btn, if collapse != FALSE { c"pan-up".as_ptr() } else { c"pan-down".as_ptr() },
                                null_mut());
        gtk::gtk_widget_set_tooltip_text(btn, cb_tip(i, collapse != FALSE));
    }
    (*cb).shown = true;
}

unsafe extern "C" fn cb_update_idle(data: *mut c_void) -> Gboolean {
    let cb = data as *mut CollapseButtons;
    (*cb).idle_id = 0;
    cb_update(cb);
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn cb_on_items_changed(_model: *mut gio_ffi::GListModel, _pos: c_uint, _removed: c_uint,
                                         _added: c_uint, data: *mut c_void) {
    let cb = data as *mut CollapseButtons;
    if (*cb).idle_id == 0 {
        (*cb).idle_id = glib::g_idle_add(Some(cb_update_idle), cb.cast());
    }
}

unsafe fn cb_unwatch_model(cb: *mut CollapseButtons) {
    if !(*cb).model.is_null() {
        gobject::g_signal_handler_disconnect((*cb).model.cast(), (*cb).items_handler);
        gobject::g_object_unref((*cb).model.cast());
        (*cb).model = null_mut();
        (*cb).items_handler = 0;
    }
}

/// The list view gets a new model when the workspace changes (data: the header)
unsafe extern "C" fn cb_on_model_changed(view: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                         data: *mut c_void) {
    let cb = gobject::g_object_get_data(data.cast(), c"collapse-buttons".as_ptr()) as *mut CollapseButtons;
    if cb.is_null() {
        return;
    }
    cb_unwatch_model(cb);
    let model = gtk::gtk_list_view_get_model(view.cast());
    if !model.is_null() {
        // NULL while the view is destroyed
        (*cb).model = gobject::g_object_ref(model.cast()).cast();
        type ItemsHandler = unsafe extern "C" fn(*mut gio_ffi::GListModel, c_uint, c_uint, c_uint, *mut c_void);
        (*cb).items_handler = connect((*cb).model.cast(), c"items-changed",
                                      cb_on_items_changed as ItemsHandler as *const (), cb.cast());
        cb_on_items_changed(null_mut(), 0, 0, 0, cb.cast());
    }
}

unsafe extern "C" fn cb_free(data: *mut c_void) {
    let cb = data as *mut CollapseButtons;
    cb_unwatch_model(cb);
    if (*cb).idle_id != 0 {
        glib::g_source_remove((*cb).idle_id);
    }
    drop(Box::from_raw(cb));
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

/// A frameless icon button of the header (sidebar-icon-btn), unfocusable
unsafe fn header_button(icon: &CStr) -> *mut Widget {
    let btn = icon_button_new(icon.as_ptr(), null_mut());
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_set_focusable(btn, FALSE);
    gtk::gtk_widget_add_css_class(btn, c"sidebar-icon-btn".as_ptr());
    btn
}

/// A header button with its tooltip and click handler, appended to row
unsafe fn action_button(row: *mut Widget, icon: &CStr, tip: *const c_char, on_clicked: ClickedHandler,
                        app: *mut AppData) -> *mut Widget {
    let btn = header_button(icon);
    gtk::gtk_widget_set_tooltip_text(btn, tip);
    connect(btn.cast(), c"clicked", on_clicked as *const (), app.cast());
    gtk::gtk_box_append(row.cast(), btn);
    btn
}

unsafe fn collapse_button_new(cb: *mut CollapseButtons, which: usize, on_clicked: ClickedHandler) -> *mut Widget {
    let btn = header_button(c"pan-up");
    connect(btn.cast(), c"clicked", on_clicked as *const (), (*cb).app.cast());
    (&mut (*cb).btn)[which] = btn;
    btn
}

/// A toolbar's section label (hidden), the first of its row
unsafe fn section_label(row: *mut Widget, name: Option<&CStr>) -> *mut Widget {
    let section = gtk::gtk_label_new(c"".as_ptr());
    match name {
        Some(n) => gtk::gtk_widget_set_name(section, n.as_ptr()),
        None => gtk::gtk_widget_add_css_class(section, c"sidebar-section-title".as_ptr()),
    }
    gtk::gtk_label_set_xalign(section.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(section.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(section, TRUE);
    gtk::gtk_widget_set_visible(section, FALSE);
    gtk::gtk_box_append(row.cast(), section);
    section
}

unsafe fn toolbar(name: &CStr) -> *mut Widget {
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_set_name(bar, name.as_ptr());
    bar
}

unsafe fn view_is(app: *mut AppData, view: c_int) -> bool {
    !app.is_null() && (*app).sidebar_view == view
}

/// VS Code-style explorer panel header: "EXPLORER" title + mini view icons + action bars
///
/// # Safety
/// `app` is NULL or the application's data, alive as long as the header.
#[no_mangle]
pub unsafe extern "C" fn create_sidebar_header(app: *mut AppData) -> *mut Widget {
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_name(header, c"sidebar-header".as_ptr());
    let cb = Box::into_raw(Box::new(CollapseButtons { app, btn: [null_mut(); CB_COUNT], collapse: [FALSE; CB_COUNT],
                                                      shown: false, model: null_mut(), items_handler: 0,
                                                      idle_id: 0 }));

    let title_row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_set_name(title_row, c"sidebar-title-row".as_ptr());

    let title = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_set_name(title, c"sidebar-title".as_ptr());
    gtk::gtk_label_set_xalign(title.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(title.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(title, TRUE);
    let title_click = gtk::gtk_gesture_click_new();
    type PressedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
    connect(title_click.cast(), c"pressed", on_sidebar_title_pressed as PressedHandler as *const (), app.cast());
    gtk::gtk_widget_add_controller(title, title_click.cast());
    gtk::gtk_box_append(title_row.cast(), title);

    let files_btn = action_button(title_row, c"folder", tr_static("Explorer (Ctrl+A)"), on_sidebar_files_clicked, app);
    let bm_btn = action_button(title_row, c"user-bookmarks", tr_static("Bookmarks (Ctrl+A)"), on_sidebar_bm_clicked,
                               app);
    let buf_btn = action_button(title_row, c"text-x-generic", tr_static("Notes (Ctrl+U)"), on_sidebar_notes_clicked,
                                app);
    let remote_btn = action_button(title_row, c"network-server", tr_static("Machines (Ctrl+Shift+R)"),
                                   on_sidebar_remote_clicked, app);
    let games_btn = action_button(title_row, c"applications-games", tr_static("Games (Game Mode)"),
                                  on_sidebar_games_clicked, app);
    gtk::gtk_widget_set_visible(games_btn, (!app.is_null() && (*app).game_mode_unlocked != FALSE) as Gboolean);

    let active = c"sidebar-icon-active".as_ptr();
    if view_is(app, SIDEBAR_VIEW_GAMES) {
        gtk::gtk_widget_add_css_class(games_btn, active);
    } else if view_is(app, SIDEBAR_VIEW_REMOTE) {
        gtk::gtk_widget_add_css_class(remote_btn, active);
    } else if view_is(app, SIDEBAR_VIEW_NOTES) {
        gtk::gtk_widget_add_css_class(buf_btn, active);
    } else if view_is(app, SIDEBAR_VIEW_BOOKMARKS) {
        gtk::gtk_widget_add_css_class(bm_btn, active);
    } else {
        gtk::gtk_widget_add_css_class(files_btn, active);
    }

    gtk::gtk_box_append(header.cast(), title_row);

    // 1. Files Explorer Toolbar: mini action icons
    let files_toolbar = toolbar(c"sidebar-files-toolbar");
    let section = section_label(files_toolbar, Some(c"sidebar-section"));
    action_button(files_toolbar, c"document-new", tr_static("New File (a)"), on_sidebar_files_new_file_clicked, app);
    action_button(files_toolbar, c"folder-new", tr_static("New Folder (Shift+A)"),
                  on_sidebar_files_new_folder_clicked, app);
    let files_hidden_btn = header_button(c"view-reveal");
    if !app.is_null() && (*app).show_hidden != FALSE {
        gtk::gtk_widget_add_css_class(files_hidden_btn, active);
    }
    gtk::gtk_widget_set_tooltip_text(files_hidden_btn, tr_static("Toggle Hidden Files (i / I)"));
    connect(files_hidden_btn.cast(), c"clicked", on_sidebar_files_hidden_clicked as ClickedHandler as *const (),
            app.cast());
    gtk::gtk_box_append(files_toolbar.cast(), files_hidden_btn);
    let files_collapse_btn = collapse_button_new(cb, CB_FILES, on_sidebar_files_collapse_clicked);
    gtk::gtk_box_append(files_toolbar.cast(), files_collapse_btn);
    gtk::gtk_widget_set_visible(files_toolbar, (app.is_null() || (*app).sidebar_view == SIDEBAR_VIEW_FILES) as Gboolean);
    gtk::gtk_box_append(header.cast(), files_toolbar);

    // 2. Bookmarks Toolbar: mini action icons
    let bm_toolbar = toolbar(c"sidebar-bm-toolbar");
    section_label(bm_toolbar, None);
    action_button(bm_toolbar, c"bookmark-new", tr_static("Add Bookmark (a)"), on_sidebar_bm_add_clicked, app);
    action_button(bm_toolbar, c"folder-new", tr_static("New Bookmark Folder (Shift+A)"),
                  on_sidebar_bm_new_folder_clicked, app);
    action_button(bm_toolbar, c"document-edit", tr_static("Edit Selected (F2 / r)"), on_sidebar_bm_edit_clicked, app);
    action_button(bm_toolbar, c"user-trash", tr_static("Delete Selected (d / Delete)"), on_sidebar_bm_delete_clicked,
                  app);
    let bm_collapse_btn = collapse_button_new(cb, CB_BOOKMARKS, on_sidebar_bm_collapse_clicked);
    gtk::gtk_box_append(bm_toolbar.cast(), bm_collapse_btn);
    gtk::gtk_widget_set_visible(bm_toolbar, view_is(app, SIDEBAR_VIEW_BOOKMARKS) as Gboolean);
    gtk::gtk_box_append(header.cast(), bm_toolbar);

    // 3. Buffers Toolbar: mini action icons
    let buf_toolbar = toolbar(c"sidebar-buf-toolbar");
    section_label(buf_toolbar, None);
    action_button(buf_toolbar, c"document-new", tr_static("New Note (a)"), on_sidebar_notes_new_clicked, app);
    action_button(buf_toolbar, c"folder-new", tr_static("New Notebook (Shift+A)"),
                  on_sidebar_notes_new_notebook_clicked, app);
    action_button(buf_toolbar, c"document-edit", tr_static("Edit Selected (F2 / r)"), on_sidebar_notes_edit_clicked,
                  app);
    action_button(buf_toolbar, c"user-trash", tr_static("Move to Trash / Delete (d / Delete)"),
                  on_sidebar_notes_delete_clicked, app);
    let collapse_note_btn = collapse_button_new(cb, CB_NOTES, on_sidebar_notes_collapse_clicked);
    gtk::gtk_box_append(buf_toolbar.cast(), collapse_note_btn);
    gtk::gtk_widget_set_visible(buf_toolbar, view_is(app, SIDEBAR_VIEW_NOTES) as Gboolean);
    gtk::gtk_box_append(header.cast(), buf_toolbar);

    // 4. Remote SSH Toolbar: mini action icons
    let remote_toolbar = toolbar(c"sidebar-remote-toolbar");
    section_label(remote_toolbar, None);
    action_button(remote_toolbar, c"list-add", tr_static("Add Remote Machine (a)"), on_sidebar_remote_add_clicked,
                  app);
    action_button(remote_toolbar, c"folder-new", tr_static("New Remote Folder (Shift+A)"),
                  on_sidebar_remote_new_folder_clicked, app);
    action_button(remote_toolbar, c"document-edit", tr_static("Edit Remote Machine (F2 / r)"),
                  on_sidebar_remote_edit_clicked, app);
    action_button(remote_toolbar, c"user-trash", tr_static("Delete Remote Machine (d / Delete)"),
                  on_sidebar_remote_delete_clicked, app);
    action_button(remote_toolbar, c"network-transmit-receive", tr_static("Connect / Disconnect Selected (c)"),
                  on_sidebar_remote_connect_clicked, app);
    action_button(remote_toolbar, c"utilities-terminal", tr_static("Open Remote SSH Terminal (t)"),
                  on_sidebar_remote_term_clicked, app);
    action_button(remote_toolbar, c"view-refresh", tr_static("Re-scan ~/.ssh/config (F5)"),
                  on_sidebar_remote_refresh_clicked, app);
    let remote_collapse_btn = collapse_button_new(cb, CB_REMOTE, on_sidebar_remote_collapse_clicked);
    gtk::gtk_box_append(remote_toolbar.cast(), remote_collapse_btn);
    gtk::gtk_widget_set_visible(remote_toolbar, view_is(app, SIDEBAR_VIEW_REMOTE) as Gboolean);
    gtk::gtk_box_append(header.cast(), remote_toolbar);

    // 5. Games Toolbar
    let games_toolbar = toolbar(c"sidebar-games-toolbar");
    action_button(games_toolbar, c"media-playback-start", tr_static("Play Selected Game (Enter)"),
                  on_sidebar_games_play_clicked, app);
    gtk::gtk_widget_set_visible(games_toolbar, view_is(app, SIDEBAR_VIEW_GAMES) as Gboolean);
    gtk::gtk_box_append(header.cast(), games_toolbar);

    if !app.is_null() {
        let mut h = (*app).sidebar_header as *mut SidebarHeader;
        if h.is_null() {
            h = glib::g_malloc0(std::mem::size_of::<SidebarHeader>()) as *mut SidebarHeader;
            (*app).sidebar_header = h.cast();
        }
        let h = &mut *h;
        h.title = title;
        h.section = section;
        h.files_btn = files_btn;
        h.bm_btn = bm_btn;
        h.notes_btn = buf_btn;
        h.remote_btn = remote_btn;
        h.games_btn = games_btn;
        h.files_toolbar = files_toolbar;
        h.bm_toolbar = bm_toolbar;
        h.notes_toolbar = buf_toolbar;
        h.remote_toolbar = remote_toolbar;
        h.games_toolbar = games_toolbar;
        h.files_hidden_btn = files_hidden_btn;
    }
    gobject::g_object_set_data_full(header.cast(), c"collapse-buttons".as_ptr(), cb.cast(), Some(cb_free));
    if !app.is_null() && !(*app).tree_view.is_null() {
        // Disconnected when the header goes (it owns cb)
        type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
        let handler = std::mem::transmute::<NotifyHandler, unsafe extern "C" fn()>(cb_on_model_changed);
        gobject::g_signal_connect_object((*app).tree_view.cast(), c"notify::model".as_ptr(), Some(handler),
                                         header.cast(), 0);
        cb_on_model_changed((*app).tree_view.cast(), null_mut(), header.cast());
    }
    cb_update(cb);
    header
}

unsafe fn set_active(button: *mut Widget, active: bool) {
    if active {
        gtk::gtk_widget_add_css_class(button, c"sidebar-icon-active".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(button, c"sidebar-icon-active".as_ptr());
    }
}

/// Show the current view in the header (title, active switch, its action
/// bar, hidden files toggle, folder section); FALSE before create_sidebar_header()
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn sidebar_header_update(app: *mut AppData) -> Gboolean {
    let h = if app.is_null() { null_mut() } else { (*app).sidebar_header as *mut SidebarHeader };
    if h.is_null() {
        return FALSE;
    }
    let h = &*h;
    let view = (*app).sidebar_view;
    let files = view == SIDEBAR_VIEW_FILES;
    let bookmarks = view == SIDEBAR_VIEW_BOOKMARKS;
    let notes = view == SIDEBAR_VIEW_NOTES;
    let remote = view == SIDEBAR_VIEW_REMOTE;
    let games = view == SIDEBAR_VIEW_GAMES;

    let title = if notes {
        tr_static("NOTES")
    } else if bookmarks {
        tr_static("BOOKMARKS")
    } else if remote {
        tr_static("MACHINES")
    } else if games {
        tr_static("GAMES")
    } else {
        tr_static("EXPLORER")
    };
    gtk::gtk_label_set_text(h.title.cast(), title);

    set_active(h.files_btn, files);
    set_active(h.bm_btn, bookmarks);
    set_active(h.notes_btn, notes);
    set_active(h.remote_btn, remote);
    gtk::gtk_widget_set_visible(h.games_btn, (*app).game_mode_unlocked);
    set_active(h.games_btn, games);
    gtk::gtk_widget_set_visible(h.files_toolbar, files as Gboolean);
    gtk::gtk_widget_set_visible(h.bm_toolbar, bookmarks as Gboolean);
    gtk::gtk_widget_set_visible(h.notes_toolbar, notes as Gboolean);
    gtk::gtk_widget_set_visible(h.remote_toolbar, remote as Gboolean);
    gtk::gtk_widget_set_visible(h.games_toolbar, games as Gboolean);
    set_active(h.files_hidden_btn, (*app).show_hidden != FALSE);

    if !(*app).base_dir.is_null() {
        let base = remote_path_display_name(app, (*app).base_dir);
        let upper = glib::g_utf8_strup(base, -1);
        let section = glib::g_strdup_printf(c"▾ %s".as_ptr(), upper);
        gtk::gtk_label_set_text(h.section.cast(), section);
        let shown = remote_path_display(app, (*app).base_dir);
        gtk::gtk_widget_set_tooltip_text(h.section, shown);
        glib::g_free(shown.cast());
        glib::g_free(section.cast());
        glib::g_free(upper.cast());
        glib::g_free(base.cast());
    }
    TRUE
}

/// Forget the header's widgets (at exit)
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn sidebar_free(app: *mut AppData) {
    glib::g_free((*app).sidebar_header);
    (*app).sidebar_header = null_mut();
}
