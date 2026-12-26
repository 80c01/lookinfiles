//! Unit tests of deep_search_list (rust/lookin/src/search/deep_search_list.rs):
//! the results of the Deep Search tab in a sorted column view: the name and
//! the folder below the one searched, the content columns only with a
//! content; a range of sizes and days shows only the files in it; sorting
//! by a column; Enter shows a result in the explorer, Ctrl+Enter opens it,
//! Space and preview_selected() preview it (asked), a selection previews it
//! (not asked); the right-click menu; a reset empties the list.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::gui::{all_of, capture_key, to, window};
use crate::support::{local_noon, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::search::deep_search::DeepHit;
use lookin::search::deep_search_charts::DeepSearchRange;
use lookin::search::deep_search_list::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_list",
    display: true,
    cases: &[("rows", rows), ("range", range), ("sort_and_keys", sort_and_keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type Calls = Rc<RefCell<String>>;

struct World {
    win: gtk4::Window,
    list: DeepSearchList,
    calls: Calls,
}

fn world_new() -> World {
    let calls: Calls = Rc::default();
    let (c1, c2, c3) = (calls.clone(), calls.clone(), calls.clone());
    let h = Handlers {
        reveal: Box::new(move |path| {
            c1.borrow_mut().push_str(&format!("[reveal {}]", std::str::from_utf8(path).unwrap()))
        }),
        open: Box::new(move |path, line, column| {
            c2.borrow_mut().push_str(&format!("[open {} {line} {column}]", std::str::from_utf8(path).unwrap()))
        }),
        preview: Box::new(move |path, line, asked| {
            c3.borrow_mut().push_str(&format!(
                "[preview {} {line} {}]",
                std::str::from_utf8(path).unwrap(),
                asked as i32
            ))
        }),
    };
    let app = app_new();
    let list = DeepSearchList::new(app, h);
    let win = window(list.widget());
    win.set_default_size(1000, 500);
    app.frame.window.set(Some(win.upcast_ref()));
    World { win, list, calls }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(30);
}

fn hit(path: &str, size: u64, mtime: i64, matches: u32, text: Option<&str>, line: i32) -> DeepHit {
    DeepHit {
        path: Vec::from(path),
        size,
        mtime,
        matches,
        text: text.map(Vec::from),
        line,
        column: 4,
        length: 2,
        ..DeepHit::default()
    }
}

fn fill(w: &World, content: bool) {
    {
        w.list.reset(Some(b"/r"), content);
        let mut hits = vec![
            hit("/r/b.txt", 5000, local_noon(2024, 3, 2), 3, Some("  int beta"), 7),
            hit("/r/sub/a.c", 10, local_noon(2024, 3, 1), 1, Some("alpha"), 0),
            hit("/r/sub/deep/c.md", 200000, local_noon(2023, 1, 1), 0, None, -1),
        ];
        let mut dir = hit("/r/sub", 0, local_noon(2024, 3, 1), 0, None, -1);
        dir.is_dir = true;
        hits.push(dir);
        w.list.add(hits); // taken
    }
    spin(50);
}

/// The texts of the view's labels, in order, between "|"
fn texts(w: &World) -> String {
    let labels = all_of::<gtk4::Label>(view(w));
    labels.iter().filter(|l| l.is_mapped()).map(|l| format!("{}|", l.text())).collect()
}

fn view(w: &World) -> gtk4::ColumnView {
    to(w.list.view())
}

fn selection(w: &World) -> gtk4::SingleSelection {
    view(w).model().and_downcast().unwrap()
}

fn select(w: &World, i: u32) {
    selection(w).set_selected(i);
}

fn key(w: &World, keyval: i32, mods: u32) -> bool {
    capture_key(view(w), keyval, mods)
}

fn shown(w: &World) -> u32 {
    w.list.shown()
}

fn column(w: &World, i: u32) -> gtk4::ColumnViewColumn {
    view(w).columns().item(i).and_downcast().unwrap()
}

fn column_visible(w: &World, i: u32) -> bool {
    column(w, i).is_visible()
}

fn rows() {
    if no_display() {
        return;
    }
    let w = world_new();
    assert_eq!(w.list.count(), 0);
    fill(&w, false);
    assert_eq!(w.list.count(), 4);
    assert_eq!(shown(&w), 4);
    // Name and folder below the root; no content columns
    assert_eq!(view(&w).columns().n_items(), 6);
    for i in 0..6 {
        assert_eq!(column_visible(&w, i), i < 4);
    }
    let t = texts(&w);
    assert!(t.contains("a.c|sub|"));
    assert!(t.contains("c.md|sub/deep|"));
    assert!(t.contains("b.txt|.|"));
    // With a content: its columns, the first matching line
    fill(&w, true);
    for i in 0..6 {
        assert!(column_visible(&w, i));
    }
    let t = texts(&w);
    assert!(t.contains("int beta|"));
    // Reset: empty
    w.list.reset(Some(b"/r"), false);
    assert_eq!(w.list.count(), 0);
    assert_eq!(selection(&w).n_items(), 0);
    world_free(w);
}

fn range() {
    if no_display() {
        return;
    }
    let w = world_new();
    fill(&w, false);
    w.list.set_range(Some(&DeepSearchRange { min_size: 1000, max_size: 300000, first_day: 0, last_day: 0 }));
    spin(20);
    assert_eq!(shown(&w), 2);
    assert_eq!(w.list.count(), 4);
    let days = DeepSearchRange { min_size: -1, max_size: -1, first_day: 20240301, last_day: 20240301 };
    w.list.set_range(Some(&days));
    spin(20);
    assert_eq!(shown(&w), 1); // a.c, not the folder
    w.list.set_range(Some(&DeepSearchRange { min_size: -1, max_size: 5000, first_day: 0, last_day: 20240301 }));
    spin(20);
    assert_eq!(shown(&w), 1); // a.c: 10 bytes on 2024-03-01; c.md too big
    w.list.set_range(None);
    spin(20);
    assert_eq!(shown(&w), 4);
    // A reset drops the range
    w.list.set_range(Some(&days));
    fill(&w, false);
    assert_eq!(shown(&w), 4);
    world_free(w);
}

/// What preview_selected() reports
fn selected_path(w: &World) -> String {
    w.calls.borrow_mut().clear();
    w.list.preview_selected();
    w.calls.borrow().clone()
}

/// The first row's preview once a new sort has landed (later under load,
/// make check): select it again until it is the expected one, up to 5 s
fn first_after_sort(w: &World, want: &str) -> String {
    let end = Instant::now() + Duration::from_secs(5);
    let mut got = selected_path(w);
    while got != want && Instant::now() < end {
        select(w, 1);
        spin(20);
        select(w, 0);
        spin(20);
        got = selected_path(w);
    }
    got
}

fn sort_by(w: &World, i: u32, order: gtk4::SortType) {
    view(w).sort_by_column(Some(&column(w, i)), order);
}

fn sort_and_keys() {
    if no_display() {
        return;
    }
    let w = world_new();
    fill(&w, true);
    // By size, descending: c.md first
    sort_by(&w, 2, gtk4::SortType::Descending);
    spin(20);
    select(&w, 0);
    spin(20);
    assert_eq!(first_after_sort(&w, "[preview /r/sub/deep/c.md -1 1]"), "[preview /r/sub/deep/c.md -1 1]");
    // By name: a.c first
    sort_by(&w, 0, gtk4::SortType::Ascending);
    spin(20);
    select(&w, 1);
    spin(20);
    select(&w, 0);
    spin(20);
    assert_eq!(first_after_sort(&w, "[preview /r/sub/a.c 0 1]"), "[preview /r/sub/a.c 0 1]");
    // A selection previews (not asked)
    w.calls.borrow_mut().clear();
    select(&w, 1);
    spin(20);
    assert_eq!(*w.calls.borrow(), "[preview /r/b.txt 7 0]");
    // Keys
    w.calls.borrow_mut().clear();
    assert!(key(&w, gdk::GDK_KEY_space, 0));
    assert!(key(&w, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert!(!key(&w, gdk::GDK_KEY_Return, 0)); // the activation
    assert!(!key(&w, gdk::GDK_KEY_space, gdk::GDK_SHIFT_MASK));
    assert_eq!(*w.calls.borrow(), "[preview /r/b.txt 7 1][open /r/b.txt 7 4]");
    w.calls.borrow_mut().clear();
    view(&w).emit_by_name::<()>("activate", &[&1u32]);
    assert_eq!(*w.calls.borrow(), "[reveal /r/b.txt]");
    // By name, a folder last ("sub"): Ctrl+Enter shows it; c.md, no
    // matching line: opened at the start
    select(&w, 3);
    spin(20);
    w.calls.borrow_mut().clear();
    assert!(key(&w, gdk::GDK_KEY_KP_Enter, gdk::GDK_CONTROL_MASK));
    assert_eq!(*w.calls.borrow(), "[reveal /r/sub]");
    select(&w, 2);
    spin(20);
    w.calls.borrow_mut().clear();
    assert!(key(&w, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert_eq!(*w.calls.borrow(), "[open /r/sub/deep/c.md 0 0]");
    world_free(w);
}
