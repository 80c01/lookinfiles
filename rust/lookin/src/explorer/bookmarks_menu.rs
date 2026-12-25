//! The bookmarks view's activation, keys and right-click menu
//! (explorer/bookmarks.rs); the tree and its actions are in bookmarks.rs.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::core::nav_keys::NavPrefix;
use crate::core::view_modes::SidebarView;
use crate::explorer::bookmark_dialog::bookmark_message;
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::bookmarks::{
    bm_delete_node, bm_find_row_by_id, bm_selected_node, bm_with, bookmarks_add, bookmarks_delete_selected,
    bookmarks_edit_selected, bookmarks_loaded, bookmarks_move_selected, bookmarks_new_folder,
    bookmarks_toggle_collapse_expand, bookmarks_toggle_sort,
};
use crate::explorer::file_list_nav::navigate_to_path;
use crate::explorer::tree_nav::{explorer_view, tree_nav_select, tree_nav_set_view, tree_nav_tree};
use crate::gettext::{tr, tr_static_cstr};
use crate::preview::browser::{browser_available, browser_open};
use crate::preview::web_address::web_address_is_web;
use crate::search::deep_search_store::deep_search_target_id;
use crate::workspace::session_store::session_target_id;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};

use gtk4::gdk::ffi::GDK_ALT_MASK;
/// GDK keys and modifiers
use gtk4::gdk::ffi::GDK_CONTROL_MASK;
const KEY_A_UPPER: c_uint = 0x041;
const KEY_D_UPPER: c_uint = 0x044;
const KEY_J_UPPER: c_uint = 0x04a;
const KEY_K_UPPER: c_uint = 0x04b;
const KEY_A: c_uint = gtk4::gdk::ffi::GDK_KEY_a as c_uint;
const KEY_D: c_uint = gtk4::gdk::ffi::GDK_KEY_d as c_uint;
const KEY_R: c_uint = gtk4::gdk::ffi::GDK_KEY_r as c_uint;
const KEY_F2: c_uint = gtk4::gdk::ffi::GDK_KEY_F2 as c_uint;
const KEY_DELETE: c_uint = 0xffff;
const KEY_KP_DELETE: c_uint = 0xff9f;

/// What a command of the menu of a bookmark does
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum BookmarkAction {
    Open = 1,
    Add,
    AddFolder,
    Edit,
    Delete,
    MoveUp,
    MoveDown,
    Sort,
    Collapse,
    SaveWorkspace,
}

/// Open the selected bookmark: a folder toggled, a saved workspace or
/// search opened, a web page in a browser tab, a URI with the default
/// application, a path in the files view (a missing one offered for removal)
pub fn bookmarks_activate_selected(app: App) {
    let Some(at) = bm_selected_node(app) else {
        return;
    };
    let Some((folder, id, name, target)) = bm_with(app, |b| {
        let it = b.item(&at);
        (it.folder, it.id, it.name.clone(), it.target.clone())
    }) else {
        return;
    };
    if folder {
        if let (Some(tree), Some(row)) = (tree_nav_tree(app), bm_find_row_by_id(app, id)) {
            tree.toggle_expanded(&row);
        }
        return;
    }

    // A saved workspace opens in a new workspace (session_bookmark.rs)
    if session_target_id(&target).is_some() {
        app.session_open_target.set(Some(&target));
        emit(app, AppEvent::OpenWorkspaceBookmark);
        return;
    }

    // A saved deep search opens the Deep Search tab and runs it
    // (deep_search_bookmark.rs)
    if deep_search_target_id(&target).is_some() {
        app.deep_search_open_target.set(Some(&target));
        emit(app, AppEvent::OpenSearchBookmark);
        return;
    }

    // Web pages in a browser tab when there are browser tabs
    if browser_available() && web_address_is_web(&target) {
        browser_open(app, Some(&target));
        return;
    }
    if bookmark_target_is_uri(&target) {
        if let Err(e) = crate::test_hooks::launch_default_for_uri(&text(&target)) {
            let reason = e.message();
            let msg =
                crate::glib::printf_strs(tr_static_cstr("Could not open “%s”:\n%s"), &[&target, reason.as_bytes()]);
            bookmark_message(app, &tr_text("Open Bookmark"), &text(&msg), &tr_text("_Close"), None);
        }
        return;
    }

    // g_file_test(G_FILE_TEST_EXISTS)
    if !crate::glib::path_from_bytes(&target).exists() {
        let msg = crate::glib::printf_strs(
            tr_static_cstr("The location of “%s” no longer exists:\n%s\n\nRemove this bookmark?"),
            &[&name, &target],
        );
        if bookmark_message(
            app,
            &tr_text("Missing Location"),
            &text(&msg),
            &tr_text("_Remove"),
            Some(&tr_text("_Keep")),
        ) {
            // The item where it is now (the dialog's main loop may have
            // changed the tree)
            if let Some(at) = bm_with(app, |b| b.find_by_id(id)).flatten() {
                bm_delete_node(app, &at, false);
            }
        }
        return;
    }

    tree_nav_set_view(app, SidebarView::Files);
    navigate_to_path(app, &target);
}

