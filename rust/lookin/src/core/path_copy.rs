//! Copying a file's name or path (core/path_copy.rs): Copy Name / Copy
//! Git Relative Path / Copy Path, the items of the explorer, editor tab and
//! Preview tab menus.

use crate::core::app_events::notice;
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::git::git_utils::git_relative_path;
use crate::glib::Gboolean;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int};

/// PathCopyKind
pub const PATH_COPY_NAME: c_int = 0;
pub const PATH_COPY_RELATIVE: c_int = 1;
pub const PATH_COPY_ABSOLUTE: c_int = 2;

/// Whether path is in a git repository (Copy Git Relative Path is shown)
pub fn has_relative(path: &[u8]) -> bool {
    git_relative_path(path).is_some()
}

/// path_copy_has_relative() of a C string
///
/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn path_copy_has_relative(path: *const c_char) -> Gboolean {
    has_relative(crate::glib::cstr(path).unwrap_or_default()) as Gboolean
}

/// Copy that form of path to the clipboard, with a notice; app NULL or the
/// application (AppData stays raw until step 6)
pub fn copy_path(app: *mut AppData, path: &[u8], kind: c_int) {
    if app.is_null() || path.is_empty() {
        return;
    }
    let text = match kind {
        PATH_COPY_NAME => crate::glib::basename(path).to_vec(),
        PATH_COPY_RELATIVE => match git_relative_path(path) {
            Some(r) => r,
            None => return,
        },
        PATH_COPY_ABSOLUTE => path.to_vec(),
        _ => return,
    };
    // SAFETY: app is the application (not NULL); its window NULL or a
    // live widget, taken with a reference of its own
    let window: Option<gtk4::Widget> = unsafe {
        let w = (*app).window.ptr();
        (!w.is_null()).then(|| from_glib_none(w.cast()))
    };
    if let Some(window) = window {
        window.clipboard().set_text(&String::from_utf8_lossy(&text));
    }
    notice(app, Some(&crate::glib::printf_s(&tr("Copied “%s”"), &text)), false);
}

/// copy_path() of a C string
///
/// # Safety
/// `app` is NULL or the application (with its window), `path` NULL or a C
/// string.
pub unsafe extern "C" fn path_copy(app: *mut AppData, path: *const c_char, kind: c_int) {
    copy_path(app, crate::glib::cstr(path).unwrap_or_default(), kind)
}
