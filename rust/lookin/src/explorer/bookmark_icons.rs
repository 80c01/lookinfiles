//! Icons of the bookmarks view links (explorer/bookmark_icons.rs): the
//! icon depends on what the target is (folder, file, missing), read in a
//! worker thread (path_kind), never on the UI thread.

#![forbid(unsafe_code)]

use crate::core::app_types::{AppData, app_static, App};
use crate::core::path_kind::{path_kind_check, path_kind_lookup};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::tree_nav::{explorer_view, tree_nav_tree};
use crate::search::deep_search_store::deep_search_target_id;
use crate::workspace::session_store::session_target_id;
use gtk4::prelude::*;

use crate::core::path_kind::{PATH_KIND_DIR, PATH_KIND_FILE, PATH_KIND_MISSING, PATH_KIND_UNKNOWN};
use crate::core::app_types::SIDEBAR_VIEW_BOOKMARKS;

/// A URL target ("https://..."), not a path
pub fn bookmark_target_is_uri(target: &[u8]) -> bool {
    target.windows(3).any(|w| w == b"://") && gtk4::glib::Uri::peek_scheme(&String::from_utf8_lossy(target)).is_some()
}

/// Icon of a link row from its target's last known kind (no file access)
pub fn bookmark_icon_apply(row: &RowObj) {
    let target = row.path_bytes();
    let is_uri = bookmark_target_is_uri(&target);
    let kind = if is_uri { PATH_KIND_UNKNOWN } else { path_kind_lookup(&target) };
    row.set_icon_name(if kind == PATH_KIND_FILE { crate::glib::basename(&target) } else { b"" });
    let glyph = if session_target_id(&target).is_some() {
        "view-dual"
    } else if deep_search_target_id(&target).is_some() {
        "edit-find"
    } else if is_uri {
        "link"
    } else if kind == PATH_KIND_MISSING {
        "missing"
    } else if kind == PATH_KIND_DIR {
        "folder"
    } else {
        "unknown"
    };
    row.set_glyph(glyph);
    row.set_label(row.name_bytes());
}

/// The kind of path read: relabel its rows when it changed
fn on_checked(path: &[u8], old_kind: i32, new_kind: i32, app: App) {
    // (the application outlives the main loop)
    if old_kind == new_kind || explorer_view(app.as_raw()) != Some(SIDEBAR_VIEW_BOOKMARKS) {
        return;
    }
    let Some(tree) = tree_nav_tree(app.as_raw()) else { return };
    // every row is visited
    tree.root().find(&mut |row| {
        if row.is("bookmark") && row.path_is(path) {
            bookmark_icon_apply(row);
        }
        false
    });
    if tree.selected().is_some_and(|sel| sel.is("bookmark") && sel.path_is(path)) {
        tree.emit_by_name::<()>("selection-changed", &[]);
    }
}

/// Read the target's kind in the background; when it changes, relabel its
/// rows and preview the selected link to it again (`app` NULL or the
/// application)
pub fn bookmark_icon_check(app: *mut AppData, target: &[u8]) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    if !bookmark_target_is_uri(target) {
        path_kind_check(target, move |path, old_kind, new_kind| on_checked(path, old_kind, new_kind, app));
    }
}
