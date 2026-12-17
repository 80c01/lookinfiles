//! canvas_preview: a note shown read-only in the preview stack as its
//! "canvas" page (texts not editable, nothing targeted or focused, the page
//! sized to its blocks with a margin), shown again in place of the old
//! page; no page for an empty, broken or missing note or without a stack.

use crate::support::app::app_new;
use crate::support::canvas_page_test::page_test_run;
use crate::support::display::{no_display, window};
use crate::support::widget_tree::{children, has_class, is_type};
use crate::support::{cstr, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_page_private::{CANVAS_SHAPE_ELLIPSE, CANVAS_SHAPE_RECT};
use lookin::canvas::canvas_preview::canvas_preview_show;
use lookin::core::app_types::AppData;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite { name: "canvas_preview", display: true, cases: &[("show", show)], init: Some(init), ..Suite::BASE };

fn init() {
    setenv("LANGUAGE", "C");
}

fn note(base: &Path, name: &str, doc: *mut CanvasDoc) -> PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let d = cstr(dir.to_str().unwrap());
    // SAFETY: a document handed over, a C string
    unsafe {
        assert!(canvas_doc_save(doc, d.as_ptr(), null_mut()) != 0);
        canvas_doc_free(doc);
    }
    dir
}

fn collect(w: *mut GtkWidget, t: glib::ffi::GType, out: &mut Vec<*mut GtkWidget>) {
    if is_type(w, t) {
        out.push(w);
    }
    for c in children(w) {
        collect(c, t, out);
    }
}

fn n_children(w: *mut GtkWidget) -> usize {
    children(w).len()
}

fn show_note(app: *mut AppData, dir: Option<&Path>) -> bool {
    let d = dir.map(|d| cstr(d.to_str().unwrap()));
    // SAFETY: NULL or a live AppData, NULL or a C string
    unsafe { canvas_preview_show(app, d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr())) != 0 }
}

fn size_request(w: *mut GtkWidget) -> (i32, i32) {
    let (mut wd, mut h) = (0, 0);
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_size_request(w, &mut wd, &mut h) };
    (wd, h)
}

fn show() {
    if no_display() {
        return;
    }
    let base = tmp_dir("canvas-preview-XXXXXX");
    // SAFETY: GTK started; the objects live until the end of the case
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_text(doc, 100, 50, 200, c"Hello".as_ptr());
        canvas_doc_add_shape(doc, 300, 200, 80, 60, CANVAS_SHAPE_RECT);
        let t = canvas_doc_add_table(doc, 10, 400, 2, 2);
        canvas_table_set_cell(t, 0, 0, c"cell".as_ptr());
        let a = note(&base, "a", doc);
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 0, 0, 40, 40, CANVAS_SHAPE_ELLIPSE);
        let b = note(&base, "b", doc);
        let empty = note(&base, "empty", canvas_doc_new());
        let broken = base.join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        set_contents(broken.join("page.xml"), "<canvas><text");
        let missing = base.join("missing");

        let app = app_new();
        let stack = g::gtk_stack_new();
        g::gtk_stack_add_named(stack.cast(), g::gtk_label_new(c"other".as_ptr()), c"other".as_ptr());
        let win = window(stack);
        // No stack, no folder, no app: nothing
        assert!(!show_note(app, Some(&a)));
        (*app).preview_stack = stack;
        assert!(!show_note(null_mut(), Some(&a)));
        assert!(!show_note(app, None));
        // An empty, broken or missing note: no page
        assert!(!show_note(app, Some(&empty)));
        assert!(!show_note(app, Some(&missing)));
        assert!(!show_note(app, Some(&broken)));
        assert_eq!(n_children(stack), 1);

        // A note: its page, shown
        assert!(show_note(app, Some(&a)));
        page_test_run(100);
        let page = g::gtk_stack_get_child_by_name(stack.cast(), c"canvas".as_ptr());
        assert!(!page.is_null());
        assert_eq!(g::gtk_stack_get_visible_child(stack.cast()), page);
        assert!(has_class(page, "canvas-page"));
        assert_eq!(n_children(stack), 2);
        // Read-only: no text edited, nothing targeted or focused
        let mut fixed = Vec::new();
        collect(page, g::gtk_fixed_get_type(), &mut fixed);
        assert_eq!(fixed.len(), 1);
        let surface = fixed[0];
        assert!(has_class(surface, "canvas-surface"));
        assert_eq!(g::gtk_widget_get_can_target(surface), 0);
        assert_eq!(g::gtk_widget_get_can_focus(surface), 0);
        assert_ne!(g::gtk_widget_get_hexpand(surface), 0);
        assert_ne!(g::gtk_widget_get_vexpand(surface), 0);
        let (w, h) = size_request(surface);
        assert!(w >= 380 + 400);
        assert!(h >= 400 + 400);
        let mut views = Vec::new();
        collect(surface, g::gtk_text_view_get_type(), &mut views);
        assert!(!views.is_empty());
        for v in &views {
            assert_eq!(g::gtk_text_view_get_editable(v.cast()), 0);
            assert_eq!(g::gtk_text_view_get_cursor_visible(v.cast()), 0);
        }
        let mut cells = Vec::new();
        collect(surface, g::gtk_text_get_type(), &mut cells);
        assert!(cells.len() >= 4);
        for c in &cells {
            assert_eq!(g::gtk_editable_get_editable(c.cast()), 0);
        }
        assert_eq!(n_children(surface), 3);

        // Another note: in place of the first, the other page kept
        assert!(show_note(app, Some(&b)));
        page_test_run(100);
        assert_eq!(n_children(stack), 2);
        let page2 = g::gtk_stack_get_child_by_name(stack.cast(), c"canvas".as_ptr());
        assert_ne!(page2, page);
        assert_eq!(g::gtk_stack_get_visible_child(stack.cast()), page2);
        let mut fixed = Vec::new();
        collect(page2, g::gtk_fixed_get_type(), &mut fixed);
        let surface = fixed[0];
        let (w, h) = size_request(surface);
        assert_eq!(w, 40 + 400);
        assert_eq!(h, 40 + 400);
        assert!(!g::gtk_stack_get_child_by_name(stack.cast(), c"other".as_ptr()).is_null());

        g::gtk_window_destroy(win.cast());
        page_test_run(30);
        glib::ffi::g_free(app.cast());
    }
    let _ = std::fs::remove_dir_all(&base);
}
