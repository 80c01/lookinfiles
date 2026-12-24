//! diff_gutter: the gutter set on the view (once), its width with line
//! numbers, the debugger's marks (live gutters only) and the folds; the
//! marks of a file against its HEAD version, following the edits of an
//! editor (after the debounce) and dropped by a preview's change, as are
//! its numbers; a companion that goes away; nothing for a view without a
//! gutter. Needs a display: skipped without one.

use crate::support::raw::{diff_gutter_attach, diff_gutter_set_file, diff_gutter_set_line_numbers,
    diff_gutter_get_line_numbers, diff_gutter_add_companion, diff_gutter_set_mark_funcs, diff_gutter_set_fold_funcs};
use crate::support::display::{self, no_display};
use crate::support::{cstr, tmp_dir, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextView, GtkWidget};
use lookin::widgets::diff_gutter::*;
use std::ffi::{c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "diff_gutter",
    display: true,
    cases: &[("attach", attach), ("numbers", numbers), ("columns", columns), ("marks", marks), ("no_gutter", no_gutter)],
    init: Some(init),
    ..Suite::BASE
};

// LineDiffMark (line_diff.rs)
const LINE_DIFF_ADDED: u8 = 1 << 0;
const LINE_DIFF_MODIFIED: u8 = 1 << 1;

fn init() {}

struct View {
    view: *mut GtkWidget,
    win: *mut GtkWidget,
}

fn set_text(view: *mut GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: a text view, a C string
    unsafe { g::gtk_text_buffer_set_text(g::gtk_text_view_get_buffer(view.cast()), t.as_ptr(), -1) };
}

fn view_with_gutter(text: &str, live: bool) -> View {
    // SAFETY: GTK initialized
    unsafe {
        let view = g::gtk_text_view_new();
        set_text(view, text);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 300, 200);
        diff_gutter_attach(view, live as c_int);
        let win = display::window(scroll);
        View { view, win }
    }
}

fn destroy(v: &View) {
    // SAFETY: the view's window
    unsafe { g::gtk_window_destroy(v.win.cast()) };
}

/// The gutter's drawing area (the text view wraps it in a GtkTextViewChild)
fn area_of(view: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a text view
    unsafe {
        let child = g::gtk_text_view_get_gutter(view.cast(), g::GTK_TEXT_WINDOW_LEFT);
        if child.is_null() { null_mut() } else { g::gtk_widget_get_first_child(child) }
    }
}

fn width_of(view: *mut GtkWidget) -> c_int {
    let mut w = 0;
    // SAFETY: the gutter's area
    unsafe { g::gtk_widget_get_size_request(area_of(view), &mut w, null_mut()) };
    w
}

/// The main loop run for ms milliseconds
fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn get_marks(view: *mut GtkWidget, n: &mut c_uint) -> Option<Vec<u8>> {
    // SAFETY: a live text view, borrowed for the call
    let w: gtk4::glib::translate::Borrowed<gtk4::Widget> = unsafe { gtk4::glib::translate::from_glib_borrow(view) };
    let m = lookin::widgets::diff_gutter::marks(&*w);
    *n = m.len() as c_uint;
    (!m.is_empty()).then_some(m)
}

/// Spin until the view has marks (2 s at most): their number
fn wait_marks(view: *mut GtkWidget) -> c_uint {
    let mut n = 0;
    let end = Instant::now() + Duration::from_secs(2);
    while get_marks(view, &mut n).is_none() && Instant::now() < end {
        spin(5);
    }
    n
}

fn can_target(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_can_target(w) != 0 }
}

fn line_numbers(view: *mut GtkWidget) -> bool {
    // SAFETY: a text view
    unsafe { diff_gutter_get_line_numbers(view) != 0 }
}

