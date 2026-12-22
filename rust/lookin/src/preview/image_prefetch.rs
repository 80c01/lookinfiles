//! Decoding ahead the images next to the previewed one
//! (preview/image_prefetch.rs): while an image is previewed, the images
//! next to it in the explorer (the two below, the one above) are decoded
//! ahead, so moving to them with the arrow keys shows them at once.
//! Animated GIFs and archive entries are not.

use crate::core::app_types::App;
use crate::core::file_types::{file_extension, file_kind_from_name};
use crate::explorer::archive_tree::archive_tree_is_entry;
use crate::explorer::explorer_row::{ExplorerRow, RowObj};
use crate::explorer::explorer_tree::{explorer_tree_get_selected, explorer_tree_n_visible, explorer_tree_position,
                                     explorer_tree_visible_row};
use crate::media::image_preview::image_preview_prefetch;
use gtk4::glib::ffi as glib;
use std::ffi::c_int;

use crate::core::file_types::FILE_KIND_IMAGE;

/// Rows decoded ahead, from the selection: going down first
const NEIGHBOUR_OFFSETS: [c_int; 3] = [1, -1, 2];

unsafe fn prefetchable(row: *mut ExplorerRow) -> bool {
    !row.is_null()
        && glib::g_strcmp0((*row).type_, c"file".as_ptr()) == 0
        && *(*row).path != 0
        && file_kind_from_name(crate::glib::cstr((*row).name).unwrap_or_default()) == FILE_KIND_IMAGE
        && !file_extension(crate::glib::cstr((*row).name).unwrap_or_default()).eq_ignore_ascii_case(b"gif")
        && !RowObj::from_raw(row).is_some_and(|r| archive_tree_is_entry(&r))
}

/// Decode ahead the images next to the selected row
pub fn image_prefetch_neighbours(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let tree: crate::explorer::explorer_tree::Tree = app.tree.ptr().cast();
        let sel = if tree.is_null() { std::ptr::null_mut() } else { explorer_tree_get_selected(tree) };
        let pos = if sel.is_null() { -1 } else { explorer_tree_position(tree, sel) };
        let mut paths: Vec<&[u8]> = Vec::with_capacity(NEIGHBOUR_OFFSETS.len());
        if pos >= 0 {
            let n = explorer_tree_n_visible(tree) as c_int;
            for offset in NEIGHBOUR_OFFSETS {
                let p = pos + offset;
                let row = if p >= 0 && p < n { explorer_tree_visible_row(tree, p as u32) } else { std::ptr::null_mut() };
                if prefetchable(row) {
                    paths.push(crate::glib::cstr((*row).path).unwrap_or_default());
                }
            }
        }
        image_preview_prefetch(app, &paths);
    }
}