/// Keys specific to the bookmarks view; returns true when consumed
pub fn bookmarks_handle_key(app: App, keyval: c_uint, state: c_uint) -> bool {
    if explorer_view(app) != SidebarView::Bookmarks {
        return false;
    }
    let ctrl = state & GDK_CONTROL_MASK != 0;
    if state & GDK_ALT_MASK != 0 {
        return false;
    }
    match keyval {
        KEY_A => {
            if ctrl {
                return false; // Ctrl+A: switch view
            }
            bookmarks_add(app);
        }
        KEY_A_UPPER => {
            if ctrl {
                return false;
            }
            bookmarks_new_folder(app);
        }
        KEY_R | KEY_F2 => bookmarks_edit_selected(app),
        KEY_D | KEY_D_UPPER => {
            if ctrl {
                bookmarks_add(app);
            } else {
                bookmarks_delete_selected(app);
            }
        }
        KEY_DELETE | KEY_KP_DELETE => bookmarks_delete_selected(app),
        KEY_J_UPPER => {
            if ctrl {
                return false;
            }
            bookmarks_move_selected(app, 1);
        }
        KEY_K_UPPER => {
            if ctrl {
                return false;
            }
            bookmarks_move_selected(app, -1);
        }
        _ => return false,
    }
    app.nav_prefix.set(NavPrefix::None);
    true
}

// ---- Right-click context menu -------------------------------------------

/// Run a menu action (after the popover is gone: actions may open modal
/// dialogs)
fn run_menu_action(app: App, action: BookmarkAction) {
    match action {
        BookmarkAction::Open => bookmarks_activate_selected(app),
        BookmarkAction::Add => bookmarks_add(app),
        BookmarkAction::AddFolder => bookmarks_new_folder(app),
        BookmarkAction::Edit => bookmarks_edit_selected(app),
        BookmarkAction::Delete => bookmarks_delete_selected(app),
        BookmarkAction::MoveUp => bookmarks_move_selected(app, -1),
        BookmarkAction::MoveDown => bookmarks_move_selected(app, 1),
        BookmarkAction::Sort => bookmarks_toggle_sort(app),
        BookmarkAction::Collapse => bookmarks_toggle_collapse_expand(app),
        BookmarkAction::SaveWorkspace => {
            app.session_save_ws.set(app.current_ws.get());
            emit(app, AppEvent::SaveWorkspaceBookmark);
        }
    }
}

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

#[allow(clippy::too_many_arguments)]
fn bm_menu_item(
    container: &gtk4::Box,
    popover: &gtk4::Popover,
    app: App,
    text: &str,
    hint: Option<&str>,
    action: BookmarkAction,
    sensitive: bool,
) {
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
    btn.set_sensitive(sensitive);
    btn.connect_clicked(glib::clone!(
        #[weak]
        popover,
        move |_| {
            popover.popdown();
            glib::idle_add_local_once(move || run_menu_action(app, action));
        }
    ));
    container.append(&btn);
}