fn attach() {
    if no_display() {
        return;
    }
    let v = view_with_gutter("a\nb\n", true);
    let area = area_of(v.view);
    // SAFETY: the gutter's area
    assert!(unsafe { gobject::g_type_check_instance_is_a(area.cast(), g::gtk_drawing_area_get_type()) } != 0);
    assert_eq!(width_of(v.view), DIFF_GUTTER_WIDTH);
    assert!(can_target(area));
    // Once: a second attach keeps the first gutter
    // SAFETY: the text view
    unsafe { diff_gutter_attach(v.view, 0) };
    assert!(area_of(v.view) == area);
    assert!(can_target(area));
    let mut n = 9;
    assert!(get_marks(v.view, &mut n).is_none());
    assert_eq!(n, 0);
    destroy(&v);

    let p = view_with_gutter("a\n", false);
    assert!(!can_target(area_of(p.view)));
    destroy(&p);
}

fn set_numbers(view: *mut GtkWidget, first: c_int) {
    // SAFETY: a text view
    unsafe { diff_gutter_set_line_numbers(view, first) };
}

fn numbers() {
    if no_display() {
        return;
    }
    let v = view_with_gutter("1\n2\n3\n", true);
    assert!(!line_numbers(v.view));
    set_numbers(v.view, 0);
    assert!(line_numbers(v.view));
    let mut digit = 0;
    // SAFETY: the text view; the layout freed here
    unsafe {
        let layout = g::gtk_widget_create_pango_layout(v.view, c"0".as_ptr());
        gtk4::pango::ffi::pango_layout_get_pixel_size(layout, &mut digit, null_mut());
        gobject::g_object_unref(layout.cast());
    }
    // Two digits at least, padding of 8 on each side
    assert_eq!(width_of(v.view), 8 + 2 * digit + 8 + DIFF_GUTTER_WIDTH);
    // An editor's numbers follow the text: 100 lines, three digits
    set_text(v.view, &"x\n".repeat(120));
    assert_eq!(width_of(v.view), 8 + 3 * digit + 8 + DIFF_GUTTER_WIDTH);
    set_numbers(v.view, -5);
    assert!(!line_numbers(v.view));
    assert_eq!(width_of(v.view), DIFF_GUTTER_WIDTH);
    destroy(&v);

    // A preview's change hides them
    let p = view_with_gutter("1\n2\n", false);
    set_numbers(p.view, 1);
    assert!(line_numbers(p.view));
    set_text(p.view, "other");
    assert!(!line_numbers(p.view));
    destroy(&p);
}

unsafe extern "C" fn some_mark(_view: *mut GtkTextView, line: c_int, _data: *mut c_void) -> c_uint {
    if line == 0 { DIFF_GUTTER_MARK_BREAKPOINT } else { 0 }
}

unsafe extern "C" fn some_fold(_view: *mut GtkTextView, line: c_int, _data: *mut c_void) -> c_uint {
    if line == 0 { DIFF_GUTTER_FOLD_OPEN } else { DIFF_GUTTER_FOLD_NONE }
}

unsafe extern "C" fn on_click(_view: *mut GtkTextView, _line: c_int, _data: *mut c_void) {}

fn painted_of(w: *mut GtkWidget) -> usize {
    // SAFETY: a mapped widget
    let mut s = unsafe { display::render(w) };
    display::painted(&mut s)
}

fn columns() {
    if no_display() {
        return;
    }
    let live = view_with_gutter("a\nb\n", true);
    let preview = view_with_gutter("a\nb\n", false);
    // SAFETY (the calls of the case): the views of the case
    unsafe {
        // The debugger's column: live gutters only
        diff_gutter_set_mark_funcs(Some(some_mark), Some(on_click), null_mut());
        assert_eq!(width_of(live.view), 14 + DIFF_GUTTER_WIDTH);
        assert_eq!(width_of(preview.view), DIFF_GUTTER_WIDTH);
        assert!(painted_of(area_of(live.view)) > 0);
        diff_gutter_set_mark_funcs(None, None, null_mut());
        assert_eq!(width_of(live.view), DIFF_GUTTER_WIDTH);
        // The folds: per view
        diff_gutter_set_fold_funcs(preview.view, Some(some_fold), Some(on_click), null_mut());
        assert_eq!(width_of(preview.view), 14 + DIFF_GUTTER_WIDTH);
        assert_eq!(width_of(live.view), DIFF_GUTTER_WIDTH);
        diff_gutter_set_fold_funcs(preview.view, None, Some(on_click), null_mut());
        assert_eq!(width_of(preview.view), DIFF_GUTTER_WIDTH);
        // Nothing drawn without a column or a mark
        assert_eq!(painted_of(area_of(preview.view)), 0);
    }
    destroy(&live);
    destroy(&preview);
}

