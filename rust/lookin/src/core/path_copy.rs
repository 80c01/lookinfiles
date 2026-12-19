//! Copying a file's name or path (core/path_copy.rs): Copy Name / Copy
//! Git Relative Path / Copy Path, the items of the explorer, editor tab and
//! Preview tab menus.

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::git::git_utils::git_relative_path;
use crate::glib::{Gboolean, FALSE};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int};

/// PathCopyKind
/// PathCopyKind
pub const PATH_COPY_NAME: c_int = 0;
pub const PATH_COPY_RELATIVE: c_int = 1;
pub const PATH_COPY_ABSOLUTE: c_int = 2;

/// Whether path is in a git repository (Copy Git Relative Path is shown)
///
/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn path_copy_has_relative(path: *const c_char) -> Gboolean {
    git_relative_path(crate::glib::cstr(path).unwrap_or_default()).is_some() as Gboolean
}

/// Copy that form of path to the clipboard, with a notice
///
/// # Safety
/// `app` is NULL or the application (with its window), `path` NULL or a C
/// string.
pub unsafe extern "C" fn path_copy(app: *mut AppData, path: *const c_char, kind: c_int) {
    if app.is_null() || path.is_null() || *path == 0 {
        return;
    }
    let text: *mut c_char = match kind {
        PATH_COPY_NAME => gffi::g_path_get_basename(path),
        PATH_COPY_RELATIVE => git_relative_path(crate::glib::cstr(path).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r)),
        PATH_COPY_ABSOLUTE => gffi::g_strdup(path),
        _ => std::ptr::null_mut(),
    };
    if text.is_null() {
        return;
    }
    gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard((*app).window.cast()), text);
    let format = tr("Copied “%s”");
    let msg = gffi::g_strdup_printf(format.as_ptr(), text);
    app_notice(app, msg, FALSE);
    gffi::g_free(msg.cast());
    gffi::g_free(text.cast());
}