fn bm_menu_separator(container: &gtk4::Box) {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(3);
    sep.set_margin_bottom(3);
    container.append(&sep);
}

fn bm_on_right_click(app: App, gesture: &gtk4::GestureClick, x: f64, y: f64) {
    if explorer_view(app) != SidebarView::Bookmarks || !bookmarks_loaded(app) {
        return;
    }
    let Some(tree) = tree_nav_tree(app) else { return };
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    match tree.row_at(x, y) {
        Some(row) => tree_nav_select(app, &row),
        None => tree.unselect_all(),
    }
    let tree_view = tree.widget();
    let node = bm_selected_node(app);
    let popover = gtk4::Popover::new();
    popover.set_parent(&tree_view);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as c_int, y as c_int, 1, 1)));
    popover.set_halign(gtk4::Align::Start);

    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let item = |text: &str, hint: Option<&str>, action: BookmarkAction, sensitive: bool| {
        bm_menu_item(&vbox, &popover, app, text, hint, action, sensitive)
    };
    let delete = tr_text("Delete");
    let Some((state, any)) = bm_with(app, |b| {
        let state = node.map(|at| {
            let folder = b.is_folder(&at);
            let (last, up) = at.split_last().unwrap();
            (folder, *last > 0, last + 1 < b.children(up).len())
        });
        (state, !b.top.is_empty())
    }) else {
        return;
    };
    if let Some((folder, has_prev, has_next)) = state {
        if folder {
            item(&tr_text("Add Bookmark Here…"), Some("a"), BookmarkAction::Add, true);
            item(&tr_text("New Subfolder…"), Some("Shift+A"), BookmarkAction::AddFolder, true);
            bm_menu_separator(&vbox);
            item(&tr_text("Rename / Move…"), Some("F2"), BookmarkAction::Edit, true);
            item(&tr_text("Delete Folder"), Some(&delete), BookmarkAction::Delete, true);
        } else {
            item(&tr_text("Open"), Some("Enter"), BookmarkAction::Open, true);
            item(&tr_text("Edit…"), Some("F2"), BookmarkAction::Edit, true);
            item(&delete, Some(&delete), BookmarkAction::Delete, true);
        }
        bm_menu_separator(&vbox);
        item(&tr_text("Move Up"), Some("Shift+K"), BookmarkAction::MoveUp, has_prev);
        item(&tr_text("Move Down"), Some("Shift+J"), BookmarkAction::MoveDown, has_next);
        if !folder {
            bm_menu_separator(&vbox);
            item(&tr_text("Add Bookmark…"), Some("a"), BookmarkAction::Add, true);
            item(&tr_text("New Folder…"), Some("Shift+A"), BookmarkAction::AddFolder, true);
        }
    } else {
        item(&tr_text("Add Bookmark…"), Some("a"), BookmarkAction::Add, true);
        item(&tr_text("New Folder…"), Some("Shift+A"), BookmarkAction::AddFolder, true);
    }
    bm_menu_separator(&vbox);
    item(&tr_text("Save Workspace as Bookmark…"), None, BookmarkAction::SaveWorkspace, true);
    item(&tr_text("Sort A–Z / Z–A"), Some("o"), BookmarkAction::Sort, any);
    item(&tr_text("Collapse / Expand All"), None, BookmarkAction::Collapse, any);

    popover.set_child(Some(&vbox));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

/// The right-click menu of the bookmarks view, on the explorer tree
pub fn bookmarks_attach_context_menu(app: App) {
    let Some(tree) = tree_nav_tree(app) else { return };
    let click = gtk4::GestureClick::new();
    click.set_button(3); // GDK_BUTTON_SECONDARY
    click.connect_pressed(move |gesture, _n_press, x, y| bm_on_right_click(app, gesture, x, y));
    tree.widget().add_controller(click);
}
