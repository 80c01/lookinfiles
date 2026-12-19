//! The bookmarks view's activation, keys and right-click menu
//! (explorer/bookmarks.rs); the tree and its actions are in bookmarks.rs.

use crate::core::app_events::app_emit;
use crate::core::app_events::{APP_EVENT_OPEN_SEARCH_BOOKMARK, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, APP_EVENT_SAVE_WORKSPACE_BOOKMARK};
use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::bookmark_message;
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::bookmarks::{bm_delete_node, bm_find_row_by_id, bm_opt, bm_selected_node, bookmarks_add,
                                 bookmarks_delete_selected, bookmarks_edit_selected, bookmarks_move_selected,
                                 bookmarks_new_folder, bookmarks_toggle_collapse_expand, bookmarks_toggle_sort};
use crate::explorer::file_list::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};
use crate::explorer::file_list_nav::navigate_to_path;
use crate::explorer::tree_nav::{explorer_view, tree_nav_select, tree_nav_set_view, tree_nav_tree};
use crate::gettext::{tr, tr_static_cstr};
use crate::glib::FALSE;
use crate::preview::browser::{browser_available, browser_open};
use crate::preview::web_address::web_address_is_web;
use crate::search::deep_search_store::deep_search_target_id;
use crate::workspace::session_store::session_target_id;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

/// GDK keys and modifiers
use gtk4::gdk::ffi::GDK_CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK;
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

const BM_ACTION_OPEN: c_int = 1;
const BM_ACTION_ADD: c_int = 2;
const BM_ACTION_ADD_FOLDER: c_int = 3;
const BM_ACTION_EDIT: c_int = 4;
const BM_ACTION_DELETE: c_int = 5;
const BM_ACTION_MOVE_UP: c_int = 6;
const BM_ACTION_MOVE_DOWN: c_int = 7;
const BM_ACTION_SORT: c_int = 8;
const BM_ACTION_COLLAPSE: c_int = 9;
const BM_ACTION_SAVE_WORKSPACE: c_int = 10;
/// The value of a C string field of the application, replaced by value
fn set_app_string(field: &mut *mut c_char, value: &[u8]) {
    // SAFETY: a string field of the application (step 6): NULL or a GLib
    // string it owns
    drop(unsafe { crate::glib::take(std::mem::replace(field, crate::glib::strdup(value))) });
}

