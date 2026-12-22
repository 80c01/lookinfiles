//! preview_state (rust/lookin/src/preview/preview_state.rs): what the
//! preview shows.

use lookin::core::app_types::App;
use crate::support::{borrowed, cstr, Suite};
use lookin::core::app_types::AppData;
use lookin::preview::preview_state::*;
use std::ffi::{c_char, c_int};
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "preview_state",
    display: false,
    cases: &[
        ("defaults", defaults),
        ("file", file),
        ("detected", detected),
        ("page", page),
        ("null_app", null_app),
        ("flags", flags),
    ],
    ..Suite::BASE
};

// FileKind (core/file_types.rs)
use lookin::core::file_types::{FILE_KIND_MARKDOWN, FILE_KIND_TEXT};

/// AppData app = {0}
fn new_app() -> App {
    AppData::new()
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of the state, alive while compared
    unsafe { borrowed(p) }
}

/// A NULL or C string pointer of an Option<CString>
fn ptr(c: &Option<std::ffi::CString>) -> *const c_char {
    c.as_ref().map_or(null(), |c| c.as_ptr())
}

fn set_file(app: App, path: Option<&str>, name: Option<&str>) {
    let (p, n) = (path.map(cstr), name.map(cstr));
    // SAFETY: a live AppData, NULL or C strings
    unsafe { preview_state_set_file(app, ptr(&p), ptr(&n)) };
}

fn defaults() {
    let app = new_app();
    assert_eq!(s(preview_state_path(app)), None);
    assert_eq!(s(preview_state_name(app)), None);
    assert_eq!(preview_state_kind(app), FILE_KIND_TEXT);
    assert!(preview_state_raw(app) == 0);
    assert_eq!(preview_state_zoom(app), 1.0);
    assert_eq!(preview_state_pages(app), 0);
    preview_state_free(app);
}

fn file() {
    let app = new_app();
    set_file(app, Some("/tmp/a.txt"), Some("a.txt"));
    // SAFETY: a live AppData in every call
    unsafe {
        assert_eq!(s(preview_state_path(app)), Some("/tmp/a.txt"));
        assert_eq!(s(preview_state_name(app)), Some("a.txt"));
        // The current values given back
        preview_state_set_file(app, preview_state_path(app), preview_state_name(app));
        assert_eq!(s(preview_state_path(app)), Some("/tmp/a.txt"));
        assert_eq!(s(preview_state_name(app)), Some("a.txt"));
    }
    set_file(app, None, Some("ignored"));
    assert_eq!(s(preview_state_path(app)), None);
    assert_eq!(s(preview_state_name(app)), None);
    assert_eq!(preview_state_zoom(app), 1.0);
    preview_state_free(app);
    assert!(!preview_state_made(app));
}

static UTF8: &std::ffi::CStr = c"UTF-8";
static LATIN1: &std::ffi::CStr = c"ISO-8859-1";

fn set_detected(app: App, kind: c_int, encoding: &'static std::ffi::CStr, content_type: Option<&str>) -> bool {
    let ct = content_type.map(cstr);
    // SAFETY: a live AppData; a static encoding (kept as a pointer); NULL or
    // a C string (copied)
    unsafe { preview_state_set_detected(app, kind, encoding.as_ptr(), ptr(&ct)) != 0 }
}

fn detected() {
    let app = new_app();
    assert!(set_detected(app, FILE_KIND_MARKDOWN, UTF8, Some("text/markdown")));
    assert!(!set_detected(app, FILE_KIND_MARKDOWN, UTF8, Some("text/markdown")));
    assert_eq!(preview_state_kind(app), FILE_KIND_MARKDOWN);
    assert!(preview_state_encoding(app) == UTF8.as_ptr());
    assert_eq!(s(preview_state_content_type(app)), Some("text/markdown"));
    assert!(set_detected(app, FILE_KIND_MARKDOWN, UTF8, None));
    assert_eq!(s(preview_state_content_type(app)), None);
    preview_state_free(app);
}

fn page() {
    let app = new_app();
    preview_state_set_page(app, 3, 5);
    assert_eq!(preview_state_page(app), 3);
    assert_eq!(preview_state_pages(app), 5);
    preview_state_set_page(app, preview_state_page(app), 2);
    assert_eq!(preview_state_page(app), 2);
    preview_state_set_raw(app, 1);
    preview_state_set_zoom(app, 2.5);
    assert!(preview_state_raw(app) != 0);
    assert_eq!(preview_state_zoom(app), 2.5);
    preview_state_free(app);
}

fn null_app() {

}

fn flags() {
    let app = new_app();
    assert!(preview_state_from_editor(app) == 0);
    assert!(preview_state_slides(app) == 0);
    assert_eq!(s(preview_state_encoding(app)), None);
    assert_eq!(s(preview_state_content_type(app)), None);
    // Set after the file, cleared by the next file
    set_file(app, Some("/tmp/a.txt"), Some("a.txt"));
    preview_state_set_from_editor(app);
    // SAFETY: a live AppData
    assert!({ preview_state_from_editor(app) } != 0);
    set_file(app, Some("/tmp/b.txt"), Some("b.txt"));
    // SAFETY: a live AppData
    assert!({ preview_state_from_editor(app) } == 0);
    preview_state_set_from_editor(app);
    set_file(app, None, None);
    // SAFETY: a live AppData
    assert!({ preview_state_from_editor(app) } == 0);
    // A file with no name
    set_file(app, Some("/tmp/c.txt"), None);
    assert_eq!(s(preview_state_path(app)), Some("/tmp/c.txt"));
    assert_eq!(s(preview_state_name(app)), None);
    // Any true value is TRUE
    preview_state_set_slides(app, 7);
    assert_eq!(preview_state_slides(app), 1);
    preview_state_set_raw(app, 5);
    assert_eq!(preview_state_raw(app), 1);
    preview_state_set_slides(app, 0);
    assert!(preview_state_slides(app) == 0);
    preview_state_set_raw(app, 0);
    assert!(preview_state_raw(app) == 0);
    // Each of the three detected values alone is a change
    assert!(set_detected(app, FILE_KIND_TEXT, UTF8, Some("text/plain")));
    assert!(set_detected(app, FILE_KIND_MARKDOWN, UTF8, Some("text/plain")));
    assert!(set_detected(app, FILE_KIND_MARKDOWN, LATIN1, Some("text/plain")));
    // SAFETY: a live AppData
    assert!({ preview_state_encoding(app) } == LATIN1.as_ptr());
    // another copy: compared by text
    assert!(!set_detected(app, FILE_KIND_MARKDOWN, LATIN1, Some("text/plain")));
    assert!(set_detected(app, FILE_KIND_MARKDOWN, LATIN1, Some("text/x-c")));
    assert_eq!(preview_state_kind(app), FILE_KIND_MARKDOWN);
    assert_eq!(s(preview_state_content_type(app)), Some("text/x-c"));
    // The page clamped; the zoom kept as given
    preview_state_set_page(app, 9, 4);
    assert_eq!(preview_state_page(app), 4);
    assert_eq!(preview_state_pages(app), 4);
    preview_state_set_page(app, 0, 0);
    assert_eq!(preview_state_page(app), 0);
    preview_state_set_zoom(app, 0.25);
    assert_eq!(preview_state_zoom(app), 0.25);
    // Freed: the defaults again
    preview_state_free(app);
    assert!(!preview_state_made(app));
    assert_eq!(preview_state_kind(app), FILE_KIND_TEXT);
    assert_eq!(preview_state_zoom(app), 1.0);
    preview_state_free(app);
}
