//! Icons of the bookmarks view links (explorer/bookmark_icons.rs): the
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

use crate::core::path_kind::{PATH_KIND_DIR, PATH_KIND_FILE, PATH_KIND_MISSING, PATH_KIND_UNKNOWN};
use crate::core::app_types::SIDEBAR_VIEW_BOOKMARKS;

/// TRUE for a URL target ("https://..."), FALSE for a path
///
/// # Safety
/// `target` NULL or a C string.
pub unsafe extern "C" fn bookmark_target_is_uri(target: *const c_char) -> Gboolean {
    (!target.is_null() && !libc::strstr(target, c"://".as_ptr()).is_null() && !gffi::g_uri_peek_scheme(target).is_null())
        as Gboolean
}

/// Icon of a link row from its target's last known kind (no file access)
///
/// # Safety
/// `row` a row.
pub unsafe extern "C" fn bookmark_icon_apply(row: *mut ExplorerRow) {
    let target = (*row).path;
    let is_uri = bookmark_target_is_uri(target) != FALSE;
    let kind = if is_uri { PATH_KIND_UNKNOWN } else { path_kind_lookup(crate::glib::cstr(target).unwrap_or_default()) };
    let base = if kind == PATH_KIND_FILE { gffi::g_path_get_basename(target) } else { null_mut() };
    explorer_row_set_icon_name(row, base);
    let glyph = if crate::glib::cstr(target).and_then(session_target_id).is_some() {
        c"view-dual"
    } else if crate::glib::cstr(target).and_then(deep_search_target_id).is_some() {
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

/// The kind of path read: relabel its rows when it changed
fn on_checked(path: &[u8], old_kind: c_int, new_kind: c_int, app: *mut AppData) {
    let path = crate::glib::cstring(path);
    let path = path.as_ptr();
    // SAFETY: the application outlives the main loop; path is a C string
    unsafe {
        if old_kind == new_kind || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS {
            return;
        }
        explorer_row_find(explorer_tree_get_root((*app).tree), relabel, path as *mut c_void);
        let sel = tree_nav_selected(app);
        if !sel.is_null() && explorer_row_is(sel, c"bookmark".as_ptr()) != FALSE && gffi::g_strcmp0((*sel).path, path) == 0 {
            gobject::g_signal_emit_by_name((*app).tree.cast(), c"selection-changed".as_ptr());
        }
    }
}

/// Read the target's kind in the background; when it changes, relabel its
/// rows and preview the selected link to it again
///
/// # Safety
/// `app` NULL or the application, `target` NULL or a C string.
pub unsafe extern "C" fn bookmark_icon_check(app: *mut AppData, target: *const c_char) {
    if !app.is_null() && bookmark_target_is_uri(target) == FALSE {
        let Some(target) = crate::glib::cstr(target) else { return };
        path_kind_check(target, move |path, old_kind, new_kind| on_checked(path, old_kind, new_kind, app));
    }
}
