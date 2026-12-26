//! Unit tests of project_search (rust/lookin/src/search/project_search.rs),
//! with the real Search tab (code_refs, in a notebook): Ctrl+Shift+F asks
//! for a text, its options (Alt+M / W / R / L, regex and letters in order
//! exclusive, whole word off with letters in order) and the files to include
//! / exclude; an invalid regular expression is shown and cannot be
//! searched; Search fills the Search tab with the matches of the project's
//! files; the next prompt has the last text, options and filters; the
//! selection of the editor tab on one line comes first; the notes form has
//! no filters; a workspace hidden takes its Search tab, shown gives it back,
//! removed drops it.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{all_of, capture_key, find, has_class, nth, sensitive, window};
use crate::support::{cstr, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::Widget;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::App;
use lookin::core::app_types::SearchArea;
use lookin::search::project_search::*;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "project_search",
    display: true,
    cases: &[("prompt", prompt), ("search", search), ("notes_and_workspaces", notes_and_workspaces)],
    init: Some(init),
    ..Suite::BASE
};

use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: gtk4::Window,
    dir: String,
}

fn put(dir: &str, rel: &str, text: &str) {
    let path = Path::new(dir).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

fn world_new() -> World {
    let dir = tmp_dir("lookin-psearch-XXXXXX").to_str().unwrap().to_owned();
    put(&dir, "a.c", "int alpha = 1;\nbeta\n");
    put(&dir, "src/b.txt", "Alpha and alphabet\n");
    put(&dir, "docs/c.md", "nothing here\n");
    let app = app_new();
    app.explorer.base_dir.set(Some(dir.as_bytes()));
    app.workspaces.count.set(2);
    app.workspaces.current.set(0);
    let bx = viewer_box(app);
    notebook(app).set_show_tabs(false); // its tabs' gizmo warns, unthemed
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    win.set_default_size(900, 600);
    app.frame.window.set(Some(&win));
    spin(30);
    World { app, win, dir }
}

fn world_free(w: World) {
    dismiss_top(&w.win);
    for k in 0..w.app.workspaces.count.get() as usize {
        project_search_workspace_removed(w.app, &w.app.workspaces.layouts[k]);
    }
    spin(30);
    w.win.destroy();
    spin(50);
    app_events_free(w.app);
    w.app.explorer.base_dir.clear();
    let _ = std::fs::remove_dir_all(&w.dir);
}

fn dialog_of(w: &World) -> Option<AppDialog> {
    find(&w.win)
}

/// The prompt shown
fn show(w: &World) -> AppDialog {
    project_search_show(w.app);
    dialog_of(w).expect("a dialog")
}

/// The texts of the visible labels under root, between "|"
fn texts(root: &impl AsRef<Widget>) -> String {
    let labels = all_of::<gtk4::Label>(root);
    labels.iter().filter(|l| l.is_visible()).map(|l| format!("{}|", l.text())).collect()
}

/// The option toggles: case, word, regex, letters in order
fn option(d: &AppDialog, k: usize) -> gtk4::ToggleButton {
    let t = all_of::<gtk4::ToggleButton>(d);
    assert_eq!(t.len(), 4);
    t[k].clone()
}

fn entry_n(d: &AppDialog, k: usize) -> gtk4::Entry {
    nth(d, k)
}

fn search_page(w: &World) -> Option<Widget> {
    w.app.pages.search.get()
}

/// The header of the Search tab once the search ended (at most 10 s)
fn searched(w: &World) -> String {
    for _ in 0..1000 {
        spin(10);
        let Some(page) = search_page(w) else { continue };
        let t = texts(&page);
        if !t.contains("Searching") {
            return t;
        }
    }
    unreachable!("the search did not end");
}

fn prompt() {
    if no_display() {
        return;
    }
    let w = world_new();
    let d = &show(&w);
    let t = texts(d);
    assert!(t.contains("Search in Files|"));
    assert!(t.contains("Files to include|"));
    assert!(t.contains("In the files of "));
    // A second prompt: not while one is open
    project_search_show(w.app);
    assert_eq!(all_of::<AppDialog>(&w.win).len(), 1);
    let entry = &entry_n(d, 0);
    assert_eq!(entry.text(), "");
    // Alt+R then Alt+L: exclusive; letters in order make whole word insensitive
    assert!(capture_key(d, gdk::GDK_KEY_r, gdk::GDK_ALT_MASK));
    assert!(option(d, 2).is_active());
    assert!(capture_key(d, gdk::GDK_KEY_L, gdk::GDK_ALT_MASK));
    assert!(!option(d, 2).is_active());
    assert!(option(d, 3).is_active());
    assert!(!sensitive(option(d, 1)));
    assert!(capture_key(d, gdk::GDK_KEY_w, gdk::GDK_ALT_MASK)); // taken, nothing done
    assert!(!option(d, 1).is_active());
    assert!(!capture_key(d, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK | gdk::GDK_CONTROL_MASK));
    assert!(!capture_key(d, gdk::GDK_KEY_x, gdk::GDK_ALT_MASK));
    assert!(!option(d, 0).is_active());
    // An invalid regular expression: shown, Search insensitive and refused
    assert!(capture_key(d, gdk::GDK_KEY_r, gdk::GDK_ALT_MASK));
    assert!(sensitive(option(d, 1)));
    entry.set_text("(");
    assert!(has_class(entry, "error"));
    d.response(ResponseType::Other(1));
    assert!(dialog_of(&w).as_ref() == Some(d));
    assert!(search_page(&w).is_none());
    entry.set_text("x");
    assert!(!has_class(entry, "error"));
    d.response(ResponseType::Cancel);
    spin(30);
    assert!(dialog_of(&w).is_none());
    assert!(search_page(&w).is_none()); // cancelled: no search
    world_free(w);
}

fn search() {
    if no_display() {
        return;
    }
    let w = world_new();
    let d = &show(&w);
    entry_n(d, 0).set_text("alpha");
    entry_n(d, 2).set_text("docs/");
    d.response(ResponseType::Other(1));
    spin(30);
    assert!(dialog_of(&w).is_none());
    let t = searched(&w);
    // Any case: both files, "docs/" excluded
    assert!(t.contains("a.c"));
    assert!(t.contains("b.txt"));
    assert!(t.contains("not in docs/"));
    // The next prompt: the same text, options and filters
    let d = &show(&w);
    assert_eq!(entry_n(d, 0).text(), "alpha");
    assert_eq!(entry_n(d, 1).text(), "");
    assert_eq!(entry_n(d, 2).text(), "docs/");
    // Match case, only the .txt files
    assert!(capture_key(d, gdk::GDK_KEY_m, gdk::GDK_ALT_MASK));
    entry_n(d, 1).set_text("*.txt");
    d.response(ResponseType::Other(1));
    let t = searched(&w);
    assert!(!t.contains("a.c"));
    assert!(t.contains("b.txt"));
    assert!(t.contains("in *.txt"));
    let d = &show(&w);
    assert!(option(d, 0).is_active());
    // An empty text: no search
    entry_n(d, 0).set_text("");
    d.response(ResponseType::Other(1));
    spin(30);
    assert!(dialog_of(&w).is_none());
    // The editor's selection on one line comes first
    let buffer = gtk4::TextBuffer::new(None);
    buffer.set_text("int beta;\nnext");
    let tab = crate::support::editor::tab_new(None, None);
    tab.buffer.set(Some(&buffer));
    let select = |from, to| buffer.select_range(&buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
    select(4, 8);
    crate::support::editor::list_set(&w.app.editors.tabs, std::slice::from_ref(&tab));
    w.app.set_last_focused(Some(&tab));
    let d = &show(&w);
    assert_eq!(entry_n(d, 0).text(), "beta");
    d.response(ResponseType::Cancel);
    spin(30);
    // On two lines: the last search
    select(4, 12);
    let d = &show(&w);
    assert_eq!(entry_n(d, 0).text(), "alpha");
    d.response(ResponseType::Cancel);
    spin(30);
    w.app.set_last_focused(None);
    w.app.editors.tabs.borrow_mut().clear();
    world_free(w);
}

fn notes_and_workspaces() {
    if no_display() {
        return;
    }
    let area = SearchArea { exclude: b"*.md", xml_name: None, describe: None, open: None };
    let w = world_new();
    let dir = cstr(&w.dir);
    project_search_show_notes(w.app, None, area.clone());
    assert!(dialog_of(&w).is_none());
    project_search_show_notes(w.app, Some(dir.to_bytes()), area);
    let d = &dialog_of(&w).expect("a dialog");
    let t = texts(d);
    assert!(t.contains("Search in Notes|"));
    assert!(t.contains("In the notes ("));
    assert!(!t.contains("Files to include"));
    entry_n(d, 0).set_text("here");
    d.response(ResponseType::Other(1));
    let t = searched(&w);
    assert!(!t.contains("c.md")); // excluded by the area
                                  // The workspace left takes its Search tab; shown, it comes back
    let page = search_page(&w).unwrap();
    let app = w.app;
    let ws = move |k: usize| &app.workspaces.layouts[k];
    project_search_workspace_hidden(app, ws(0));
    assert_eq!(notebook(app).page_num(&page), None);
    app.workspaces.current.set(1);
    project_search_workspace_shown(app, ws(1)); // none
    app.workspaces.current.set(0);
    project_search_workspace_shown(app, ws(0));
    assert!(notebook(app).page_num(&page).is_some());
    // The notes' search does not change the project's filters
    let d = &show(&w);
    assert_eq!(entry_n(d, 0).text(), "here");
    assert_eq!(entry_n(d, 2).text(), "");
    d.response(ResponseType::Cancel);
    spin(30);
    // Removed: its tab goes, its state too
    project_search_workspace_removed(w.app, &w.app.workspaces.layouts[0]);
    assert!(!project_search_workspace_has_state(&w.app.workspaces.layouts[0]));
    assert_eq!(notebook(w.app).n_pages(), 0);
    world_free(w);
}
