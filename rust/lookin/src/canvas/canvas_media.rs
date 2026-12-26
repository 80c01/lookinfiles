//! Pictures of the Canvas page from the clipboard or dropped files
//! (canvas/canvas_media.rs): saved under the note's media/ folder.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::CanvasDoc;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::path::Path;

/// Called for each picture added: its src (relative to the note), x, y,
/// width, height
pub type CanvasNewPictureFunc<'a> = &'a dyn Fn(&str, i32, i32, i32, i32);

/// The media folder of full made if missing
fn make_media_dir(full: &Path) {
    if let Some(media) = full.parent() {
        glib::mkdir_with_parents(media, 0o755);
    }
}

fn add_single_file(file: &gio::File, dir: &Path, x: i32, y: i32, on_new_picture: Option<CanvasNewPictureFunc>) -> bool {
    let info = file.query_info(
        gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
    let Some(type_) = info.ok().and_then(|i| i.content_type()) else {
        return false;
    };
    if !gio::content_type_is_a(&type_, "image/*") {
        return false;
    }
    let Some(path) = file.path() else {
        return false;
    };
    let Ok(texture) = gdk::Texture::from_filename(&path) else {
        return false;
    };
    let base = file.basename().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = base.rfind('.').map_or("png", |i| &base[i + 1..]);
    let src = CanvasDoc::new_media_path(dir, ext);
    let full = dir.join(&src);
    make_media_dir(&full);

    let dest = gio::File::for_path(&full);
    let ok = file.copy(&dest, gio::FileCopyFlags::OVERWRITE, gio::Cancellable::NONE, None).is_ok();
    if ok {
        if let Some(f) = on_new_picture {
            f(&src, x, y, texture.width(), texture.height());
        }
    }
    ok
}

/// true if the clipboard holds a picture (read it with read_texture_async())
pub fn canvas_media_clipboard_has_picture(clipboard: Option<&gdk::Clipboard>) -> bool {
    clipboard.is_some_and(|c| c.formats().contains_type(gdk::Texture::static_type()))
}

/// true if the clipboard also holds text
pub fn canvas_media_clipboard_has_text(clipboard: Option<&gdk::Clipboard>) -> bool {
    clipboard.is_some_and(|c| c.formats().contains_type(glib::Type::STRING))
}

/// Save a picture as a new "media/NNNN.png" of the note in dir: its path
/// relative to dir, or why it cannot be written
pub fn canvas_media_save_texture(texture: &gdk::Texture, dir: &Path) -> Result<String, glib::Error> {
    let src = CanvasDoc::new_media_path(dir, "png");
    let full = dir.join(&src);
    make_media_dir(&full);
    texture
        .save_to_png(&full)
        .map_err(|_| glib::Error::new(glib::FileError::Failed, &format!("cannot write {}", full.display())))?;
    Ok(src)
}

/// Process dropped image files (a GdkFileList in value), save them to
/// media/ and call on_new_picture for each, offset_step further each
/// time; false when none was added
pub fn canvas_media_drop_files(
    value: &glib::Value,
    dir: Option<&Path>,
    start_x: i32,
    start_y: i32,
    offset_step: i32,
    on_new_picture: Option<CanvasNewPictureFunc>,
) -> bool {
    let Some(dir) = dir else {
        return false;
    };
    let Ok(list) = value.get::<gdk::FileList>() else {
        return false;
    };
    let mut any = false;
    let mut offset = 0i32;
    for file in list.files() {
        if add_single_file(&file, dir, start_x.wrapping_add(offset), start_y.wrapping_add(offset), on_new_picture) {
            any = true;
            offset = offset.wrapping_add(offset_step);
        }
    }
    any
}
