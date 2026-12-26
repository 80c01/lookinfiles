//! Unit tests of quick_open (rust/lookin/src/search/quick_open.rs), with the
//! real recent places (nav_history, the configuration in a temporary
//! folder): Ctrl+P lists the files of the project (a temporary folder) in a
//! worker, the note counts them; typing filters them by fuzzy matching, best
//! first, the letters matched in bold; nothing typed: the recent files of
//! the project first; Up / Down / Ctrl+N / Ctrl+P / Page Down move the
//! selection, Escape closes; a file gone: a notice. Alt+R lists the recent
//! folders (not the one shown) then the recent files.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, notice, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{capture_key, children, find, label_text, next, nth, window};
use crate::support::{cstr, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::App;
use lookin::explorer::nav_history::{nav_history_file_opened, nav_history_folder_changed};
use lookin::search::quick_open::{quick_open_show, quick_open_show_recent};
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "quick_open",
    display: true,
    cases: &[("list", list), ("gone", gone), ("recent", recent)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static HOME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

/// Before any GLib call caches the user directories
fn init() {
    setenv("LANGUAGE", "C");
    let home = tmp_dir("qopen-home-XXXXXX");
    for v in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"] {
        setenv(v, home.to_str().unwrap());
    }
    HOME.set(home);
}

fn fini() {
    let _ = std::fs::remove_dir_all(HOME.with_borrow(PathBuf::clone));
}

struct World {
    app: App,
    win: gtk4::Window,
    dir: String,
}

const FILES: [&str; 5] = ["main.c", "README.md", "src/util.c", "src/deep/main_loop.h", "docs/guide.md"];

fn world_new() -> World {
    let dir = tmp_dir("qopen-XXXXXX").to_str().unwrap().to_owned();
    for f in FILES {
        let path = PathBuf::from(&dir).join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x").unwrap();
    }
    let app = app_new();
    let bx = viewer_box(app);
    label_page(&notebook(app), "preview", "Preview");
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    win.set_default_size(1000, 700);
    app.window.set(Some(&win));
    app.base_dir.set(Some(dir.as_bytes()));
    World { app, win, dir }
}

fn world_free(w: World) {
    dismiss_top(&w.win);
    spin(50);
    w.win.destroy();
    spin(50);
    let _ = std::fs::remove_dir_all(&w.dir);
    app_events_free(w.app);
    w.app.base_dir.clear();
}

fn dialog_of(w: &World) -> Option<AppDialog> {
    find(&w.win)
}

fn dialog(w: &World) -> AppDialog {
    dialog_of(w).expect("a dialog")
}

fn selection_of(w: &World) -> gtk4::SingleSelection {
    nth::<gtk4::ListView>(dialog(w), 0).model().and_downcast().unwrap()
}

/// Row i of the list (its relative path), or None
fn row(w: &World, i: c_uint) -> Option<String> {
    selection_of(w).item(i).and_downcast::<gtk4::StringObject>().map(|o| o.string().into())
}

fn rows(w: &World) -> c_uint {
    selection_of(w).n_items()
}

fn selected(w: &World) -> c_uint {
    selection_of(w).selected()
}

/// The note under the list: the last label of the dialog's content
fn note(w: &World) -> String {
    label_text(next(nth::<gtk4::ScrolledWindow>(dialog(w), 0)))
}

/// Row i once the search shows want, or what it shows after 3 s (the search
/// runs after a delay, later under load)
fn wait_row(w: &World, i: c_uint, want: &str) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(3);
    while row(w, i).as_deref() != Some(want) && Instant::now() < end {
        spin(10);
    }
    row(w, i)
}

/// Typed, until the list is filtered: the entry's search-changed comes after
/// its delay (later under load), the list's own handler first; 5 s at most.
/// (Replacing a text empties the entry first, which is searched at once.)
fn type_text(w: &World, text: &str) {
    let entry = nth::<gtk4::SearchEntry>(dialog(w), 0);
    let searched = Rc::new(Cell::new(false));
    let (seen, want) = (searched.clone(), text.to_owned());
    let id = entry.connect_search_changed(move |e| {
        if e.text() == want {
            seen.set(true)
        }
    });
    entry.set_text(text);
    let end = Instant::now() + Duration::from_secs(5);
    while !searched.get() && Instant::now() < end {
        spin(10);
    }
    entry.disconnect(id);
    assert!(searched.get());
}

fn key(w: &World, keyval: c_int, mods: c_uint) -> bool {
    capture_key(nth::<gtk4::SearchEntry>(dialog(w), 0), keyval, mods)
}

fn wait_listed(w: &World) {
    let end = Instant::now() + Duration::from_secs(5);
    while note(w).contains("Listing") && Instant::now() < end {
        spin(10);
    }
}

/// A row's label whose markup passes check
fn any_label(list: &gtk4::ListView, mapped_only: bool, check: impl Fn(&str) -> bool) -> bool {
    let labels = children(list).into_iter().filter_map(find::<gtk4::Label>);
    labels.filter(|l| !mapped_only || l.is_mapped()).any(|l| check(&l.label()))
}

