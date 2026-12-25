//! git_changes: the changes read on a worker thread when the view is on
//! screen (groups, status letters, folders, lines added and removed, the
//! count told), the patch of the file selected, s / u staging and unstaging
//! (the written callback and the events), nothing to do said, a group gone
//! and back folded (as the C does), Enter folding a group and asking for a
//! preview, Left going to the group, a clean work tree, the count alone
//! while hidden. Needs a display and git.

use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::gui::{controllers, key_to, nth, to, window};
use crate::support::{wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_PATH};
use lookin::core::app_types::App;
use lookin::git::git_changes::*;
use std::cell::{Cell, RefCell};
use std::time::Duration;

pub const SUITE: Suite = Suite { name: "git_changes", display: true, cases: &[("view", view)], ..Suite::BASE };

// AppEventType (core/app_events.rs)

thread_local! {
    static COUNTED: Cell<u32> = const { Cell::new(12345) };
    static WRITTEN: Cell<i32> = const { Cell::new(0) };
    static STATUS_CHANGED: Cell<i32> = const { Cell::new(0) };
    static PREVIEW: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn on_counted(n: u32) {
    COUNTED.set(n);
}

fn on_written() {
    WRITTEN.set(WRITTEN.get() + 1);
}

fn on_status(_app: App) {
    STATUS_CHANGED.set(STATUS_CHANGED.get() + 1);
}

fn on_preview(app: App) {
    let p = crate::support::text(&app.preview_request_path).as_deref().map(str::to_string);
    PREVIEW.set(p);
}

/// A key sent to the list's own controller, after focus_route's
fn key(list: &gtk4::ListView, keyval: i32, mods: u32) -> bool {
    key_to(&controllers::<gtk4::EventControllerKey>(list)[1], keyval, mods)
}

fn wait_written(n: i32) {
    wait_for(Duration::from_secs(5), || WRITTEN.get() >= n);
    assert_eq!(WRITTEN.get(), n);
}

fn set_root(c: &GitChanges, root: &std::path::Path) {
    git_changes_set_root(c, Some(root.to_str().unwrap().as_bytes()));
}

fn n_items(sel: &gtk4::SingleSelection) -> u32 {
    sel.n_items()
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "src/a.c", "one\ntwo\n", "First");
    gv::write(&root, "src/a.c", "one\nTWO\nthree\n");
    gv::write(&root, "new.txt", "n\n");
    let clean = gv::repo("clean");
    gv::commit(&clean, "x.txt", "x\n", "Only");
    let app = crate::support::app::app_new();
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, Some(on_status));
    app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, Some(on_preview));
    let c = git_changes_new(app, on_counted);
    git_changes_set_written(&c, on_written);
    let w = &git_changes_widget(&c);
    w.set_size_request(700, 700);
    let win = window(w);
    app.window.set(Some(win.upcast_ref()));
    let list = &nth::<gtk4::ListView>(w, 0);
    let sel: &gtk4::SingleSelection = &to::<gtk4::ListView>(&list).model().and_downcast().unwrap();
    set_root(&c, &root);
    assert!(gv::wait_label(w, "|Changes (1)|"));
    assert!(gv::has_label(w, "|Untracked (1)|"));
    assert!(gv::has_label(w, "|M|a.c|src|+2|−1|"));
    assert_eq!(COUNTED.get(), 2);
    assert_eq!(sel.selected(), 1); // the first file
    assert!(gv::wait_label(w, "src/a.c  •  Changes"));
    // s stages the file
    assert!(key(list, gdk::GDK_KEY_s, 0));
    wait_written(1);
    assert_eq!(STATUS_CHANGED.get(), 1);
    assert!(gv::wait_label(w, "|Staged (1)|"));
    assert_eq!(gv::git_out(&root, &["status", "--porcelain"]).as_deref(), Some("M  src/a.c\n?? new.txt\n"));
    // Staged again: said
    sel.set_selected(1);
    assert!(key(list, gdk::GDK_KEY_s, 0));
    assert!(gv::has_label(w, "Already staged"));
    // u unstages it
    assert!(key(list, gdk::GDK_KEY_u, 0));
    wait_written(2);
    assert!(gv::wait_label(w, "|Changes (1)|"));
    // The Changes group, gone while staged, comes back folded (as the C
    // does: the removed row's fold is kept); Enter on it unfolds it
    assert_eq!(n_items(sel), 3);
    list.emit_by_name::<()>("activate", &[&0u32]);
    assert_eq!(n_items(sel), 4);
    // Enter on a file: its preview asked
    list.emit_by_name::<()>("activate", &[&3u32]);
    let preview = PREVIEW.with_borrow(Clone::clone);
    assert!(preview.is_some());
    assert!(preview.unwrap().ends_with("new.txt"));
    assert!(!app.preview_request_path.is_set());
    // Left on a file: its group selected
    sel.set_selected(3);
    assert!(key(list, gdk::GDK_KEY_Left, 0));
    assert_eq!(sel.selected(), 2);
    // Enter on a group: folded
    list.emit_by_name::<()>("activate", &[&0u32]);
    assert_eq!(n_items(sel), 3);
    assert!(!key(list, gdk::GDK_KEY_x, 0));
    set_root(&c, &clean);
    assert!(gv::wait_label(w, "Nothing to commit: the work tree is clean"));
    assert_eq!(COUNTED.get(), 0);
    // Hidden: the count only
    w.set_visible(false);
    set_root(&c, &root);
    wait_for(Duration::from_secs(5), || COUNTED.get() == 2);
    assert_eq!(COUNTED.get(), 2);
    w.set_visible(true);
    assert!(gv::wait_label(w, "|Changes (1)|"));
    git_changes_cancel(&c);
    win.destroy();
    gv::spin(50);
    app_events_free(app);
    gv::done();
}
