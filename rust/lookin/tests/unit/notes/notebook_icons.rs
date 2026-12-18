//! notebook_icons: notebook and bookmark folder icon names.

use crate::support::Suite;
use lookin::notes::notebook_icons::{bookmark_folder_icon_normalize, notebook_icon_normalize, NOTEBOOK_ICONS};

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

// notes/notebook_icons.rs
const NOTEBOOK_ICON_DEFAULT: &str = "notebook";
const BOOKMARK_FOLDER_ICON_DEFAULT: &str = "folder";

/// The presets
fn presets() -> Vec<&'static str> {
    NOTEBOOK_ICONS.iter().map(|c| c.to_str().unwrap()).collect()
}

fn notebook(s: Option<&str>) -> Option<&'static str> {
    notebook_icon_normalize(s.map(str::as_bytes)).to_str().ok()
}

fn folder(s: Option<&str>) -> Option<&'static str> {
    bookmark_folder_icon_normalize(s.map(str::as_bytes)).to_str().ok()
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
