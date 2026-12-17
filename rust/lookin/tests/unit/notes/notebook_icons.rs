//! notebook_icons: notebook and bookmark folder icon names.

use crate::support::{borrowed, cstr, Suite};
use lookin::notes::notebook_icons::{bookmark_folder_icon_normalize, notebook_icon_normalize, NOTEBOOK_ICONS};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "notebook_icons",
    display: false,
    cases: &[
        ("presets_kept", presets_kept),
        ("legacy_emoji", legacy_emoji),
        ("unknown", unknown),
        ("bookmark_folder", bookmark_folder),
    ],
    ..Suite::BASE
};

// src/notes/notebook_icons.h
const NOTEBOOK_ICON_DEFAULT: &str = "notebook";
const BOOKMARK_FOLDER_ICON_DEFAULT: &str = "folder";

/// The presets (NOTEBOOK_ICONS without its NULL end)
fn presets() -> Vec<&'static str> {
    // NOTEBOOK_ICONS is an array of C string pointers (repr(transparent)),
    // NULL-terminated
    let p = NOTEBOOK_ICONS.as_ptr() as *const *const c_char;
    let mut v = Vec::new();
    let mut i = 0;
    // SAFETY: the array ends with NULL; its strings are static literals
    unsafe {
        while !(*p.add(i)).is_null() {
            v.push(borrowed(*p.add(i)).unwrap());
            i += 1;
        }
    }
    v
}

fn notebook(s: Option<&str>) -> Option<&'static str> {
    let c = s.map(cstr);
    // SAFETY: NULL or a C string; the result is a static string
    unsafe { borrowed(notebook_icon_normalize(c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) }
}

fn folder(s: Option<&str>) -> Option<&'static str> {
    let c = s.map(cstr);
    // SAFETY: NULL or a C string; the result is a static string
    unsafe { borrowed(bookmark_folder_icon_normalize(c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) }
}

fn presets_kept() {
    for icon in presets() {
        assert_eq!(notebook(Some(icon)), Some(icon));
    }
    assert_eq!(presets()[0], NOTEBOOK_ICON_DEFAULT);
}

fn legacy_emoji() {
    assert_eq!(notebook(Some("📓")), Some("notebook"));
    assert_eq!(notebook(Some("💼")), Some("folder-documents"));
    assert_eq!(notebook(Some("☕")), Some("emoji-food"));
}

fn unknown() {
    assert_eq!(notebook(None), Some(NOTEBOOK_ICON_DEFAULT));
    assert_eq!(notebook(Some("")), Some(NOTEBOOK_ICON_DEFAULT));
    assert_eq!(notebook(Some("🦊")), Some(NOTEBOOK_ICON_DEFAULT));
    assert_eq!(notebook(Some("../etc")), Some(NOTEBOOK_ICON_DEFAULT));
}

fn bookmark_folder() {
    for icon in presets() {
        assert_eq!(folder(Some(icon)), Some(icon));
    }
    assert_eq!(folder(None), Some(BOOKMARK_FOLDER_ICON_DEFAULT));
    assert_eq!(folder(Some("📓")), Some(BOOKMARK_FOLDER_ICON_DEFAULT));
    assert_eq!(folder(Some("../etc")), Some(BOOKMARK_FOLDER_ICON_DEFAULT));
}
