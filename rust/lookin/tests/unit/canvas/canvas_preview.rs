//! canvas_preview: a note shown read-only in the preview stack as its
//! "canvas" page (texts not editable, nothing targeted or focused, the page
//! sized to its blocks with a margin), shown again in place of the old
//! page; no page for an empty, broken or missing note or without a stack.

use crate::support::app::app_new;
use crate::support::canvas_page_test::page_test_run;
use crate::support::display::no_display;
use crate::support::gui::{all_of, children, has_class, window};
use crate::support::{set_contents, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Fixed, Label, Stack, Text, TextView, Widget};
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_page_private::{CANVAS_SHAPE_ELLIPSE, CANVAS_SHAPE_RECT};
use lookin::canvas::canvas_preview::canvas_preview_show;
use lookin::core::app_types::App;
use std::path::{Path, PathBuf};

pub const SUITE: Suite =
    Suite { name: "canvas_preview", display: true, cases: &[("show", show)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
}

fn note(base: &Path, name: &str, doc: CanvasDoc) -> PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    doc.save(&dir).unwrap();
    dir
}

fn n_children(w: &impl AsRef<Widget>) -> usize {
    children(w).len()
}

/// The page shown, its surface and the size it asks
fn shown_page(stack: &Stack) -> (Widget, Fixed, (i32, i32)) {
    let page = stack.child_by_name("canvas").expect("a page");
    assert!(stack.visible_child().as_ref() == Some(&page));
    let mut fixed: Vec<Fixed> = all_of(&page);
    assert_eq!(fixed.len(), 1);
    let surface = fixed.remove(0);
    let size = surface.size_request();
    (page, surface, size)
}

fn show_note(app: App, dir: Option<&Path>) -> bool {
    canvas_preview_show(app, dir.map(|d| d.to_str().unwrap().as_bytes())) != 0
}

fn show() {
    if no_display() {
        return;
    }
    let base = tmp_dir("canvas-preview-XXXXXX");
    let mut doc = CanvasDoc::new();
    doc.add_text(100, 50, 200, "Hello");
    doc.add_shape(300, 200, 80, 60, CANVAS_SHAPE_RECT);
    let t = doc.add_table(10, 400, 2, 2);
    t.set_cell(0, 0, "cell");
    let a = note(&base, "a", doc);
    let mut doc = CanvasDoc::new();
    doc.add_shape(0, 0, 40, 40, CANVAS_SHAPE_ELLIPSE);
    let b = note(&base, "b", doc);
    let empty = note(&base, "empty", CanvasDoc::new());
    let broken = base.join("broken");
    std::fs::create_dir_all(&broken).unwrap();
    set_contents(broken.join("page.xml"), "<canvas><text");
    let missing = base.join("missing");

    let app = app_new();
    let stack = &Stack::new();
    stack.add_named(&Label::new(Some("other")), Some("other"));
    let win = window(stack);
    // No stack, no folder, no app: nothing
    assert!(!show_note(app, Some(&a)));
    app.preview_stack.set(Some(stack.upcast_ref()));
    assert!(!show_note(app, None));
    // An empty, broken or missing note: no page
    assert!(!show_note(app, Some(&empty)));
    assert!(!show_note(app, Some(&missing)));
    assert!(!show_note(app, Some(&broken)));
    assert_eq!(n_children(stack), 1);

    // A note: its page, shown
    assert!(show_note(app, Some(&a)));
    page_test_run(100);
    let (page, surface, (w, h)) = shown_page(stack);
    assert!(has_class(&page, "canvas-page"));
    assert_eq!(n_children(stack), 2);
    // Read-only: no text edited, nothing targeted or focused
    assert!(has_class(&surface, "canvas-surface"));
    assert!(!surface.can_target());
    assert!(!surface.can_focus());
    assert!(surface.hexpands());
    assert!(surface.vexpands());
    assert!(w >= 380 + 400);
    assert!(h >= 400 + 400);
    let views: Vec<TextView> = all_of(&surface);
    assert!(!views.is_empty());
    assert!(views.iter().all(|v| !v.is_editable() && !v.is_cursor_visible()));
    let cells: Vec<Text> = all_of(&surface);
    assert!(cells.len() >= 4);
    assert!(cells.iter().all(|c| !c.is_editable()));
    assert_eq!(n_children(&surface), 3);

    // Another note: in place of the first, the other page kept
    assert!(show_note(app, Some(&b)));
    page_test_run(100);
    assert_eq!(n_children(stack), 2);
    let (page2, _, size) = shown_page(stack);
    assert!(page2 != page);
    assert_eq!(size, (40 + 400, 40 + 400));
    assert!(stack.child_by_name("other").is_some());

    win.destroy();
    page_test_run(30);
    let _ = std::fs::remove_dir_all(&base);
}
