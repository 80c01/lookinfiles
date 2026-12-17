//! preview_state (rust/lookin/src/preview/preview_state.rs): what the
//! preview shows.

use crate::support::{borrowed, cstr, Suite};
use lookin::core::app_types::AppData;
use lookin::preview::preview_state::*;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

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

// FileKind (src/core/file_types.h)
const FILE_KIND_TEXT: c_int = 0;
const FILE_KIND_MARKDOWN: c_int = 1;

/// AppData app = {0}
fn new_app() -> Box<AppData> {
    // SAFETY: AppData is plain C data: all zero is its empty state
    Box::new(unsafe { std::mem::zeroed() })
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of the state, alive while compared
    unsafe { borrowed(p) }
}

/// A NULL or C string pointer of an Option<CString>
fn ptr(c: &Option<std::ffi::CString>) -> *const c_char {
    c.as_ref().map_or(null(), |c| c.as_ptr())
}

fn set_file(app: &mut AppData, path: Option<&str>, name: Option<&str>) {
    let (p, n) = (path.map(cstr), name.map(cstr));
    // SAFETY: a live AppData, NULL or C strings
    unsafe { preview_state_set_file(app, ptr(&p), ptr(&n)) };
}

fn defaults() {
    let mut app = new_app();
    // SAFETY: a live AppData in every call
    unsafe {
        assert_eq!(s(preview_state_path(&*app)), None);
        assert_eq!(s(preview_state_name(&*app)), None);
        assert_eq!(preview_state_kind(&*app), FILE_KIND_TEXT);
        assert!(preview_state_raw(&*app) == 0);
        assert_eq!(preview_state_zoom(&*app), 1.0);
        assert_eq!(preview_state_pages(&*app), 0);
        preview_state_free(&mut *app);
    }
}

fn file() {
    let mut app = new_app();
    set_file(&mut app, Some("/tmp/a.txt"), Some("a.txt"));
    // SAFETY: a live AppData in every call
    unsafe {
        assert_eq!(s(preview_state_path(&*app)), Some("/tmp/a.txt"));
        assert_eq!(s(preview_state_name(&*app)), Some("a.txt"));
        // The current values given back
        preview_state_set_file(&mut *app, preview_state_path(&*app), preview_state_name(&*app));
        assert_eq!(s(preview_state_path(&*app)), Some("/tmp/a.txt"));
        assert_eq!(s(preview_state_name(&*app)), Some("a.txt"));
    }
    set_file(&mut app, None, Some("ignored"));
    // SAFETY: as above
    unsafe {
        assert_eq!(s(preview_state_path(&*app)), None);
        assert_eq!(s(preview_state_name(&*app)), None);
        assert_eq!(preview_state_zoom(&*app), 1.0);
        preview_state_free(&mut *app);
    }
    assert!(app.preview_state.is_null());
}

static UTF8: &std::ffi::CStr = c"UTF-8";
static LATIN1: &std::ffi::CStr = c"ISO-8859-1";

fn set_detected(app: &mut AppData, kind: c_int, encoding: &'static std::ffi::CStr, content_type: Option<&str>) -> bool {
    let ct = content_type.map(cstr);
    // SAFETY: a live AppData; a static encoding (kept as a pointer); NULL or
    // a C string (copied)
    unsafe { preview_state_set_detected(app, kind, encoding.as_ptr(), ptr(&ct)) != 0 }
}

fn detected() {
    let mut app = new_app();
    assert!(set_detected(&mut app, FILE_KIND_MARKDOWN, UTF8, Some("text/markdown")));
    assert!(!set_detected(&mut app, FILE_KIND_MARKDOWN, UTF8, Some("text/markdown")));
    // SAFETY: a live AppData
    unsafe {
        assert_eq!(preview_state_kind(&*app), FILE_KIND_MARKDOWN);
        assert!(preview_state_encoding(&*app) == UTF8.as_ptr());
        assert_eq!(s(preview_state_content_type(&*app)), Some("text/markdown"));
    }
    assert!(set_detected(&mut app, FILE_KIND_MARKDOWN, UTF8, None));
    // SAFETY: a live AppData
    unsafe {
        assert_eq!(s(preview_state_content_type(&*app)), None);
        preview_state_free(&mut *app);
    }
}

fn page() {
    let mut app = new_app();
    // SAFETY: a live AppData in every call
    unsafe {
        preview_state_set_page(&mut *app, 3, 5);
        assert_eq!(preview_state_page(&*app), 3);
        assert_eq!(preview_state_pages(&*app), 5);
        preview_state_set_page(&mut *app, preview_state_page(&*app), 2);
        assert_eq!(preview_state_page(&*app), 2);
        preview_state_set_raw(&mut *app, 1);
        preview_state_set_zoom(&mut *app, 2.5);
        assert!(preview_state_raw(&*app) != 0);
        assert_eq!(preview_state_zoom(&*app), 2.5);
        preview_state_free(&mut *app);
    }
}

