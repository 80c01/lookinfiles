//! preview_state (rust/lookin/src/preview/preview_state.rs): what the
//! preview shows.

use crate::support::Suite;
use lookin::core::app_types::App;
use lookin::core::app_types::AppData;
use lookin::core::file_types::FileKind;

pub const SUITE: Suite = Suite {
    name: "preview_state",
    display: false,
    cases: &[("defaults", defaults), ("file", file), ("detected", detected), ("page", page), ("flags", flags)],
    ..Suite::BASE
};

// FileKind (core/file_types.rs)

/// AppData app = {0}
fn new_app() -> App {
    AppData::new()
}

/// The text of a value of the state
fn text(value: Option<Vec<u8>>) -> Option<String> {
    value.map(|v| String::from_utf8(v).expect("UTF-8"))
}

fn set_file(app: App, path: Option<&str>, name: Option<&str>) {
    app.preview.set_file(path.map(str::as_bytes), name.map(str::as_bytes));
}

fn defaults() {
    let app = new_app();
    assert_eq!(text(app.preview.path()), None);
    assert_eq!(text(app.preview.name()), None);
    assert_eq!(app.preview.kind(), FileKind::Text);
    assert!(!app.preview.raw());
    assert_eq!(app.preview.zoom(), 1.0);
    assert_eq!(app.preview.pages(), 0);
    app.preview.state_free();
}

fn file() {
    let app = new_app();
    set_file(app, Some("/tmp/a.txt"), Some("a.txt"));
    {
        assert_eq!(text(app.preview.path()).as_deref(), Some("/tmp/a.txt"));
        assert_eq!(text(app.preview.name()).as_deref(), Some("a.txt"));
        // The current values given back
        app.preview.set_file(app.preview.path().as_deref(), app.preview.name().as_deref());
        assert_eq!(text(app.preview.path()).as_deref(), Some("/tmp/a.txt"));
        assert_eq!(text(app.preview.name()).as_deref(), Some("a.txt"));
        assert!(app.preview.is_path(b"/tmp/a.txt") && !app.preview.is_path(b"/tmp/a.tx"));
    }
    set_file(app, None, Some("ignored"));
    assert!(!app.preview.is_path(b""));
    assert_eq!(text(app.preview.path()), None);
    assert_eq!(text(app.preview.name()), None);
    assert_eq!(app.preview.zoom(), 1.0);
    app.preview.state_free();
    assert!(!app.preview.state_made());
}

static UTF8: &str = "UTF-8";
static LATIN1: &str = "ISO-8859-1";

fn set_detected(app: App, kind: FileKind, encoding: &'static str, content_type: Option<&str>) -> bool {
    app.preview.set_detected(kind, Some(encoding), content_type.map(str::as_bytes))
}

fn detected() {
    let app = new_app();
    assert!(set_detected(app, FileKind::Markdown, UTF8, Some("text/markdown")));
    assert!(!set_detected(app, FileKind::Markdown, UTF8, Some("text/markdown")));
    assert_eq!(app.preview.kind(), FileKind::Markdown);
    assert!(app.preview.encoding() == Some(UTF8));
    assert_eq!(text(app.preview.content_type()).as_deref(), Some("text/markdown"));
    assert!(set_detected(app, FileKind::Markdown, UTF8, None));
    assert_eq!(text(app.preview.content_type()), None);
    app.preview.state_free();
}

fn page() {
    let app = new_app();
    app.preview.set_page(3, 5);
    assert_eq!(app.preview.page(), 3);
    assert_eq!(app.preview.pages(), 5);
    app.preview.set_page(app.preview.page(), 2);
    assert_eq!(app.preview.page(), 2);
    app.preview.set_raw(true);
    app.preview.set_zoom(2.5);
    assert!(app.preview.raw());
    assert_eq!(app.preview.zoom(), 2.5);
    app.preview.state_free();
}

fn flags() {
    let app = new_app();
    assert!(!app.preview.from_editor());
    assert!(!app.preview.slides());
    assert_eq!(app.preview.encoding(), None);
    assert_eq!(text(app.preview.content_type()), None);
    // Set after the file, cleared by the next file
    set_file(app, Some("/tmp/a.txt"), Some("a.txt"));
    app.preview.set_from_editor();
    assert!(app.preview.from_editor());
    set_file(app, Some("/tmp/b.txt"), Some("b.txt"));
    assert!(!app.preview.from_editor());
    app.preview.set_from_editor();
    set_file(app, None, None);
    assert!(!app.preview.from_editor());
    // A file with no name
    set_file(app, Some("/tmp/c.txt"), None);
    assert_eq!(text(app.preview.path()).as_deref(), Some("/tmp/c.txt"));
    assert_eq!(text(app.preview.name()), None);
    app.preview.set_slides(true);
    assert!(app.preview.slides());
    app.preview.set_raw(true);
    assert!(app.preview.raw());
    app.preview.set_slides(false);
    assert!(!app.preview.slides());
    app.preview.set_raw(false);
    assert!(!app.preview.raw());
    // Each of the three detected values alone is a change
    assert!(set_detected(app, FileKind::Text, UTF8, Some("text/plain")));
    assert!(set_detected(app, FileKind::Markdown, UTF8, Some("text/plain")));
    assert!(set_detected(app, FileKind::Markdown, LATIN1, Some("text/plain")));
    assert!(app.preview.encoding() == Some(LATIN1));
    // another copy: compared by text
    assert!(!set_detected(app, FileKind::Markdown, LATIN1, Some("text/plain")));
    assert!(set_detected(app, FileKind::Markdown, LATIN1, Some("text/x-c")));
    assert_eq!(app.preview.kind(), FileKind::Markdown);
    assert_eq!(text(app.preview.content_type()).as_deref(), Some("text/x-c"));
    // The page clamped; the zoom kept as given
    app.preview.set_page(9, 4);
    assert_eq!(app.preview.page(), 4);
    assert_eq!(app.preview.pages(), 4);
    app.preview.set_page(0, 0);
    assert_eq!(app.preview.page(), 0);
    app.preview.set_zoom(0.25);
    assert_eq!(app.preview.zoom(), 0.25);
    // Freed: the defaults again
    app.preview.state_free();
    assert!(!app.preview.state_made());
    assert_eq!(app.preview.kind(), FileKind::Text);
    assert_eq!(app.preview.zoom(), 1.0);
    app.preview.state_free();
}
