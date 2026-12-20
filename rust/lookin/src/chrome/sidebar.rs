//! Explorer panel header (chrome/sidebar.rs): view switcher buttons
//! (files, bookmarks, notes, remote, games) and per-view action toolbars.

use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_slots::Held;
use crate::core::app_types::{app_static, AppData};
use crate::core::remote_path;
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
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::notes::notes_actions::{
    notes_any_expanded, notes_delete_selected, notes_edit_selected, notes_new_note, notes_new_notebook,
    notes_toggle_collapse_expand,
};
use crate::theme::icons::{icon_button, icon_button_content};
use gtk4 as gtk;
use gtk4::ffi::GtkWidget;
use gtk4::gio;
use gtk4::glib::{self, translate::from_glib_borrow, SignalHandlerId, SourceId};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

type Gboolean = glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

use crate::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_GAMES,
                             SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};

/// Private to this file: the header's widgets updated by
/// sidebar_header_update() (in the application's Ext, see HeaderSlot)
struct SidebarHeader {
    title: gtk::Label,   // "EXPLORER" / "BOOKMARKS" / ...
    section: gtk::Label, // current folder (files view)
    files_btn: gtk::Button, // view switches
    bm_btn: gtk::Button,
    notes_btn: gtk::Button,
    remote_btn: gtk::Button,
    games_btn: gtk::Button,
    files_toolbar: gtk::Box, // action bar of each view
    bm_toolbar: gtk::Box,
    notes_toolbar: gtk::Box,
    remote_toolbar: gtk::Box,
    games_toolbar: gtk::Box,
    files_hidden_btn: gtk::Button, // hidden files toggle of the files view
}

/// The header of the application (None: not made yet)
type HeaderSlot = Held<Rc<SidebarHeader>>;

/// The application's state, read (None for NULL)
fn app_ref<'a>(app: *mut AppData) -> Option<&'a AppData> {
    // SAFETY: NULL or the application, alive as long as its widgets
    unsafe { app.as_ref() }
}

/// An explorer action of the application as a closure
fn raw(f: unsafe extern "C" fn(*mut AppData)) -> impl Fn(*mut AppData) {
    // SAFETY: the actions take NULL or the application, alive as long as
    // the header (create_sidebar_header())
    move |app| unsafe { f(app) }
}

/// A Gboolean query of the application as a closure
fn raw_query(f: unsafe extern "C" fn(*mut AppData) -> Gboolean) -> impl Fn(*mut AppData) -> bool {
    // SAFETY: as raw()
    move |app| unsafe { f(app) != FALSE }
}

