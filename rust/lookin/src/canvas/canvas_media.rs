//! Pictures of the Canvas page from the clipboard or dropped files
//! (canvas/canvas_media.rs): saved under the note's media/ folder.

use crate::canvas::canvas_doc::canvas_doc_new_media_path;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

/// # Safety
/// `p` NULL or a C string.
unsafe fn c_path(p: *const c_char) -> std::path::PathBuf {
    crate::glib::path_from_bytes(crate::glib::cstr(p).unwrap_or_default())
}

/// # Safety
/// `p` NULL or a C string.
unsafe fn c_text(p: *const c_char) -> String {
    String::from_utf8_lossy(crate::glib::cstr(p).unwrap_or_default()).into_owned()
}

type Gboolean = gl::gboolean;

/// typedef void (*CanvasNewPictureFunc)(CanvasPage*, const gchar* src, x, y, w, h)
pub type CanvasNewPictureFunc =
    Option<unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int, c_int, c_int)>;

unsafe fn add_single_file(file: *mut gio::GFile, dir: *const c_char, x: c_int, y: c_int,
                          on_new_picture: CanvasNewPictureFunc, page: *mut c_void) -> bool {
    if dir.is_null() || file.is_null() {
        return false;
    }
    let mut error: *mut gl::GError = null_mut();
    let info = gio::g_file_query_info(file, gio::G_FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE.as_ptr() as *const c_char, 0,
                                      null_mut(), &mut error);
    let type_ = if info.is_null() { std::ptr::null() } else { gio::g_file_info_get_content_type(info) };
    let ok = add_typed_file(file, type_, dir, x, y, on_new_picture, page, &mut error);
    if !info.is_null() {
        gobject::g_object_unref(info.cast());
    }
    if !error.is_null() {
        gl::g_error_free(error);
    }
    ok
}

#[allow(clippy::too_many_arguments)]
unsafe fn add_typed_file(file: *mut gio::GFile, type_: *const c_char, dir: *const c_char, x: c_int, y: c_int,
                         on_new_picture: CanvasNewPictureFunc, page: *mut c_void, error: *mut *mut gl::GError)
                         -> bool {
    if type_.is_null() || gio::g_content_type_is_a(type_, c"image/*".as_ptr()) == 0 {
        return false;
    }
    let path = gio::g_file_get_path(file);
    if path.is_null() {
        return false;
    }
    let texture = gdk::gdk_texture_new_from_filename(path, error);
    gl::g_free(path.cast());
    if texture.is_null() {
        return false;
    }
    let base = gio::g_file_get_basename(file);
    let dot = libc::strrchr(base, b'.' as c_int);
    let ext = if dot.is_null() { "png".to_string() } else { c_text(dot.add(1)) };
    let src = crate::glib::strdup(canvas_doc_new_media_path(&c_path(dir), &ext).as_bytes());
    let full = gl::g_build_filename(dir, src, std::ptr::null::<c_char>());
    let media = gl::g_path_get_dirname(full);
    gl::g_mkdir_with_parents(media, 0o755);

    let dest = gio::g_file_new_for_path(full);
    let ok = gio::g_file_copy(file, dest, gio::G_FILE_COPY_OVERWRITE, null_mut(), None, null_mut(), error) != 0;
    if ok {
        if let Some(f) = on_new_picture {
            f(page, src, x, y, gdk::gdk_texture_get_width(texture), gdk::gdk_texture_get_height(texture));
        }
    }
    gobject::g_object_unref(dest.cast());
    gl::g_free(media.cast());
    gl::g_free(full.cast());
    gl::g_free(src.cast());
    gl::g_free(base.cast());
    gobject::g_object_unref(texture.cast());
    ok
}

/// TRUE if the clipboard holds a picture (read it with
/// gdk_clipboard_read_texture_async())
///
/// # Safety
/// `clipboard` NULL or a clipboard.
pub unsafe extern "C" fn canvas_media_clipboard_has_picture(clipboard: *mut gdk::GdkClipboard) -> Gboolean {
    (!clipboard.is_null()
        && gdk::gdk_content_formats_contain_gtype(gdk::gdk_clipboard_get_formats(clipboard), gdk::gdk_texture_get_type())
            != 0) as Gboolean
}

/// TRUE if the clipboard also holds text
///
/// # Safety
/// `clipboard` NULL or a clipboard.
pub unsafe extern "C" fn canvas_media_clipboard_has_text(clipboard: *mut gdk::GdkClipboard) -> Gboolean {
    (!clipboard.is_null()
        && gdk::gdk_content_formats_contain_gtype(gdk::gdk_clipboard_get_formats(clipboard), gobject::G_TYPE_STRING)
            != 0) as Gboolean
}

/// Save a picture as a new "media/NNNN.png" of the note in dir: its path
/// relative to dir (free it), or NULL if it cannot be written
///
/// # Safety
/// `texture` NULL or a texture, `dir` NULL or a C string.
pub unsafe extern "C" fn canvas_media_save_texture(texture: *mut gdk::GdkTexture, dir: *const c_char) -> *mut c_char {
    if texture.is_null() || dir.is_null() {
        return null_mut();
    }
    let mut src = crate::glib::strdup(canvas_doc_new_media_path(&c_path(dir), "png").as_bytes());
    let full = gl::g_build_filename(dir, src, std::ptr::null::<c_char>());
    let media = gl::g_path_get_dirname(full);
    gl::g_mkdir_with_parents(media, 0o755);
    gl::g_free(media.cast());
    let ok = gdk::gdk_texture_save_to_png(texture, full);
    gl::g_free(full.cast());
    if ok == 0 {
        gl::g_free(src.cast());
        src = null_mut();
    }
    src
}

/// Process dropped image files, save to media/ and invoke callback
///
/// # Safety
/// `value` a GValue, `dir` NULL or a C string.
pub unsafe extern "C" fn canvas_media_drop_files(value: *const gobject::GValue, dir: *const c_char, start_x: c_int,
                                                 start_y: c_int, offset_step: c_int,
                                                 on_new_picture: CanvasNewPictureFunc, page: *mut c_void)
                                                 -> Gboolean {
    if dir.is_null() || gobject::g_type_check_value_holds(value, gdk::gdk_file_list_get_type()) == 0 {
        return 0;
    }
    let mut any = false;
    let mut offset = 0;
    let files = gdk::gdk_file_list_get_files(gobject::g_value_get_boxed(value) as *mut gdk::GdkFileList);
    let mut l = files;
    while !l.is_null() {
        if add_single_file((*l).data.cast(), dir, start_x.wrapping_add(offset), start_y.wrapping_add(offset), on_new_picture, page) {
            any = true;
            offset = offset.wrapping_add(offset_step);
        }
        l = (*l).next;
    }
    gl::g_slist_free(files);
    any as Gboolean
}
