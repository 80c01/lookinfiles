//! Icons of the bookmarks view links (src/explorer/bookmark_icons.h): the
//! icon depends on what the target is (folder, file, missing), read in a
//! worker thread (path_kind), never on the UI thread.

use crate::core::app_types::AppData;
use crate::core::path_kind::{path_kind_check, path_kind_lookup};
use crate::explorer::explorer_row::{explorer_row_find, explorer_row_is, explorer_row_set_glyph,
                                    explorer_row_set_icon_name, explorer_row_set_label, ExplorerRow};
use crate::explorer::explorer_tree::explorer_tree_get_root;
use crate::explorer::tree_nav::tree_nav_selected;
use crate::glib::{Gboolean, FALSE};
use crate::search::deep_search_store::deep_search_target_id;
use crate::workspace::session_store::session_target_id;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

const PATH_KIND_UNKNOWN: c_int = 0;
const PATH_KIND_DIR: c_int = 1;
const PATH_KIND_FILE: c_int = 2;
const PATH_KIND_MISSING: c_int = 3;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;

/// TRUE for a URL target ("https://..."), FALSE for a path
///
/// # Safety
/// `target` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn bookmark_target_is_uri(target: *const c_char) -> Gboolean {
    (!target.is_null() && !libc::strstr(target, c"://".as_ptr()).is_null() && !gffi::g_uri_peek_scheme(target).is_null())
        as Gboolean
}

/// Icon of a link row from its target's last known kind (no file access)
///
/// # Safety
/// `row` a row.
#[no_mangle]
pub unsafe extern "C" fn bookmark_icon_apply(row: *mut ExplorerRow) {
    let target = (*row).path;
    let is_uri = bookmark_target_is_uri(target) != FALSE;
    let kind = if is_uri { PATH_KIND_UNKNOWN } else { path_kind_lookup(target) };
    let base = if kind == PATH_KIND_FILE { gffi::g_path_get_basename(target) } else { null_mut() };
    explorer_row_set_icon_name(row, base);
    let glyph = if !session_target_id(target).is_null() {
        c"view-dual"
    } else if !deep_search_target_id(target).is_null() {
        c"edit-find"
    } else if is_uri {
        c"link"
    } else if kind == PATH_KIND_MISSING {
        c"missing"
    } else if kind == PATH_KIND_DIR {
        c"folder"
    } else {
        c"unknown"
    };
    explorer_row_set_glyph(row, glyph.as_ptr());
    explorer_row_set_label(row, (*row).name);
    gffi::g_free(base.cast());
}

/// Relabel a link row to path (returns FALSE: every row is visited)
unsafe extern "C" fn relabel(row: *mut ExplorerRow, path: *mut c_void) -> Gboolean {
    if explorer_row_is(row, c"bookmark".as_ptr()) != FALSE && gffi::g_strcmp0((*row).path, path as *const c_char) == 0 {
        bookmark_icon_apply(row);
    }
    FALSE
}

unsafe extern "C" fn on_checked(path: *const c_char, old_kind: c_int, new_kind: c_int, data: *mut c_void) {
    let app = data as *mut AppData;
    if old_kind == new_kind || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS {
        return;
    }
    explorer_row_find(explorer_tree_get_root((*app).tree), relabel, path as *mut c_void);
    let sel = tree_nav_selected(app);
    if !sel.is_null() && explorer_row_is(sel, c"bookmark".as_ptr()) != FALSE && gffi::g_strcmp0((*sel).path, path) == 0 {
        gobject::g_signal_emit_by_name((*app).tree.cast(), c"selection-changed".as_ptr());
    }
}

/// Read the target's kind in the background; when it changes, relabel its
/// rows and preview the selected link to it again
///
/// # Safety
/// `app` NULL or the application, `target` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn bookmark_icon_check(app: *mut AppData, target: *const c_char) {
    if !app.is_null() && bookmark_target_is_uri(target) == FALSE {
        path_kind_check(target, Some(on_checked), app.cast());
    }
}