/// A repository in a new folder with file.txt committed as text
fn repo_with(text: &str) -> PathBuf {
    let dir = tmp_dir("test_diff_gutter-XXXXXX");
    let path = dir.join("file.txt");
    let repo = git2::Repository::init(&dir).unwrap();
    std::fs::write(&path, text).unwrap();
    let mut index = repo.index().unwrap();
    index.add_path(Path::new("file.txt")).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::now("Ada", "ada@example.org").unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "m", &tree, &[]).unwrap();
    path
}

fn remove_repo(path: &Path) {
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn set_file(view: *mut GtkWidget, path: Option<&Path>) {
    let p = path.map(|p| cstr(p.to_str().unwrap()));
    // SAFETY: a text view, NULL or a C string
    unsafe { diff_gutter_set_file(view, p.as_ref().map_or(null(), |p| p.as_ptr())) };
}

fn marks() {
    if no_display() {
        return;
    }
    let path = repo_with("one\ntwo\nthree\n");
    let v = view_with_gutter("one\nTWO\nthree\nfour\n", true);
    // SAFETY: GTK initialized; the companion referenced until unref below
    let companion = unsafe {
        let c = g::gtk_drawing_area_new();
        gobject::g_object_ref_sink(c.cast());
        diff_gutter_add_companion(v.view, c);
        c
    };
    set_file(v.view, Some(&path));
    let mut n = wait_marks(v.view);
    let marks = get_marks(v.view, &mut n).unwrap();
    assert!(n >= 4);
    assert_eq!(marks[0], 0);
    assert_ne!(marks[1] & LINE_DIFF_MODIFIED, 0);
    assert_eq!(marks[2], 0);
    assert_ne!(marks[3] & LINE_DIFF_ADDED, 0);
    // The companion goes: its pointer is dropped
    // SAFETY: the companion's last reference
    unsafe { gobject::g_object_unref(companion.cast()) };
    // An editor's edit: the marks follow after the debounce, not before
    set_text(v.view, "one\ntwo\nthree\n");
    spin(100);
    let marks = get_marks(v.view, &mut n);
    assert!(marks.is_some());
    assert_ne!(marks.unwrap()[1] & LINE_DIFF_MODIFIED, 0);
    spin(300);
    if let Some(marks) = get_marks(v.view, &mut n) {
        for m in &marks {
            assert_eq!(*m, 0);
        }
    }
    // NULL clears them
    set_text(v.view, "x\n");
    set_file(v.view, None);
    assert!(get_marks(v.view, &mut n).is_none());
    spin(400);
    assert!(get_marks(v.view, &mut n).is_none());
    destroy(&v);

    // A preview's change drops the file
    let p = view_with_gutter("ONE\n", false);
    set_file(p.view, Some(&path));
    assert!(wait_marks(p.view) > 0);
    set_text(p.view, "one\ntwo\nthree\n");
    assert!(get_marks(p.view, &mut n).is_none());
    spin(400);
    assert!(get_marks(p.view, &mut n).is_none());
    destroy(&p);
    spin(50);
    remove_repo(&path);
}

fn no_gutter() {
    if no_display() {
        return;
    }
    // SAFETY (the calls of the case): a text view of the case, freed here
    unsafe {
        let view: *mut GtkWidget = gobject::g_object_ref_sink(g::gtk_text_view_new().cast()).cast();
        diff_gutter_set_file(view, c"/nowhere".as_ptr());
        diff_gutter_set_line_numbers(view, 1);
        diff_gutter_add_companion(view, view);
        diff_gutter_set_fold_funcs(view, Some(some_fold), Some(on_click), null_mut());
        let mut n = 3;
        assert!(get_marks(view, &mut n).is_none());
        assert_eq!(n, 0);
        assert!(!line_numbers(view));
        assert!(g::gtk_text_view_get_gutter(view.cast(), g::GTK_TEXT_WINDOW_LEFT).is_null());
        refresh_all();
        queue_draw_all();
        gobject::g_object_unref(view.cast());
    }
}
