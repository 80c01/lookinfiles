//! Decoding ahead the images next to the previewed one
//! (preview/image_prefetch.rs): while an image is previewed, the images
//! next to it in the explorer (the two below, the one above) are decoded
//! ahead, so moving to them with the arrow keys shows them at once.
//! Animated GIFs and archive entries are not.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::file_types::FileKind;
use crate::core::file_types::{file_extension, file_kind_from_name};
use crate::explorer::archive_tree::archive_tree_is_entry;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::tree_nav::tree_nav_tree;
use crate::media::image_preview::image_preview_prefetch;

/// Rows decoded ahead, from the selection: going down first
const NEIGHBOUR_OFFSETS: [i32; 3] = [1, -1, 2];

fn prefetchable(row: &RowObj) -> bool {
    let name = row.name_bytes();
    row.is("file")
        && !row.path_is("")
        && file_kind_from_name(&name) == FileKind::Image
        && !file_extension(&name).eq_ignore_ascii_case(b"gif")
        && !archive_tree_is_entry(row)
}

/// Decode ahead the images next to the selected row
pub fn image_prefetch_neighbours(app: App) {
    let tree = tree_nav_tree(app);
    let selected = tree.as_ref().and_then(|t| Some((t, t.position(&t.selected()?)?)));
    let paths: Vec<Vec<u8>> = selected.map_or(Vec::new(), |(tree, pos)| {
        NEIGHBOUR_OFFSETS
            .iter()
            .filter_map(|&offset| tree.visible_row(pos.checked_add_signed(offset)?))
            .filter(prefetchable)
            .map(|row| row.path_bytes())
            .collect()
    });
    let paths: Vec<&[u8]> = paths.iter().map(Vec::as_slice).collect();
    image_preview_prefetch(app, &paths);
}
