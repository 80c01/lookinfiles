//! The bookmarks view's activation, keys and right-click menu
//! (explorer/bookmarks.rs); the tree and its actions are in bookmarks.rs.
//!
//! Written on the C API of GTK, as the C was.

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
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::preview::web_address::web_address_is_web;
use crate::search::deep_search_store::deep_search_target_id;
use crate::workspace::session_store::session_target_id;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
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
    if bookmark_target_is_uri(target) != FALSE {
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

struct MenuAction {
    app: *mut AppData,
    action: c_int,
}

unsafe extern "C" fn bm_run_menu_action(data: gffi::gpointer) -> Gboolean {
    let a = Box::from_raw(data.cast::<MenuAction>());
    let app = a.app;
    match a.action {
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
    FALSE // G_SOURCE_REMOVE
}

unsafe extern "C" fn bm_on_menu_item_clicked(btn: *mut gtk::GtkButton, data: gffi::gpointer) {
    let popover = data.cast::<gtk::GtkPopover>();
    let a = Box::new(MenuAction {
        app: gobject::g_object_get_data(btn.cast(), c"app".as_ptr()).cast(),
        action: gobject::g_object_get_data(btn.cast(), c"action".as_ptr()) as isize as c_int,
    });
    gtk::gtk_popover_popdown(popover);
    // Run after the popover is gone: actions may open modal dialogs
    gffi::g_idle_add(Some(bm_run_menu_action), Box::into_raw(a).cast());
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

#[allow(clippy::too_many_arguments)]
unsafe fn bm_menu_item(container: *mut gtk::GtkWidget, popover: *mut gtk::GtkWidget, app: *mut AppData,
                       text: *const c_char, hint: *const c_char, action: c_int, sensitive: bool) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(row.cast(), label);
    if !hint.is_null() {
        let key = gtk::gtk_label_new(hint);
        gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
        gtk::gtk_box_append(row.cast(), key);
    }
    gtk::gtk_button_set_child(btn.cast(), row);
    gtk::gtk_widget_set_sensitive(btn, sensitive as Gboolean);
    gobject::g_object_set_data(btn.cast(), c"app".as_ptr(), app.cast());
    gobject::g_object_set_data(btn.cast(), c"action".as_ptr(), action as isize as *mut c_void);
    connect(btn.cast(), c"clicked", bm_on_menu_item_clicked as *const (), popover.cast());
    gtk::gtk_box_append(container.cast(), btn);
}

unsafe fn bm_menu_separator(container: *mut gtk::GtkWidget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 3);
    gtk::gtk_widget_set_margin_bottom(sep, 3);
    gtk::gtk_box_append(container.cast(), sep);
}

unsafe extern "C" fn bm_unparent_idle(data: gffi::gpointer) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    FALSE // G_SOURCE_REMOVE
}

unsafe extern "C" fn bm_on_popover_closed(popover: *mut gtk::GtkPopover, _data: gffi::gpointer) {
    gffi::g_idle_add(Some(bm_unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe extern "C" fn bm_on_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                       data: gffi::gpointer) {
    let app = data.cast::<AppData>();
    if app.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS || (*app).bm.is_null() {
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);

    let row = explorer_tree_row_at((*app).tree, x, y);
    if !row.is_null() {
        select_row(app, row);
    } else {
        explorer_tree_unselect_all((*app).tree);
    }

    let node = bm_selected_node(app);
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, (*app).tree_view);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gtk4::gdk::ffi::GdkRectangle { x: x as c_int, y: y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);

    let vbox = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let item = |text: *const c_char, hint: *const c_char, action: c_int, sensitive: bool| {
        bm_menu_item(vbox, popover, app, text, hint, action, sensitive)
    };
    if let Some(at) = node {
        let b = bm(app);
        let folder = b.is_folder(&at);
        let (last, up) = at.split_last().unwrap();
        let has_prev = *last > 0;
        let has_next = last + 1 < b.children(up).len();
        if folder {
            item(tr_static("Add Bookmark Here…"), c"a".as_ptr(), BM_ACTION_ADD, true);
            item(tr_static("New Subfolder…"), c"Shift+A".as_ptr(), BM_ACTION_ADD_FOLDER, true);
            bm_menu_separator(vbox);
            item(tr_static("Rename / Move…"), c"F2".as_ptr(), BM_ACTION_EDIT, true);
            item(tr_static("Delete Folder"), tr_static("Delete"), BM_ACTION_DELETE, true);
        } else {
            item(tr_static("Open"), c"Enter".as_ptr(), BM_ACTION_OPEN, true);
            item(tr_static("Edit…"), c"F2".as_ptr(), BM_ACTION_EDIT, true);
            item(tr_static("Delete"), tr_static("Delete"), BM_ACTION_DELETE, true);
        }
        bm_menu_separator(vbox);
        item(tr_static("Move Up"), c"Shift+K".as_ptr(), BM_ACTION_MOVE_UP, has_prev);
        item(tr_static("Move Down"), c"Shift+J".as_ptr(), BM_ACTION_MOVE_DOWN, has_next);
        if !folder {
            bm_menu_separator(vbox);
            item(tr_static("Add Bookmark…"), c"a".as_ptr(), BM_ACTION_ADD, true);
            item(tr_static("New Folder…"), c"Shift+A".as_ptr(), BM_ACTION_ADD_FOLDER, true);
        }
    } else {
        item(tr_static("Add Bookmark…"), c"a".as_ptr(), BM_ACTION_ADD, true);
        item(tr_static("New Folder…"), c"Shift+A".as_ptr(), BM_ACTION_ADD_FOLDER, true);
    }
    bm_menu_separator(vbox);
    let any = !bm(app).top.is_empty();
    item(tr_static("Save Workspace as Bookmark…"), null(), BM_ACTION_SAVE_WORKSPACE, true);
    item(tr_static("Sort A–Z / Z–A"), c"o".as_ptr(), BM_ACTION_SORT, any);
    item(tr_static("Collapse / Expand All"), null(), BM_ACTION_COLLAPSE, any);

    gtk::gtk_popover_set_child(popover.cast(), vbox);
    connect(popover.cast(), c"closed", bm_on_popover_closed as *const (), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn bookmarks_attach_context_menu(app: *mut AppData) {
    if app.is_null() || (*app).tree_view.is_null() {
        return;
    }
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), 3); // GDK_BUTTON_SECONDARY
    connect(click.cast(), c"pressed", bm_on_right_click as *const (), app.cast());
    gtk::gtk_widget_add_controller((*app).tree_view, click.cast());
}
