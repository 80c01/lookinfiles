//! Copying a file's name or path (core/path_copy.rs): Copy Name / Copy
//! Git Relative Path / Copy Path, the items of the explorer, editor tab and
//! Preview tab menus.

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::git::git_utils::git_relative_path;
use crate::glib::{Gboolean, FALSE};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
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
    let Some(path) = crate::glib::cstr(path).filter(|p| !app.is_null() && !p.is_empty()) else { return };
    let text = match kind {
        PATH_COPY_NAME => crate::glib::basename(path).to_vec(),
        PATH_COPY_RELATIVE => match git_relative_path(path) {
            Some(r) => r,
            None => return,
        },
        PATH_COPY_ABSOLUTE => path.to_vec(),
        _ => return,
    };
    let window = (*app).window;
    if !window.is_null() {
        let window: gtk4::Widget = from_glib_none(window.cast::<gtk4::ffi::GtkWidget>());
        window.clipboard().set_text(&String::from_utf8_lossy(&text));
    }
    let msg = crate::glib::cstring(&crate::glib::printf_s(&tr("Copied “%s”"), &text));
    app_notice(app, msg.as_ptr(), FALSE);
}