/// Open the selected bookmark: a folder toggled, a saved workspace or
/// search opened, a web page in a browser tab, a URI with the default
/// application, a path in the files view (a missing one offered for removal)
pub fn bookmarks_activate_selected(app: *mut AppData) {
    let Some(at) = bm_selected_node(app) else {
        return;
    };
    let Some((folder, id, name, target)) = bm_opt(app).map(|b| {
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
        // SAFETY: the application (step 6)
        set_app_string(unsafe { &mut (*app).session_open_target }, &target);
        emit(app, APP_EVENT_OPEN_WORKSPACE_BOOKMARK);
        return;
    }

    // A saved deep search opens the Deep Search tab and runs it
    // (deep_search_bookmark.rs)
    if deep_search_target_id(&target).is_some() {
        // SAFETY: the application (step 6)
        set_app_string(unsafe { &mut (*app).deep_search_open_target }, &target);
        emit(app, APP_EVENT_OPEN_SEARCH_BOOKMARK);
        return;
    }

    let target_c = crate::glib::cstring(&target);
    // Web pages in a browser tab when there are browser tabs
    if browser_available() != FALSE && web_address_is_web(&target) {
        // SAFETY: the application (step 6), a C string
        unsafe { browser_open(app, target_c.as_ptr()) };
        return;
    }
    if bookmark_target_is_uri(&target) {
        let mut err: *mut gffi::GError = null_mut();
        // SAFETY: a C string, an error location of ours (freed below)
        let launched = unsafe {
            crate::test_hooks::g_app_info_launch_default_for_uri(target_c.as_ptr(), null_mut(),
                                                                 (&mut err as *mut *mut gffi::GError).cast())
        } != FALSE;
        // SAFETY: NULL or the error set, ours
        let err: Option<glib::Error> = unsafe { glib::translate::from_glib_full(err) };
        if !launched {
            let reason = err.as_ref().map_or_else(|| tr_text("unknown error"), |e| e.message().to_owned());
            let msg = crate::glib::printf_strs(tr_static_cstr("Could not open “%s”:\n%s"), &[&target, reason.as_bytes()]);
            bookmark_message(app, &tr_text("Open Bookmark"), &text(&msg), &tr_text("_Close"), None);
        }
        return;
    }

    // g_file_test(G_FILE_TEST_EXISTS)
    if !crate::glib::path_from_bytes(&target).exists() {
        let msg = crate::glib::printf_strs(
            tr_static_cstr("The location of “%s” no longer exists:\n%s\n\nRemove this bookmark?"), &[&name, &target]);
        if bookmark_message(app, &tr_text("Missing Location"), &text(&msg), &tr_text("_Remove"), Some(&tr_text("_Keep"))) {
            // The item where it is now (the dialog's main loop may have
            // changed the tree)
            if let Some(at) = bm_opt(app).and_then(|b| b.find_by_id(id)) {
                bm_delete_node(app, &at, false);
            }
        }
        return;
    }

    tree_nav_set_view(app, SIDEBAR_VIEW_FILES);
    // SAFETY: the application (step 6), a C string
    unsafe { navigate_to_path(app, target_c.as_ptr()) };
}

/// Keys specific to the bookmarks view; returns true when consumed
pub fn bookmarks_handle_key(app: *mut AppData, keyval: c_uint, state: c_uint) -> bool {
    if explorer_view(app) != Some(SIDEBAR_VIEW_BOOKMARKS) {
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
    // SAFETY: the application (step 6)
    unsafe { (*app).nav_prefix = 0 }; // NAV_PREFIX_NONE
    true
}

// ---- Right-click context menu -------------------------------------------

/// Run a menu action (after the popover is gone: actions may open modal
/// dialogs)
fn run_menu_action(app: *mut AppData, action: c_int) {
    match action {
        BM_ACTION_OPEN => bookmarks_activate_selected(app),
        BM_ACTION_ADD => bookmarks_add(app),
        BM_ACTION_ADD_FOLDER => bookmarks_new_folder(app),
        BM_ACTION_EDIT => bookmarks_edit_selected(app),
        BM_ACTION_DELETE => bookmarks_delete_selected(app),
        BM_ACTION_MOVE_UP => bookmarks_move_selected(app, -1),
        BM_ACTION_MOVE_DOWN => bookmarks_move_selected(app, 1),
        BM_ACTION_SORT => bookmarks_toggle_sort(app),
        BM_ACTION_COLLAPSE => bookmarks_toggle_collapse_expand(app),
        BM_ACTION_SAVE_WORKSPACE => {
            // SAFETY: the application's data (step 6), alive while its window is
            unsafe { (*app).session_save_ws = (*app).current_ws };
            emit(app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK);
        }
        _ => {}
    }
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: the application (step 6)
    unsafe { app_emit(app, event) };
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

#[allow(clippy::too_many_arguments)]
fn bm_menu_item(container: &gtk4::Box, popover: &gtk4::Popover, app: *mut AppData, text: &str, hint: Option<&str>,
                action: c_int, sensitive: bool) {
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

fn bm_on_right_click(app: *mut AppData, gesture: &gtk4::GestureClick, x: f64, y: f64) {
    if explorer_view(app) != Some(SIDEBAR_VIEW_BOOKMARKS) || bm_opt(app).is_none() {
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
    let item = |text: &str, hint: Option<&str>, action: c_int, sensitive: bool| {
        bm_menu_item(&vbox, &popover, app, text, hint, action, sensitive)
    };
    let delete = tr_text("Delete");
    let Some((state, any)) = bm_opt(app).map(|b| {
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
            item(&tr_text("Add Bookmark Here…"), Some("a"), BM_ACTION_ADD, true);
            item(&tr_text("New Subfolder…"), Some("Shift+A"), BM_ACTION_ADD_FOLDER, true);
            bm_menu_separator(&vbox);
            item(&tr_text("Rename / Move…"), Some("F2"), BM_ACTION_EDIT, true);
            item(&tr_text("Delete Folder"), Some(&delete), BM_ACTION_DELETE, true);
        } else {
            item(&tr_text("Open"), Some("Enter"), BM_ACTION_OPEN, true);
            item(&tr_text("Edit…"), Some("F2"), BM_ACTION_EDIT, true);
            item(&delete, Some(&delete), BM_ACTION_DELETE, true);
        }
        bm_menu_separator(&vbox);
        item(&tr_text("Move Up"), Some("Shift+K"), BM_ACTION_MOVE_UP, has_prev);
        item(&tr_text("Move Down"), Some("Shift+J"), BM_ACTION_MOVE_DOWN, has_next);
        if !folder {
            bm_menu_separator(&vbox);
            item(&tr_text("Add Bookmark…"), Some("a"), BM_ACTION_ADD, true);
            item(&tr_text("New Folder…"), Some("Shift+A"), BM_ACTION_ADD_FOLDER, true);
        }
    } else {
        item(&tr_text("Add Bookmark…"), Some("a"), BM_ACTION_ADD, true);
        item(&tr_text("New Folder…"), Some("Shift+A"), BM_ACTION_ADD_FOLDER, true);
    }
    bm_menu_separator(&vbox);
    item(&tr_text("Save Workspace as Bookmark…"), None, BM_ACTION_SAVE_WORKSPACE, true);
    item(&tr_text("Sort A–Z / Z–A"), Some("o"), BM_ACTION_SORT, any);
    item(&tr_text("Collapse / Expand All"), None, BM_ACTION_COLLAPSE, any);

    popover.set_child(Some(&vbox));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

/// The right-click menu of the bookmarks view, on the explorer tree
pub fn bookmarks_attach_context_menu(app: *mut AppData) {
    let Some(tree) = tree_nav_tree(app) else { return };
    let click = gtk4::GestureClick::new();
    click.set_button(3); // GDK_BUTTON_SECONDARY
    click.connect_pressed(move |gesture, _n_press, x, y| bm_on_right_click(app, gesture, x, y));
    tree.widget().add_controller(click);
}
