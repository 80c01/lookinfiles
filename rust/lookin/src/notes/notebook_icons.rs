//! Notebook and bookmark folder icons (src/notes/notebook_icons.h)

use std::ffi::{c_char, CStr};

pub const NOTEBOOK_ICON_DEFAULT: &std::ffi::CStr = c"notebook";
pub const BOOKMARK_FOLDER_ICON_DEFAULT: &CStr = c"folder";

/// A static C string pointer that can live in a static
#[repr(transparent)]
pub struct StaticStr(*const c_char);
// SAFETY: it points to read-only string literals
unsafe impl Sync for StaticStr {}

macro_rules! s {
    ($t:literal) => {
        StaticStr(concat!($t, "\0").as_ptr() as *const c_char)
    };
}

/// NOTEBOOK_ICONS: the icons offered, NULL-terminated
pub static NOTEBOOK_ICONS: [StaticStr; 23] = [
    s!("notebook"), s!("folder-documents"), s!("emoji-objects"), s!("applications-science"), s!("starred"),
    s!("applications-engineering"), s!("applications-graphics"), s!("applications-games"), s!("emoji-travel"),
    s!("document-edit"), s!("folder"), s!("emoji-flags"), s!("emoji-food"), s!("system-lock-screen"),
    s!("emoji-nature"), s!("emoji-people"), s!("emoji-activities"), s!("emoji-symbols"), s!("x-office-calendar"),
    s!("folder-music"), s!("folder-pictures"), s!("weather-clear"), StaticStr(std::ptr::null()),
];

const NOTEBOOK_DEFAULT: &CStr = c"notebook";
const FOLDER_DEFAULT: &CStr = c"folder";

/// Emoji presets of older versions -> icon
const LEGACY: [(&str, &CStr); 18] = [
    ("📓", c"notebook"), ("💼", c"folder-documents"), ("💡", c"emoji-objects"), ("📚", c"folder-documents"),
    ("🔬", c"applications-science"), ("🎯", c"starred"), ("🛠", c"applications-engineering"),
    ("🎨", c"applications-graphics"), ("⭐", c"starred"), ("🚀", c"emoji-travel"), ("📝", c"document-edit"),
    ("📁", c"folder"), ("🏷️", c"emoji-flags"), ("☕", c"emoji-food"), ("🔒", c"system-lock-screen"),
    ("🌍", c"emoji-nature"), ("❤️", c"emoji-people"), ("📅", c"x-office-calendar"),
];

/// stored as one of NOTEBOOK_ICONS (its static string), or NULL
fn preset(stored: &[u8]) -> Option<*const c_char> {
    NOTEBOOK_ICONS
        .iter()
        .take_while(|s| !s.0.is_null())
        // SAFETY: the entries are NUL-terminated literals
        .find(|s| unsafe { CStr::from_ptr(s.0) }.to_bytes() == stored)
        .map(|s| s.0)
}

/// # Safety
/// `stored` is NULL or a C string.
pub unsafe extern "C" fn notebook_icon_normalize(stored: *const c_char) -> *const c_char {
    let Some(stored) = crate::glib::cstr(stored) else { return NOTEBOOK_DEFAULT.as_ptr() };
    if let Some(p) = preset(stored) {
        return p;
    }
    LEGACY.iter().find(|(e, _)| e.as_bytes() == stored).map_or(NOTEBOOK_DEFAULT.as_ptr(), |(_, i)| i.as_ptr())
}

/// # Safety
/// `stored` is NULL or a C string.
pub unsafe extern "C" fn bookmark_folder_icon_normalize(stored: *const c_char) -> *const c_char {
    crate::glib::cstr(stored).and_then(preset).unwrap_or(FOLDER_DEFAULT.as_ptr())
}