fn null_app() {
    // SAFETY: every getter takes NULL
    unsafe {
        assert_eq!(s(preview_state_path(null())), None);
        assert_eq!(s(preview_state_name(null())), None);
        assert!(preview_state_from_editor(null()) == 0);
        assert_eq!(preview_state_kind(null()), FILE_KIND_TEXT);
        assert_eq!(s(preview_state_content_type(null())), None);
        assert_eq!(s(preview_state_encoding(null())), None);
        assert!(preview_state_raw(null()) == 0);
        assert_eq!(preview_state_zoom(null()), 1.0);
        assert!(preview_state_slides(null()) == 0);
        assert_eq!(preview_state_page(null()), 0);
        assert_eq!(preview_state_pages(null()), 0);
        preview_state_free(null_mut());
    }
}

fn flags() {
    let mut app = new_app();
    // SAFETY: a live AppData in every call
    unsafe {
        assert!(preview_state_from_editor(&*app) == 0);
        assert!(preview_state_slides(&*app) == 0);
        assert_eq!(s(preview_state_encoding(&*app)), None);
        assert_eq!(s(preview_state_content_type(&*app)), None);
    }
    // Set after the file, cleared by the next file
    set_file(&mut app, Some("/tmp/a.txt"), Some("a.txt"));
    // SAFETY: a live AppData
    unsafe { preview_state_set_from_editor(&mut *app) };
    // SAFETY: a live AppData
    assert!(unsafe { preview_state_from_editor(&*app) } != 0);
    set_file(&mut app, Some("/tmp/b.txt"), Some("b.txt"));
    // SAFETY: a live AppData
    assert!(unsafe { preview_state_from_editor(&*app) } == 0);
    // SAFETY: a live AppData
    unsafe { preview_state_set_from_editor(&mut *app) };
    set_file(&mut app, None, None);
    // SAFETY: a live AppData
    assert!(unsafe { preview_state_from_editor(&*app) } == 0);
    // A file with no name
    set_file(&mut app, Some("/tmp/c.txt"), None);
    // SAFETY: a live AppData in every call
    unsafe {
        assert_eq!(s(preview_state_path(&*app)), Some("/tmp/c.txt"));
        assert_eq!(s(preview_state_name(&*app)), None);
        // Any true value is TRUE
        preview_state_set_slides(&mut *app, 7);
        assert_eq!(preview_state_slides(&*app), 1);
        preview_state_set_raw(&mut *app, 5);
        assert_eq!(preview_state_raw(&*app), 1);
        preview_state_set_slides(&mut *app, 0);
        assert!(preview_state_slides(&*app) == 0);
        preview_state_set_raw(&mut *app, 0);
        assert!(preview_state_raw(&*app) == 0);
    }
    // Each of the three detected values alone is a change
    assert!(set_detected(&mut app, FILE_KIND_TEXT, UTF8, Some("text/plain")));
    assert!(set_detected(&mut app, FILE_KIND_MARKDOWN, UTF8, Some("text/plain")));
    assert!(set_detected(&mut app, FILE_KIND_MARKDOWN, LATIN1, Some("text/plain")));
    // SAFETY: a live AppData
    assert!(unsafe { preview_state_encoding(&*app) } == LATIN1.as_ptr());
    // another copy: compared by text
    assert!(!set_detected(&mut app, FILE_KIND_MARKDOWN, LATIN1, Some("text/plain")));
    assert!(set_detected(&mut app, FILE_KIND_MARKDOWN, LATIN1, Some("text/x-c")));
    // SAFETY: a live AppData in every call
    unsafe {
        assert_eq!(preview_state_kind(&*app), FILE_KIND_MARKDOWN);
        assert_eq!(s(preview_state_content_type(&*app)), Some("text/x-c"));
        // The page clamped; the zoom kept as given
        preview_state_set_page(&mut *app, 9, 4);
        assert_eq!(preview_state_page(&*app), 4);
        assert_eq!(preview_state_pages(&*app), 4);
        preview_state_set_page(&mut *app, 0, 0);
        assert_eq!(preview_state_page(&*app), 0);
        preview_state_set_zoom(&mut *app, 0.25);
        assert_eq!(preview_state_zoom(&*app), 0.25);
        // Freed: the defaults again
        preview_state_free(&mut *app);
        assert!(app.preview_state.is_null());
        assert_eq!(preview_state_kind(&*app), FILE_KIND_TEXT);
        assert_eq!(preview_state_zoom(&*app), 1.0);
        preview_state_free(&mut *app);
    }
}
