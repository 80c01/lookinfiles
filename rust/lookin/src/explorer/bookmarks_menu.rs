//! The bookmarks view's activation, keys and right-click menu
//! (explorer/bookmarks.rs); the tree and its actions are in bookmarks.rs.

use crate::preview::browser::{browser_available, browser_open};
use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::bookmark_message;
use crate::explorer::bookmark_icons::bookmark_target_is_uri;
use crate::explorer::bookmarks::{bm, bm_delete_node, bm_find_row_by_id, bm_selected_node, bookmarks_add,
                                 bookmarks_delete_selected, bookmarks_edit_selected, bookmarks_move_selected,
                                 bookmarks_new_folder, bookmarks_toggle_collapse_expand, bookmarks_toggle_sort};
use crate::explorer::explorer_tree::{explorer_tree_row_at, explorer_tree_toggle_expanded, explorer_tree_unselect_all};
use crate::explorer::file_list::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};
use crate::explorer::file_list_nav::navigate_to_path;
use crate::explorer::tree_nav::{explorer_set_view, select_row};
use crate::gettext::{tr, tr_static};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::preview::web_address::web_address_is_web;
use crate::search::deep_search_store::deep_search_target_id;
use crate::workspace::session_store::session_target_id;
use gtk4::glib::ffi as gffi;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};
use std::ptr::{null, null_mut};
use crate::core::app_events::{APP_EVENT_OPEN_SEARCH_BOOKMARK, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, APP_EVENT_SAVE_WORKSPACE_BOOKMARK};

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
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn bookmarks_activate_selected(app: *mut AppData) {
    let Some(at) = bm_selected_node(app) else {
        return;
    };
    let (folder, id, name, target) = {
        let it = bm(app).item(&at);
        (it.folder, it.id, it.name.clone(), it.target.clone())
    };
    if folder {
        explorer_tree_toggle_expanded((*app).tree, bm_find_row_by_id(app, id));
        return;
    }
    let target = target.as_ptr();

    // A saved workspace opens in a new workspace (session_bookmark.c)
    if crate::glib::cstr(target).and_then(session_target_id).is_some() {
        gffi::g_free((*app).session_open_target.cast());
        (*app).session_open_target = gffi::g_strdup(target);
        app_emit(app, APP_EVENT_OPEN_WORKSPACE_BOOKMARK);
        return;
    }

    // A saved deep search opens the Deep Search tab and runs it
    // (deep_search_bookmark.c)
    if crate::glib::cstr(target).and_then(deep_search_target_id).is_some() {
        gffi::g_free((*app).deep_search_open_target.cast());
        (*app).deep_search_open_target = gffi::g_strdup(target);
        app_emit(app, APP_EVENT_OPEN_SEARCH_BOOKMARK);
        return;
    }

    // Web pages in a browser tab when there are browser tabs
    if browser_available() != FALSE && crate::glib::cstr(target).is_some_and(web_address_is_web) {
        browser_open(app, target);
        return;
    }
    if bookmark_target_is_uri(crate::glib::cstr(target).unwrap_or_default()) {
        let mut err: *mut gffi::GError = null_mut();
        let err_out = (&mut err as *mut *mut gffi::GError).cast();
        if crate::test_hooks::g_app_info_launch_default_for_uri(target, null_mut(), err_out) == FALSE {
            let msg = gffi::g_strdup_printf(tr_static("Could not open “%s”:\n%s"), target,
                                            if err.is_null() { tr_static("unknown error") } else { (*err).message });
            bookmark_message(app, tr_static("Open Bookmark"), msg, tr_static("_Close"), null());
            gffi::g_free(msg.cast());
        }
        if !err.is_null() {
            gffi::g_error_free(err);
        }
        return;
    }

    if gffi::g_file_test(target, gffi::G_FILE_TEST_EXISTS) == FALSE {
        let msg = gffi::g_strdup_printf(tr_static("The location of “%s” no longer exists:\n%s\n\nRemove this bookmark?"),
                                        name.as_ptr(), target);
        if bookmark_message(app, tr_static("Missing Location"), msg, tr_static("_Remove"), tr_static("_Keep")) != FALSE {
            // The item where it is now (the dialog's main loop may have
            // changed the tree)
            if let Some(at) = bm(app).find_by_id(id) {
                bm_delete_node(app, &at, false);
            }
        }
        gffi::g_free(msg.cast());
        return;
    }

    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    navigate_to_path(app, target);
}

/// Keys specific to the bookmarks view; returns TRUE when consumed
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn bookmarks_handle_key(app: *mut AppData, keyval: c_uint, state: c_uint) -> Gboolean {
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS {
        return FALSE;
    }
    let ctrl = state & GDK_CONTROL_MASK != 0;
    if state & GDK_ALT_MASK != 0 {
        return FALSE;
    }
    match keyval {
        KEY_A => {
            if ctrl {
                return FALSE; // Ctrl+A: switch view
            }
            bookmarks_add(app);
        }
        KEY_A_UPPER => {
            if ctrl {
                return FALSE;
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
                return FALSE;
            }
            bookmarks_move_selected(app, 1);
        }
        KEY_K_UPPER => {
            if ctrl {
                return FALSE;
            }
            bookmarks_move_selected(app, -1);
        }
        _ => return FALSE,
    }
    (*app).nav_prefix = 0; // NAV_PREFIX_NONE
    TRUE
}

// ---- Right-click context menu -------------------------------------------

/// Run a menu action (after the popover is gone: actions may open modal
/// dialogs)
fn run_menu_action(app: *mut AppData, action: c_int) {
    // SAFETY: the application's data (step 6), alive while its window is
    unsafe {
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
                (*app).session_save_ws = (*app).current_ws;
                app_emit(app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK);
            }
            _ => {}
        }
    }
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
    // SAFETY: the application's data (step 6) and its tree, alive while its
    // window is
    let (tree_view, node) = unsafe {
        if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS || (*app).bm.is_null() {
            return;
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let row = explorer_tree_row_at((*app).tree, x, y);
        if !row.is_null() {
            select_row(app, row);
        } else {
            explorer_tree_unselect_all((*app).tree);
        }
        let tree_view: gtk4::Widget = from_glib_none((*app).tree_view);
        (tree_view, bm_selected_node(app))
    };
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
    // SAFETY: the bookmarks of the application (step 6)
    let (state, any) = unsafe {
        let b = bm(app);
        let state = node.map(|at| {
            let folder = b.is_folder(&at);
            let (last, up) = at.split_last().unwrap();
            (folder, *last > 0, last + 1 < b.children(up).len())
        });
        (state, !b.top.is_empty())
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

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn bookmarks_attach_context_menu(app: *mut AppData) {
    if app.is_null() || (*app).tree_view.is_null() {
        return;
    }
    let click = gtk4::GestureClick::new();
    click.set_button(3); // GDK_BUTTON_SECONDARY
    click.connect_pressed(move |gesture, _n_press, x, y| bm_on_right_click(app, gesture, x, y));
    let tree_view: gtk4::Widget = from_glib_none((*app).tree_view);
    tree_view.add_controller(click);
}
