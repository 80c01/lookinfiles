//! Notebook and bookmark folder icons (notes/notebook_icons.rs)

#![forbid(unsafe_code)]

use std::ffi::CStr;

pub const NOTEBOOK_ICON_DEFAULT: &std::ffi::CStr = c"notebook";
pub const BOOKMARK_FOLDER_ICON_DEFAULT: &CStr = c"folder";

/// NOTEBOOK_ICONS: the icons offered
pub static NOTEBOOK_ICONS: [&CStr; 22] = [
    c"notebook",
    c"folder-documents",
    c"emoji-objects",
    c"applications-science",
    c"starred",
    c"applications-engineering",
    c"applications-graphics",
    c"applications-games",
    c"emoji-travel",
    c"document-edit",
    c"folder",
    c"emoji-flags",
    c"emoji-food",
    c"system-lock-screen",
    c"emoji-nature",
    c"emoji-people",
    c"emoji-activities",
    c"emoji-symbols",
    c"x-office-calendar",
    c"folder-music",
    c"folder-pictures",
    c"weather-clear",
];

const NOTEBOOK_DEFAULT: &CStr = c"notebook";
const FOLDER_DEFAULT: &CStr = c"folder";

/// Emoji presets of older versions -> icon
const LEGACY: [(&str, &CStr); 18] = [
    ("📓", c"notebook"),
    ("💼", c"folder-documents"),
    ("💡", c"emoji-objects"),
    ("📚", c"folder-documents"),
    ("🔬", c"applications-science"),
    ("🎯", c"starred"),
    ("🛠", c"applications-engineering"),
    ("🎨", c"applications-graphics"),
    ("⭐", c"starred"),
    ("🚀", c"emoji-travel"),
    ("📝", c"document-edit"),
    ("📁", c"folder"),
    ("🏷️", c"emoji-flags"),
    ("☕", c"emoji-food"),
    ("🔒", c"system-lock-screen"),
    ("🌍", c"emoji-nature"),
    ("❤️", c"emoji-people"),
    ("📅", c"x-office-calendar"),
];

/// stored as one of NOTEBOOK_ICONS (its static string), or None
fn preset(stored: &[u8]) -> Option<&'static CStr> {
    NOTEBOOK_ICONS.iter().find(|s| s.to_bytes() == stored).copied()
}

/// The icon of a notebook stored as stored (None: none stored): a preset,
/// the icon of an emoji of older versions, else the default
pub fn notebook_icon_normalize(stored: Option<&[u8]>) -> &'static CStr {
    let Some(stored) = stored else { return NOTEBOOK_DEFAULT };
    if let Some(p) = preset(stored) {
        return p;
    }
    LEGACY.iter().find(|(e, _)| e.as_bytes() == stored).map_or(NOTEBOOK_DEFAULT, |(_, i)| i)
}

/// The icon of a bookmark folder stored as stored: a preset, else the default
pub fn bookmark_folder_icon_normalize(stored: Option<&[u8]>) -> &'static CStr {
    stored.and_then(preset).unwrap_or(FOLDER_DEFAULT)
}
