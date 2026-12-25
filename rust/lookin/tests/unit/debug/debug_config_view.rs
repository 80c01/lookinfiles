//! debug_config_view: the folded section without a tab or a debugger, a
//! compiled project's fields and a Python one's, a change kept at once (a
//! module makes the script field insensitive, an open quote is an error)
//! and written to debug.ini after a moment, a save that fails told in the
//! window's notice, the checks, the store set to NULL writing the changes.
//! Needs a display: skipped without one.

use crate::support::app::{notice, spin};
use crate::support::display::no_display;
use crate::support::gui::{child, children, first, is, label_text, last, nth, strings, to, tooltip, visible, window};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::app_types::Tab;
use lookin::debug::debug_config::*;
use lookin::debug::debug_config_view::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "debug_config_view",
    display: true,
    cases: &[("empty", empty), ("compiled", compiled), ("python", python)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    DIR.with(|d| *d.borrow_mut() = Some(tmp_dir("test-debug-config-view-XXXXXX")));
}

fn fini() {
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        if std::fs::remove_dir_all(&dir).is_err() {
            eprintln!("{} not removed", dir.display());
        }
    }
}

fn dir() -> PathBuf {
    DIR.with(|d| d.borrow().clone()).unwrap()
}

/// The file rel under dir with text (its folders made); its path
fn put(rel: &str, text: &str) -> PathBuf {
    let path = dir().join(rel);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(&path, text);
    path
}

fn grid(view: &Widget) -> gtk4::Grid {
    to(last(to::<gtk4::Expander>(view).child().unwrap()))
}

fn entry(view: &Widget, n: c_int) -> gtk4::Entry {
    to(grid(view).child_at(1, n).unwrap())
}

fn label(view: &Widget, n: c_int) -> Widget {
    grid(view).child_at(0, n).unwrap()
}

fn check(view: &Widget, n: usize) -> gtk4::CheckButton {
    to(child(grid(view).child_at(1, 6).unwrap(), n))
}

fn empty_label(view: &Widget) -> Widget {
    first(to::<gtk4::Expander>(view).child().unwrap())
}

/// In a window large enough for the section unfolded (it grows)
fn show(view: &Widget) -> gtk4::Window {
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(view));
    let win = window(scroll);
    win.set_default_size(700, 800);
    win
}

fn title(view: &Widget) -> String {
    label_text(to::<gtk4::Expander>(view).label_widget().unwrap())
}

fn placeholder(w: gtk4::Entry) -> String {
    w.placeholder_text().unwrap().into()
}

fn has_error(w: gtk4::Entry) -> bool {
    w.has_css_class("error")
}

fn wait_file(file: &Path, needle: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if std::fs::read_to_string(file).is_ok_and(|t| t.contains(needle)) {
            return true;
        }
        spin(50);
    }
    false
}

/// A zeroed tab (as EditorTab tab = {0}) on path
fn new_tab(path: &Path) -> Tab {
    crate::support::editor::tab_new(None, path.to_str())
}

fn set_editors(app: App, tab: Option<&Tab>) {
    app.editors.borrow_mut().clear();
    if let Some(tab) = tab {
        crate::support::editor::list_push(&app.editors, tab);
    }
}

fn store_new(ini: &Path) -> DebugConfigShared {
    std::rc::Rc::new(std::cell::RefCell::new(DebugConfigStore::new(Some(ini.to_path_buf()))))
}

fn empty() {
    if no_display() {
        return;
    }
    let app = crate::support::app::app_new();
    let view = &debug_config_view_new(app);
    assert!(view.has_css_class("debug-config"));
    assert!(!to::<gtk4::Expander>(&view).is_expanded());
    assert_eq!(title(view), "Configuration");
    debug_config_view_refresh(view);
    assert_eq!(
        label_text(empty_label(view)),
        "Open a file of the program to debug: its project's configuration shows here."
    );
    assert!(visible(empty_label(view)));
    // A file without a debugger
    let tab = new_tab(&put("t/readme.txt", ""));
    set_editors(app, Some(&tab));
    debug_config_view_refresh(view);
    assert_eq!(label_text(empty_label(view)), "No debugger for this kind of file");
    set_editors(app, None);
}

