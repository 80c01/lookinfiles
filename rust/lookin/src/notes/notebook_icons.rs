//! Notebook and bookmark folder icons (notes/notebook_icons.rs)

#![forbid(unsafe_code)]

pub const NOTEBOOK_ICON_DEFAULT: &str = "notebook";
pub const BOOKMARK_FOLDER_ICON_DEFAULT: &str = "folder";

/// NOTEBOOK_ICONS: the icons offered
pub static NOTEBOOK_ICONS: [&str; 22] = [
    "notebook",
    "folder-documents",
    "emoji-objects",
    "applications-science",
    "starred",
    "applications-engineering",
    "applications-graphics",
    "applications-games",
    "emoji-travel",
    "document-edit",
    "folder",
    "emoji-flags",
    "emoji-food",
    "system-lock-screen",
    "emoji-nature",
    "emoji-people",
    "emoji-activities",
    "emoji-symbols",
    "x-office-calendar",
    "folder-music",
    "folder-pictures",
    "weather-clear",
];

const NOTEBOOK_DEFAULT: &str = "notebook";
const FOLDER_DEFAULT: &str = "folder";

/// Emoji presets of older versions -> icon
const LEGACY: [(&str, &str); 18] = [
    ("📓", "notebook"),
    ("💼", "folder-documents"),
    ("💡", "emoji-objects"),
    ("📚", "folder-documents"),
    ("🔬", "applications-science"),
    ("🎯", "starred"),
    ("🛠", "applications-engineering"),
    ("🎨", "applications-graphics"),
    ("⭐", "starred"),
    ("🚀", "emoji-travel"),
    ("📝", "document-edit"),
    ("📁", "folder"),
    ("🏷️", "emoji-flags"),
    ("☕", "emoji-food"),
    ("🔒", "system-lock-screen"),
    ("🌍", "emoji-nature"),
    ("❤️", "emoji-people"),
    ("📅", "x-office-calendar"),
];

/// stored as one of NOTEBOOK_ICONS (its static string), or None
fn preset(stored: &[u8]) -> Option<&'static str> {
    NOTEBOOK_ICONS.iter().find(|s| s.as_bytes() == stored).copied()
}

/// The icon of a notebook stored as stored (None: none stored): a preset,
/// the icon of an emoji of older versions, else the default
pub fn notebook_icon_normalize(stored: Option<&[u8]>) -> &'static str {
    let Some(stored) = stored else { return NOTEBOOK_DEFAULT };
    if let Some(p) = preset(stored) {
        return p;
    }
    LEGACY.iter().find(|(e, _)| e.as_bytes() == stored).map_or(NOTEBOOK_DEFAULT, |(_, i)| i)
}

/// The icon of a bookmark folder stored as stored: a preset, else the default
pub fn bookmark_folder_icon_normalize(stored: Option<&[u8]>) -> &'static str {
    stored.and_then(preset).unwrap_or(FOLDER_DEFAULT)
}