fn tree_view(app: *mut AppData) -> Option<gtk::Widget> {
    let w = app_ref(app).map_or(null_mut(), |a| a.tree_view);
    // SAFETY: NULL or the explorer's list view, alive for the call
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

fn grab_tree(app: *mut AppData) {
    if let Some(tree) = tree_view(app) {
        tree.grab_focus();
    }
}

fn view_is(app: *mut AppData, view: c_int) -> bool {
    app_ref(app).is_some_and(|a| a.sidebar_view.get() == view)
}

fn on_files_clicked(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    // SAFETY: the application
    unsafe {
        if explorer_set_view(app, SIDEBAR_VIEW_FILES) != FALSE {
            app_emit(app, APP_EVENT_CHROME_CHANGED);
            app_emit(app, APP_EVENT_FILES_CHANGED);
        } else {
            grab_tree(app);
        }
    }
}

/// A view switch: to view (toggle), or the focus in it when shown
fn switch_to(app: *mut AppData, view: c_int, toggle: impl Fn(*mut AppData)) {
    if app.is_null() {
        return;
    }
    if !view_is(app, view) {
        toggle(app);
    } else {
        grab_tree(app);
    }
}

// Collapse / expand toggles of the four toolbars. Each shows what a click
// does: pan-up "Collapse All" while something is expanded, else pan-down
// "Expand All". Refreshed (once per idle) whenever the explorer rows change.
const CB_FILES: usize = 0;
const CB_BOOKMARKS: usize = 1;
const CB_NOTES: usize = 2;
const CB_COUNT: usize = 4;

/// Held by the header
struct CollapseButtons {
    app: *mut AppData,
    btn: RefCell<Vec<gtk::Button>>,
    collapse: [Cell<bool>; CB_COUNT], // state shown, valid once shown is true
    shown: Cell<bool>,
    model: RefCell<Option<(gio::ListModel, SignalHandlerId)>>, // watched list view model
    idle: RefCell<Option<SourceId>>,
}

impl Drop for CollapseButtons {
    fn drop(&mut self) {
        self.unwatch_model();
        if let Some(id) = self.idle.take() {
            id.remove();
        }
    }
}

impl CollapseButtons {
    fn unwatch_model(&self) {
        if let Some((model, id)) = self.model.take() {
            model.disconnect(id);
        }
    }
}

fn cb_tip(which: usize, collapse: bool) -> String {
    let t = match (which, collapse) {
        (CB_BOOKMARKS, true) => tr("Collapse All Bookmark Folders"),
        (CB_BOOKMARKS, false) => tr("Expand All Bookmark Folders"),
        (CB_NOTES, true) => tr("Collapse All Notebooks"),
        (CB_NOTES, false) => tr("Expand All Notebooks"),
        (_, true) => tr("Collapse All Folders"),
        (_, false) => tr("Expand All Folders"),
    };
    t.to_string_lossy().into_owned()
}

fn cb_any_expanded(app: *mut AppData, which: usize) -> bool {
    match which {
        CB_FILES => raw_query(files_any_expanded)(app),
        CB_BOOKMARKS => bookmarks_any_expanded(app),
        CB_NOTES => raw_query(notes_any_expanded)(app),
        _ => remote_any_expanded(app), // the Machines view (3)
    }
}

fn cb_update(cb: &CollapseButtons) {
    let buttons = cb.btn.borrow().clone();
    for (i, btn) in buttons.iter().enumerate() {
        let collapse = cb_any_expanded(cb.app, i);
        if cb.shown.get() && cb.collapse[i].get() == collapse {
            continue;
        }
        cb.collapse[i].set(collapse);
        icon_button_content(btn, if collapse { c"pan-up" } else { c"pan-down" }, None);
        btn.set_tooltip_text(Some(&cb_tip(i, collapse)));
    }
    cb.shown.set(true);
}

fn cb_on_items_changed(cb: &Rc<CollapseButtons>) {
    if cb.idle.borrow().is_some() {
        return;
    }
    let weak = Rc::downgrade(cb);
    let id = glib::idle_add_local(move || {
        if let Some(cb) = weak.upgrade() {
            cb.idle.take();
            cb_update(&cb);
        }
        glib::ControlFlow::Break
    });
    cb.idle.replace(Some(id));
}

/// The list view gets a new model when the workspace changes
fn cb_on_model_changed(cb: &Rc<CollapseButtons>, view: &gtk::Widget) {
    cb.unwatch_model();
    // None while the view is destroyed
    let Some(model) = view.downcast_ref::<gtk::ListView>().and_then(|v| v.model()) else { return };
    let model = model.upcast::<gio::ListModel>();
    let weak = Rc::downgrade(cb);
    let id = model.connect_items_changed(move |_, _, _, _| {
        if let Some(cb) = weak.upgrade() {
            cb_on_items_changed(&cb);
        }
    });
    cb.model.replace(Some((model, id)));
    cb_on_items_changed(cb);
}

/// A frameless icon button of the header (sidebar-icon-btn), unfocusable
fn header_button(icon: &CStr) -> gtk::Button {
    let btn = icon_button(icon, None);
    btn.set_has_frame(false);
    btn.set_focusable(false);
    btn.add_css_class("sidebar-icon-btn");
    btn
}

/// A header button with its tooltip and click action, appended to row
fn action_button(row: &gtk::Box, icon: &CStr, tip: &str, app: *mut AppData, action: impl Fn(*mut AppData) + 'static)
                 -> gtk::Button {
    let btn = header_button(icon);
    btn.set_tooltip_text(Some(tip));
    btn.connect_clicked(move |_| action(app));
    row.append(&btn);
    btn
}

fn collapse_button_new(cb: &CollapseButtons, action: impl Fn(*mut AppData) + 'static) -> gtk::Button {
    let btn = header_button(c"pan-up");
    let app = cb.app;
    btn.connect_clicked(move |_| action(app));
    cb.btn.borrow_mut().push(btn.clone());
    btn
}

/// A toolbar's section label (hidden), the first of its row
fn section_label(row: &gtk::Box, name: Option<&str>) -> gtk::Label {
    let section = gtk::Label::new(Some(""));
    match name {
        Some(n) => section.set_widget_name(n),
        None => section.add_css_class("sidebar-section-title"),
    }
    section.set_xalign(0.0);
    section.set_ellipsize(gtk::pango::EllipsizeMode::End);
    section.set_hexpand(true);
    section.set_visible(false);
    row.append(&section);
    section
}

fn toolbar(name: &str) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bar.set_widget_name(name);
    bar
}

fn t(msgid_translated: std::ffi::CString) -> String {
    msgid_translated.to_string_lossy().into_owned()
}

/// The header (see create_sidebar_header())
pub fn sidebar_header_new(app: *mut AppData) -> gtk::Box {
    let header = gtk::Box::new(gtk::Orientation::Vertical, 0);
    header.set_widget_name("sidebar-header");
    let cb = Rc::new(CollapseButtons {
        app,
        btn: RefCell::new(Vec::new()),
        collapse: Default::default(),
        shown: Cell::new(false),
        model: RefCell::new(None),
        idle: RefCell::new(None),
    });

    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    title_row.set_widget_name("sidebar-title-row");

    let title = gtk::Label::new(Some(""));
    title.set_widget_name("sidebar-title");
    title.set_xalign(0.0);
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_hexpand(true);
    // Clicking the view title ("EXPLORER", "BOOKMARKS"...) focuses the view's list
    let title_click = gtk::GestureClick::new();
    title_click.connect_pressed(move |_, _, _, _| {
        if !app.is_null() {
            grab_tree(app);
        }
    });
    title.add_controller(title_click);
    title_row.append(&title);

    let files_btn = action_button(&title_row, c"folder", &t(tr("Explorer (Ctrl+A)")), app, on_files_clicked);
    let bm_btn = action_button(&title_row, c"user-bookmarks", &t(tr("Bookmarks (Ctrl+A)")), app, |app| {
        switch_to(app, SIDEBAR_VIEW_BOOKMARKS, raw(toggle_bookmarks_view))
    });
    let buf_btn = action_button(&title_row, c"text-x-generic", &t(tr("Notes (Ctrl+U)")), app, |app| {
        switch_to(app, SIDEBAR_VIEW_NOTES, raw(toggle_notes_view))
    });
    let remote_btn = action_button(&title_row, c"network-server", &t(tr("Machines (Ctrl+Shift+R)")), app, |app| {
        switch_to(app, SIDEBAR_VIEW_REMOTE, raw(toggle_remote_view))
    });
    let games_btn = action_button(&title_row, c"applications-games", &t(tr("Games (Game Mode)")), app, |app| {
        switch_to(app, SIDEBAR_VIEW_GAMES, raw(toggle_games_view))
    });
    games_btn.set_visible(app_ref(app).is_some_and(|a| a.game_mode_unlocked.get()));

    let active = "sidebar-icon-active";
    if view_is(app, SIDEBAR_VIEW_GAMES) {
        games_btn.add_css_class(active);
    } else if view_is(app, SIDEBAR_VIEW_REMOTE) {
        remote_btn.add_css_class(active);
    } else if view_is(app, SIDEBAR_VIEW_NOTES) {
        buf_btn.add_css_class(active);
    } else if view_is(app, SIDEBAR_VIEW_BOOKMARKS) {
        bm_btn.add_css_class(active);
    } else {
        files_btn.add_css_class(active);
    }

    header.append(&title_row);

    // 1. Files Explorer Toolbar: mini action icons
    let files_toolbar = toolbar("sidebar-files-toolbar");
    let section = section_label(&files_toolbar, Some("sidebar-section"));
    action_button(&files_toolbar, c"document-new", &t(tr("New File (a)")), app, raw(create_new_file_in_tree));
    action_button(&files_toolbar, c"folder-new", &t(tr("New Folder (Shift+A)")), app, raw(create_new_folder_in_tree));
    let files_hidden_btn = header_button(c"view-reveal");
    if app_ref(app).is_some_and(|a| a.show_hidden.get()) {
        files_hidden_btn.add_css_class(active);
    }
    files_hidden_btn.set_tooltip_text(Some(&t(tr("Toggle Hidden Files (i / I)"))));
    let hidden = raw(toggle_hidden_files);
    files_hidden_btn.connect_clicked(move |_| hidden(app));
    files_toolbar.append(&files_hidden_btn);
    files_toolbar.append(&collapse_button_new(&cb, raw(toggle_collapse_expand_files)));
    files_toolbar.set_visible(app_ref(app).is_none_or(|a| a.sidebar_view.get() == SIDEBAR_VIEW_FILES));
    header.append(&files_toolbar);

    // 2. Bookmarks Toolbar: mini action icons
    let bm_toolbar = toolbar("sidebar-bm-toolbar");
    section_label(&bm_toolbar, None);
    action_button(&bm_toolbar, c"bookmark-new", &t(tr("Add Bookmark (a)")), app, bookmarks_add);
    action_button(&bm_toolbar, c"folder-new", &t(tr("New Bookmark Folder (Shift+A)")), app, bookmarks_new_folder);
    action_button(&bm_toolbar, c"document-edit", &t(tr("Edit Selected (F2 / r)")), app, bookmarks_edit_selected);
    action_button(&bm_toolbar, c"user-trash", &t(tr("Delete Selected (d / Delete)")), app, bookmarks_delete_selected);
    bm_toolbar.append(&collapse_button_new(&cb, bookmarks_toggle_collapse_expand));
    bm_toolbar.set_visible(view_is(app, SIDEBAR_VIEW_BOOKMARKS));
    header.append(&bm_toolbar);

    // 3. Buffers Toolbar: mini action icons
    let buf_toolbar = toolbar("sidebar-buf-toolbar");
    section_label(&buf_toolbar, None);
    action_button(&buf_toolbar, c"document-new", &t(tr("New Note (a)")), app, raw(notes_new_note));
    action_button(&buf_toolbar, c"folder-new", &t(tr("New Notebook (Shift+A)")), app, raw(notes_new_notebook));
    action_button(&buf_toolbar, c"document-edit", &t(tr("Edit Selected (F2 / r)")), app, raw(notes_edit_selected));
    action_button(&buf_toolbar, c"user-trash", &t(tr("Move to Trash / Delete (d / Delete)")), app,
                  raw(notes_delete_selected));
    buf_toolbar.append(&collapse_button_new(&cb, raw(notes_toggle_collapse_expand)));
    buf_toolbar.set_visible(view_is(app, SIDEBAR_VIEW_NOTES));
    header.append(&buf_toolbar);

    // 4. Remote SSH Toolbar: mini action icons
    let remote_toolbar = toolbar("sidebar-remote-toolbar");
    section_label(&remote_toolbar, None);
    action_button(&remote_toolbar, c"list-add", &t(tr("Add Remote Machine (a)")), app, remote_add_dialog);
    action_button(&remote_toolbar, c"folder-new", &t(tr("New Remote Folder (Shift+A)")), app,
                  remote_new_folder_dialog);
    action_button(&remote_toolbar, c"document-edit", &t(tr("Edit Remote Machine (F2 / r)")), app,
                  remote_edit_dialog);
    action_button(&remote_toolbar, c"user-trash", &t(tr("Delete Remote Machine (d / Delete)")), app,
                  remote_delete_selected);
    action_button(&remote_toolbar, c"network-transmit-receive", &t(tr("Connect / Disconnect Selected (c)")), app,
                  remote_toggle_connect_selected);
    action_button(&remote_toolbar, c"utilities-terminal", &t(tr("Open Remote SSH Terminal (t)")), app,
                  remote_open_terminal_selected);
    action_button(&remote_toolbar, c"view-refresh", &t(tr("Re-scan ~/.ssh/config (F5)")), app, remote_rescan);
    remote_toolbar.append(&collapse_button_new(&cb, remote_toggle_collapse_expand));
    remote_toolbar.set_visible(view_is(app, SIDEBAR_VIEW_REMOTE));
    header.append(&remote_toolbar);

    // 5. Games Toolbar
    let games_toolbar = toolbar("sidebar-games-toolbar");
    action_button(&games_toolbar, c"media-playback-start", &t(tr("Play Selected Game (Enter)")), app, |app| {
        if !app.is_null() {
            raw(activate_selected_entry)(app);
        }
    });
    games_toolbar.set_visible(view_is(app, SIDEBAR_VIEW_GAMES));
    header.append(&games_toolbar);

    if !app.is_null() {
        let h = Rc::new(SidebarHeader {
            title,
            section,
            files_btn,
            bm_btn,
            notes_btn: buf_btn,
            remote_btn,
            games_btn,
            files_toolbar,
            bm_toolbar,
            notes_toolbar: buf_toolbar,
            remote_toolbar,
            games_toolbar,
            files_hidden_btn,
        });
        // The header of an earlier call replaced
        app_static(app).ext.get_or_init::<HeaderSlot>().set(Some(h));
    }
    set_rust_data(&header, "collapse-buttons", cb.clone());
    if let Some(tree) = tree_view(app) {
        // Disconnected when the header goes (it holds cb)
        let weak_header = header.downgrade();
        let id = tree.connect_notify_local(Some("model"), move |view, _| {
            if let Some(cb) = weak_header.upgrade().and_then(|h| rust_data::<_, CollapseButtons>(&h, "collapse-buttons")) {
                cb_on_model_changed(&cb, view);
            }
        });
        let handler = Cell::new(Some(id));
        let weak_tree = tree.downgrade();
        header.connect_destroy(move |_| {
            if let (Some(tree), Some(id)) = (weak_tree.upgrade(), handler.take()) {
                tree.disconnect(id);
            }
        });
        cb_on_model_changed(&cb, &tree);
    }
    cb_update(&cb);
    header
}

/// VS Code-style explorer panel header: "EXPLORER" title + mini view icons
/// + action bars (floating, as gtk_box_new() returns it)
///
/// # Safety
/// `app` is NULL or the application's data, alive as long as the header.
pub unsafe extern "C" fn create_sidebar_header(app: *mut AppData) -> *mut GtkWidget {
    crate::gtk_glue::adopt();
    crate::gtk_glue::to_c(sidebar_header_new(app))
}

fn set_active(button: &gtk::Button, active: bool) {
    if active {
        button.add_css_class("sidebar-icon-active");
    } else {
        button.remove_css_class("sidebar-icon-active");
    }
}

/// The folder section's text and tooltip: "▾ NAME", the full path
fn section_texts(app: *mut AppData, base_dir: *const c_char) -> (String, String) {
    // SAFETY: a path of the application: NULL or a C string
    let base_dir = unsafe { crate::glib::cstr(base_dir) };
    let (base, shown) = base_dir.map_or_else(Default::default, |b| {
        (remote_path::display_name(app, b).unwrap_or_default(), remote_path::display(app, b))
    });
    let upper = crate::glib::utf8_strup(&base);
    (format!("▾ {}", String::from_utf8_lossy(&upper)), String::from_utf8_lossy(&shown).into_owned())
}

/// Show the current view in the header (title, active switch, its action
/// bar, hidden files toggle, folder section); FALSE before create_sidebar_header()
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn sidebar_header_update(app: *mut AppData) -> Gboolean {
    let Some(a) = app_ref(app) else { return FALSE };
    let Some(h) = a.ext.get::<HeaderSlot>().and_then(|slot| slot.get()) else { return FALSE };
    let view = a.sidebar_view.get();
    let files = view == SIDEBAR_VIEW_FILES;
    let bookmarks = view == SIDEBAR_VIEW_BOOKMARKS;
    let notes = view == SIDEBAR_VIEW_NOTES;
    let remote = view == SIDEBAR_VIEW_REMOTE;
    let games = view == SIDEBAR_VIEW_GAMES;

    let title = if notes {
        tr("NOTES")
    } else if bookmarks {
        tr("BOOKMARKS")
    } else if remote {
        tr("MACHINES")
    } else if games {
        tr("GAMES")
    } else {
        tr("EXPLORER")
    };
    h.title.set_text(&title.to_string_lossy());

    set_active(&h.files_btn, files);
    set_active(&h.bm_btn, bookmarks);
    set_active(&h.notes_btn, notes);
    set_active(&h.remote_btn, remote);
    h.games_btn.set_visible(a.game_mode_unlocked.get());
    set_active(&h.games_btn, games);
    h.files_toolbar.set_visible(files);
    h.bm_toolbar.set_visible(bookmarks);
    h.notes_toolbar.set_visible(notes);
    h.remote_toolbar.set_visible(remote);
    h.games_toolbar.set_visible(games);
    set_active(&h.files_hidden_btn, a.show_hidden.get());

    if !a.base_dir.is_null() {
        let (section, shown) = section_texts(app, a.base_dir);
        h.section.set_text(&section);
        h.section.set_tooltip_text(Some(&shown));
    }
    TRUE
}

/// Forget the header's widgets (at exit)
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn sidebar_free(app: *mut AppData) {
    drop(app_static(app).ext.take::<HeaderSlot>());
}

/// The header's state is made (for the tests: made by
/// create_sidebar_header(), gone after sidebar_free())
pub fn sidebar_has_header(app: *mut AppData) -> bool {
    app_static(app).ext.get::<HeaderSlot>().is_some_and(|slot| slot.is_set())
}
