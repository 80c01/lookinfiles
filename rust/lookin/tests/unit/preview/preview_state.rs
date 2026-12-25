//! preview_state (rust/lookin/src/preview/preview_state.rs): what the
//! preview shows.

use lookin::core::app_types::App;
use crate::support::Suite;
use lookin::core::app_types::AppData;
use lookin::preview::preview_state::{self, *};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "preview_state",
    display: false,
    cases: &[
        ("defaults", defaults),
        ("file", file),
        ("detected", detected),
        ("page", page),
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

/// The text of a value of the state
fn text(value: Option<Vec<u8>>) -> Option<String> {
    value.map(|v| String::from_utf8(v).expect("UTF-8"))
}

fn set_file(app: App, path: Option<&str>, name: Option<&str>) {
    preview_state::set_file(app, path.map(str::as_bytes), name.map(str::as_bytes));
}

fn defaults() {
    let app = new_app();
    assert_eq!(text(preview_state::path(app)), None);
    assert_eq!(text(preview_state::name(app)), None);
    assert_eq!(preview_state_kind(app), FILE_KIND_TEXT);
    assert!(preview_state_raw(app) == 0);
    assert_eq!(preview_state_zoom(app), 1.0);
    assert_eq!(preview_state_pages(app), 0);
    preview_state_free(app);
}

fn file() {
    let app = new_app();
    set_file(app, Some("/tmp/a.txt"), Some("a.txt"));
    {
        assert_eq!(text(preview_state::path(app)).as_deref(), Some("/tmp/a.txt"));
        assert_eq!(text(preview_state::name(app)).as_deref(), Some("a.txt"));
        // The current values given back
        preview_state::set_file(app, preview_state::path(app).as_deref(), preview_state::name(app).as_deref());
        assert_eq!(text(preview_state::path(app)).as_deref(), Some("/tmp/a.txt"));
        assert_eq!(text(preview_state::name(app)).as_deref(), Some("a.txt"));
        assert!(preview_state::is_path(app, b"/tmp/a.txt") && !preview_state::is_path(app, b"/tmp/a.tx"));
    }
    set_file(app, None, Some("ignored"));
    assert!(!preview_state::is_path(app, b""));
    assert_eq!(text(preview_state::path(app)), None);
    assert_eq!(text(preview_state::name(app)), None);
    assert_eq!(preview_state_zoom(app), 1.0);
    preview_state_free(app);
    assert!(!preview_state_made(app));
}

static UTF8: &std::ffi::CStr = c"UTF-8";
static LATIN1: &std::ffi::CStr = c"ISO-8859-1";

fn set_detected(app: App, kind: c_int, encoding: &'static std::ffi::CStr, content_type: Option<&str>) -> bool {
    preview_state::set_detected(app, kind, Some(encoding), content_type.map(str::as_bytes))
}

fn detected() {
    let app = new_app();
    assert!(set_detected(app, FILE_KIND_MARKDOWN, UTF8, Some("text/markdown")));
    assert!(!set_detected(app, FILE_KIND_MARKDOWN, UTF8, Some("text/markdown")));
    assert_eq!(preview_state_kind(app), FILE_KIND_MARKDOWN);
    assert!(preview_state::encoding(app) == Some(UTF8));
    assert_eq!(text(preview_state::content_type(app)).as_deref(), Some("text/markdown"));
    assert!(set_detected(app, FILE_KIND_MARKDOWN, UTF8, None));
    assert_eq!(text(preview_state::content_type(app)), None);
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

fn flags() {
    let app = new_app();
    assert!(preview_state_from_editor(app) == 0);
    assert!(preview_state_slides(app) == 0);
    assert_eq!(preview_state::encoding(app), None);
    assert_eq!(text(preview_state::content_type(app)), None);
    // Set after the file, cleared by the next file
    set_file(app, Some("/tmp/a.txt"), Some("a.txt"));
    preview_state_set_from_editor(app);
    assert!(preview_state_from_editor(app) != 0);
    set_file(app, Some("/tmp/b.txt"), Some("b.txt"));
    assert!(preview_state_from_editor(app) == 0);
    preview_state_set_from_editor(app);
    set_file(app, None, None);
    assert!(preview_state_from_editor(app) == 0);
    // A file with no name
    set_file(app, Some("/tmp/c.txt"), None);
    assert_eq!(text(preview_state::path(app)).as_deref(), Some("/tmp/c.txt"));
    assert_eq!(text(preview_state::name(app)), None);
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
    assert!(preview_state::encoding(app) == Some(LATIN1));
    // another copy: compared by text
    assert!(!set_detected(app, FILE_KIND_MARKDOWN, LATIN1, Some("text/plain")));
    assert!(set_detected(app, FILE_KIND_MARKDOWN, LATIN1, Some("text/x-c")));
    assert_eq!(preview_state_kind(app), FILE_KIND_MARKDOWN);
    assert_eq!(text(preview_state::content_type(app)).as_deref(), Some("text/x-c"));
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