fn compiled() {
    if no_display() {
        return;
    }
    let ini = dir().join("c.ini");
    let store = store_new(&ini);
    debug_config_view_set_store(Some(store.clone()));
    put("c/.git/HEAD", "ref: refs/heads/main\n");
    let tab = new_tab(&put("c/src/main.c", "int main(void) { return 0; }\n"));
    let app = crate::support::app::app_new();
    set_editors(app, Some(&tab));
    let view = &debug_config_view_new(app);
    let win = &show(view);
    to::<gtk4::Expander>(&view).set_expanded(true);
    spin(50);
    let root = dir().join("c");
    let root_s = root.to_str().unwrap();
    assert_eq!(title(view), "Configuration  c");
    assert_eq!(tooltip(to::<gtk4::Expander>(view).label_widget().unwrap()).as_deref(), Some(root_s));
    assert!(!visible(empty_label(view)));
    assert_eq!(label_text(label(view, 0)), "Program");
    assert_eq!(placeholder(entry(view, 0)), "Asked at the first F5");
    assert!(!visible(entry(view, 1))); // Module: Python only
    assert!(!visible(entry(view, 5)));
    assert!(visible(check(view, 1))); // Build First
    assert!(!visible(check(view, 2))); // Just My Code
    assert!(check(view, 1).is_active());
    // Changes kept at once
    entry(view, 2).set_text("a 'b");
    assert!(has_error(entry(view, 2)));
    entry(view, 2).set_text("a 'b c'");
    assert!(!has_error(entry(view, 2)));
    entry(view, 4).set_text("A");
    assert!(has_error(entry(view, 4)));
    check(view, 0).set_active(true);
    check(view, 1).set_active(false);
    let c = store.borrow_mut().get(root_s).clone();
    assert_eq!(c.args, "a 'b c'");
    assert_eq!(c.env, "A");
    assert!(c.stop_on_entry);
    assert!(!c.build_first);
    // Written shortly after
    assert!(wait_file(&ini, "args=a 'b c'"));
    assert!(wait_file(&ini, "build-first=false"));
    // Shown again from the configuration
    store.borrow_mut().get(root_s).program = "build/demo".into();
    debug_config_view_refresh(view);
    assert_eq!(entry(view, 0).text(), "build/demo");
    // A change, then the store gone: written first
    entry(view, 3).set_text("out");
    debug_config_view_set_store(None);
    let content = std::fs::read_to_string(&ini);
    assert!(content.is_ok());
    assert!(content.unwrap().contains("cwd=out"));
    win.destroy();
    spin(20);
    drop(store);
    set_editors(app, None);
}

fn python() {
    if no_display() {
        return;
    }
    let ini = dir().join("py").join("file").join("debug.ini"); // under a file: not saved
    put("py/file", "");
    put("py/.git/HEAD", "ref: refs/heads/main\n");
    put("py/b.py", "");
    put("py/.hidden.py", "");
    put("py/a.py", "");
    let store = store_new(&ini);
    debug_config_view_set_store(Some(store.clone()));
    let tab = new_tab(&put("py/tool.py", "print(1)\n"));
    let app = crate::support::app::app_new();
    set_editors(app, Some(&tab));
    let view = &debug_config_view_new(app);
    to::<gtk4::Expander>(&view).set_expanded(true);
    let win = &show(view);
    spin(50);
    assert_eq!(label_text(label(view, 0)), "Script");
    assert_eq!(placeholder(entry(view, 0)), "The file of the tab (tool.py)");
    assert!(placeholder(entry(view, 5)).starts_with("Automatic ("));
    assert!(visible(entry(view, 1)));
    assert!(visible(entry(view, 5)));
    assert!(!visible(check(view, 1)));
    assert!(visible(check(view, 2)));
    assert!(entry(view, 0).get_sensitive());
    // A module runs in place of the script
    entry(view, 1).set_text("pkg.main");
    assert!(!entry(view, 0).get_sensitive());
    entry(view, 1).set_text("");
    assert!(entry(view, 0).get_sensitive());
    // The scripts of the folder suggested, sorted, the hidden one left out
    let e = &entry(view, 0);
    e.grab_focus();
    e.set_text("x");
    e.set_text("");
    spin(100);
    let pop: gtk4::Popover = to(children(e).into_iter().rfind(|c| is::<gtk4::Popover>(c)).expect("the suggestions"));
    assert!(visible(&pop));
    assert_eq!(strings(&nth::<gtk4::ListView>(&pop, 0).model().unwrap()), ["a.py", "b.py", "tool.py"]);
    pop.popdown();
    spin(20);
    // The save fails: told
    check(view, 2).set_active(false);
    let end = Instant::now() + Duration::from_secs(5);
    while notice(app).is_none() && Instant::now() < end {
        spin(50);
    }
    assert!(notice(app).unwrap().starts_with("The debug configuration was not saved: "));
    // No tab: the empty section
    set_editors(app, None);
    debug_config_view_refresh(view);
    assert!(visible(empty_label(view)));
    assert_eq!(title(view), "Configuration");
    win.destroy();
    spin(20);
    debug_config_view_set_store(None);
    drop(store);
    // app kept: its notice
}