fn show(app: App) {
    quick_open_show(app);
}

fn list() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(w.app);
    let d = dialog_of(&w);
    show(w.app); // a dialog open: nothing more
    assert!(dialog_of(&w) == d);
    wait_listed(&w);
    assert_eq!(rows(&w), FILES.len() as c_uint);
    assert_eq!(note(&w), "5 of 5 files · Enter shows it, Ctrl+Enter edits it");
    // Relative paths
    for i in 0..rows(&w) {
        assert!(!row(&w, i).unwrap().starts_with('/'));
    }
    // Typed: the fuzzy matches, best first
    type_text(&w, "main");
    assert_eq!(rows(&w), 2);
    assert_eq!(wait_row(&w, 0, "main.c").as_deref(), Some("main.c"));
    assert_eq!(wait_row(&w, 1, "src/deep/main_loop.h").as_deref(), Some("src/deep/main_loop.h"));
    assert_eq!(note(&w), "2 of 5 files · Enter shows it, Ctrl+Enter edits it");
    assert_eq!(selected(&w), 0);
    // The letters matched in bold, the folder after the name
    let list = &nth::<gtk4::ListView>(dialog(&w), 0);
    spin(50);
    assert!(any_label(list, false, |l| l.contains("<b>m</b>")));
    // Letters matched in the folder: bold there too
    type_text(&w, "deep");
    assert_eq!(wait_row(&w, 0, "src/deep/main_loop.h").as_deref(), Some("src/deep/main_loop.h"));
    spin(50);
    assert!(any_label(list, true, |l| l.contains("main_loop.h  <span") && l.contains("<b>d</b>")));
    type_text(&w, "zzzz");
    assert_eq!(rows(&w), 0);
    assert_eq!(note(&w), "0 of 5 files · Enter shows it, Ctrl+Enter edits it");
    // Keys
    type_text(&w, "");
    assert!(key(&w, gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(&w), 1);
    assert!(key(&w, gdk::GDK_KEY_n, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&w), 2);
    assert!(key(&w, gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(&w), 1);
    assert!(key(&w, gdk::GDK_KEY_Page_Down, 0));
    assert_eq!(selected(&w), 4);
    assert!(key(&w, gdk::GDK_KEY_Up, 0));
    assert_eq!(selected(&w), 3);
    assert!(key(&w, gdk::GDK_KEY_Page_Up, 0));
    assert_eq!(selected(&w), 0);
    assert!(!key(&w, gdk::GDK_KEY_a, 0));
    assert!(key(&w, gdk::GDK_KEY_Escape, 0));
    spin(50);
    assert!(dialog_of(&w).is_none());
    world_free(w);
}

fn gone() {
    if no_display() {
        return;
    }
    let w = world_new();
    show(w.app);
    wait_listed(&w);
    type_text(&w, "guide");
    assert_eq!(wait_row(&w, 0, "docs/guide.md").as_deref(), Some("docs/guide.md"));
    let path = format!("{}/docs/guide.md", w.dir);
    std::fs::remove_file(&path).unwrap();
    assert!(key(&w, gdk::GDK_KEY_Return, 0));
    spin(50);
    assert!(dialog_of(&w).is_none());
    assert_eq!(notice(w.app), Some(format!("“{path}” no longer exists")));
    world_free(w);
}

fn recent() {
    if no_display() {
        return;
    }
    let w = world_new();
    let guide = format!("{}/docs/guide.md", w.dir);
    let util = format!("{}/src/util.c", w.dir);
    let (gc, uc) = (cstr(&guide), cstr(&util));
    nav_history_file_opened(w.app, Some(gc.to_bytes()));
    nav_history_file_opened(w.app, Some(uc.to_bytes())); // the most recent
                                                         // Nothing typed: the recent files of the project first, most recent first
    show(w.app);
    wait_listed(&w);
    assert_eq!(wait_row(&w, 0, "src/util.c").as_deref(), Some("src/util.c"));
    assert_eq!(wait_row(&w, 1, "docs/guide.md").as_deref(), Some("docs/guide.md"));
    dismiss_top(&w.win);
    spin(50);
    // Alt+R: the recent places, folders first but the one shown
    let other = format!("{}/src", w.dir);
    let (dc, oc) = (cstr(&w.dir), cstr(&other));
    nav_history_folder_changed(w.app, None, Some(dc.to_bytes()), None);
    nav_history_folder_changed(w.app, None, Some(oc.to_bytes()), None);
    quick_open_show_recent(w.app);
    assert!(dialog_of(&w).is_some());
    assert_eq!(wait_row(&w, 0, &other), Some(other.clone()));
    assert_eq!(wait_row(&w, 1, &util), Some(util.clone()));
    assert_eq!(wait_row(&w, 2, &guide), Some(guide.clone()));
    assert_eq!(note(&w), "3 of 3 recent places · Enter opens a folder or shows a file, Ctrl+Enter edits a file");
    type_text(&w, "guide");
    assert_eq!(rows(&w), 1);
    assert_eq!(wait_row(&w, 0, &guide), Some(guide.clone()));
    world_free(w);
}
