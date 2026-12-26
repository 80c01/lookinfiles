//! Copying a file's name or path (core/path_copy.rs): Copy Name / Copy
//! Git Relative Path / Copy Path, the items of the explorer, editor tab and
//! Preview tab menus.

#![forbid(unsafe_code)]

use crate::core::app_events::notice;
use crate::core::app_types::App;
use crate::gettext::tr;
use crate::git::git_utils::git_relative_path;
use gtk4::prelude::*;

/// The form of a path copied
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PathCopy {
    Name,
    Relative,
    Absolute,
}

/// Whether path is in a git repository (Copy Git Relative Path is shown)
pub fn has_relative(path: &[u8]) -> bool {
    git_relative_path(path).is_some()
}

/// Copy that form of path to the clipboard, with a notice
pub fn copy_path(app: App, path: &[u8], kind: PathCopy) {
    if path.is_empty() {
        return;
    }
    let text = match kind {
        PathCopy::Name => crate::glib::basename(path).to_vec(),
        PathCopy::Relative => match git_relative_path(path) {
            Some(r) => r,
            None => return,
        },
        PathCopy::Absolute => path.to_vec(),
    };
    if let Some(window) = app.frame.window.get() {
        window.clipboard().set_text(&String::from_utf8_lossy(&text));
    }
    notice(app, Some(&crate::glib::printf_s(&tr("Copied “%s”"), &text)), false);
}
