//! diff_gutter: the gutter set on the view (once), its width with line
//! numbers, the debugger's marks (live gutters only) and the folds; the
//! marks of a file against its HEAD version, following the edits of an
//! editor (after the debounce) and dropped by a preview's change, as are
//! its numbers; a companion that goes away; nothing for a view without a
//! gutter. Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{first, is, render, window};
use crate::support::{tmp_dir, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::widgets::diff_gutter::FoldFunc;
use lookin::widgets::diff_gutter::GutterFold;
use lookin::widgets::diff_gutter::*;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "diff_gutter",
    display: true,
    cases: &[
        ("attached", attached),
        ("numbers", numbers),
        ("columns", columns),
        ("marks", marks),
        ("no_gutter", no_gutter),
    ],
    init: Some(init),
    ..Suite::BASE
};

// LineDiffMark (line_diff.rs)
const LINE_DIFF_ADDED: u8 = 1 << 0;
const LINE_DIFF_MODIFIED: u8 = 1 << 1;

fn init() {}

struct View {
    view: gtk4::TextView,
    win: gtk4::Window,
}

fn set_text(view: &gtk4::TextView, text: &str) {
    view.buffer().set_text(text);
}

fn view_with_gutter(text: &str, live: bool) -> View {
    let view = gtk4::TextView::new();
    set_text(&view, text);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_size_request(300, 200);
    attach(&view, live);
    let win = window(&scroll);
    View { view, win }
}

fn destroy(v: &View) {
    v.win.destroy();
}

/// The gutter's drawing area (the text view wraps it in a GtkTextViewChild)
fn area_of(view: &gtk4::TextView) -> Option<Widget> {
    view.gutter(gtk4::TextWindowType::Left).map(first)
}

fn width_of(view: &gtk4::TextView) -> c_int {
    area_of(view).unwrap().size_request().0
}

fn get_marks(view: &gtk4::TextView) -> Option<Vec<u8>> {
    Some(lookin::widgets::diff_gutter::marks(view)).filter(|m| !m.is_empty())
}

/// Spin until the view has marks (2 s at most): their number
fn wait_marks(view: &gtk4::TextView) -> usize {
    wait_for(Duration::from_secs(2), || get_marks(view).is_some());
    get_marks(view).map_or(0, |m| m.len())
}

fn attached() {
    if no_display() {
        return;
    }
    let v = view_with_gutter("a\nb\n", true);
    let area = &area_of(&v.view).unwrap();
    assert!(is::<gtk4::DrawingArea>(area));
    assert_eq!(width_of(&v.view), DIFF_GUTTER_WIDTH);
    assert!(area.can_target());
    // Once: a second attach keeps the first gutter
    attach(&v.view, false);
    assert!(area_of(&v.view).as_ref() == Some(area));
    assert!(area.can_target());
    assert!(get_marks(&v.view).is_none());
    destroy(&v);

    let p = view_with_gutter("a\n", false);
    assert!(!area_of(&p.view).unwrap().can_target());
    destroy(&p);
}

fn numbers() {
    if no_display() {
        return;
    }
    let v = view_with_gutter("1\n2\n3\n", true);
    assert!(!line_numbers(&v.view));
    set_line_numbers(&v.view, 0);
    assert!(line_numbers(&v.view));
    let layout = v.view.create_pango_layout(Some("0"));
    let digit = layout.pixel_size().0;
    // Two digits at least, padding of 8 on each side
    assert_eq!(width_of(&v.view), 8 + 2 * digit + 8 + DIFF_GUTTER_WIDTH);
    // An editor's numbers follow the text: 100 lines, three digits
    set_text(&v.view, &"x\n".repeat(120));
    assert_eq!(width_of(&v.view), 8 + 3 * digit + 8 + DIFF_GUTTER_WIDTH);
    set_line_numbers(&v.view, -5);
    assert!(!line_numbers(&v.view));
    assert_eq!(width_of(&v.view), DIFF_GUTTER_WIDTH);
    destroy(&v);

    // A preview's change hides them
    let p = view_with_gutter("1\n2\n", false);
    set_line_numbers(&p.view, 1);
    assert!(line_numbers(&p.view));
    set_text(&p.view, "other");
    assert!(!line_numbers(&p.view));
    destroy(&p);
}

fn some_mark() -> Option<LineFunc> {
    Some(Rc::new(|_, line| if line == 0 { DIFF_GUTTER_MARK_BREAKPOINT } else { 0 }))
}

fn some_fold() -> Option<FoldFunc> {
    Some(Rc::new(|_, line| if line == 0 { GutterFold::Open } else { GutterFold::None }))
}

fn on_click() -> Option<ClickFunc> {
    Some(Rc::new(|_, _| ()))
}

fn painted_of(w: &Widget) -> usize {
    let mut s = render(w);
    crate::support::display::painted(&mut s)
}

fn columns() {
    if no_display() {
        return;
    }
    let live = view_with_gutter("a\nb\n", true);
    let preview = view_with_gutter("a\nb\n", false);
    // The debugger's column: live gutters only
    set_mark_funcs(some_mark(), on_click());
    assert_eq!(width_of(&live.view), 14 + DIFF_GUTTER_WIDTH);
    assert_eq!(width_of(&preview.view), DIFF_GUTTER_WIDTH);
    assert!(painted_of(&area_of(&live.view).unwrap()) > 0);
    set_mark_funcs(None, None);
    assert_eq!(width_of(&live.view), DIFF_GUTTER_WIDTH);
    // The folds: per view
    set_fold_funcs(&preview.view, some_fold(), on_click());
    assert_eq!(width_of(&preview.view), 14 + DIFF_GUTTER_WIDTH);
    assert_eq!(width_of(&live.view), DIFF_GUTTER_WIDTH);
    set_fold_funcs(&preview.view, None, on_click());
    assert_eq!(width_of(&preview.view), DIFF_GUTTER_WIDTH);
    // Nothing drawn without a column or a mark
    assert_eq!(painted_of(&area_of(&preview.view).unwrap()), 0);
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

fn set_path(view: &gtk4::TextView, path: Option<&Path>) {
    set_file(view, path.map(|p| p.to_str().unwrap().as_bytes()));
}

fn marks() {
    if no_display() {
        return;
    }
    let path = repo_with("one\ntwo\nthree\n");
    let v = view_with_gutter("one\nTWO\nthree\nfour\n", true);
    let companion = gtk4::DrawingArea::new();
    add_companion(&v.view, Some(companion.upcast_ref()));
    set_path(&v.view, Some(&path));
    let n = wait_marks(&v.view);
    let marks = get_marks(&v.view).unwrap();
    assert!(n >= 4);
    assert_eq!(marks[0], 0);
    assert_ne!(marks[1] & LINE_DIFF_MODIFIED, 0);
    assert_eq!(marks[2], 0);
    assert_ne!(marks[3] & LINE_DIFF_ADDED, 0);
    // The companion goes: its pointer is dropped
    drop(companion);
    // An editor's edit: the marks follow after the debounce, not before
    set_text(&v.view, "one\ntwo\nthree\n");
    spin(100);
    let marks = get_marks(&v.view);
    assert!(marks.is_some());
    assert_ne!(marks.unwrap()[1] & LINE_DIFF_MODIFIED, 0);
    spin(300);
    if let Some(marks) = get_marks(&v.view) {
        for m in &marks {
            assert_eq!(*m, 0);
        }
    }
    // NULL clears them
    set_text(&v.view, "x\n");
    set_path(&v.view, None);
    assert!(get_marks(&v.view).is_none());
    spin(400);
    assert!(get_marks(&v.view).is_none());
    destroy(&v);

    // A preview's change drops the file
    let p = view_with_gutter("ONE\n", false);
    set_path(&p.view, Some(&path));
    assert!(wait_marks(&p.view) > 0);
    set_text(&p.view, "one\ntwo\nthree\n");
    assert!(get_marks(&p.view).is_none());
    spin(400);
    assert!(get_marks(&p.view).is_none());
    destroy(&p);
    spin(50);
    remove_repo(&path);
}

fn no_gutter() {
    if no_display() {
        return;
    }
    let view = &gtk4::TextView::new();
    set_file(view, Some(b"/nowhere"));
    set_line_numbers(view, 1);
    add_companion(view, Some(view.upcast_ref()));
    set_fold_funcs(view, some_fold(), on_click());
    assert!(get_marks(view).is_none());
    assert!(!line_numbers(view));
    assert!(area_of(view).is_none());
    refresh_all();
    queue_draw_all();
}
