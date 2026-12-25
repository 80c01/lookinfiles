//! Unit tests of folder_suggest (rust/lookin/src/explorer/folder_suggest.rs):
//! after the subfolders of a path typed, the recent folders that go on from
//! it ('~' kept, the folder typed itself left out, duplicates dropped);
//! for other texts, the recent folders matching it as in Ctrl+P, best
//! first; for no text, all of them, most recent first. Needs a display:
//! skipped without one.

use crate::support::display::no_display;
use crate::support::gui::{children, find, strings, window};
use crate::support::{iterate, setenv, tmp_dir, wait_for, Suite};
use gtk4::prelude::*;
use lookin::core::app_types::App;
use lookin::explorer::folder_suggest::{folder_suggest_attach, folder_suggest_is_open};
use lookin::explorer::nav_history::nav_history_folder_changed;
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "folder_suggest",
    display: true,
    cases: &[("recent", recent_case)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn init() {
    let root = tmp_dir("test-folder-suggest-XXXXXX");
    for d in ["proj", "projects", "other", "gone"] {
        std::fs::create_dir(root.join(d)).unwrap();
    }
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", root.join(".config").to_str().unwrap());
    ROOT.with_borrow_mut(|r| *r = root.to_str().unwrap().to_string());
}

fn fini() {
    let _ = std::fs::remove_dir_all(PathBuf::from(root()));
}

/// The main loop run 150 ms: the folder read
fn run_loop() {
    let end = Instant::now() + Duration::from_millis(150);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The suggestions shown, space separated, "<r>" for the tree's folder when
/// not after '~'
fn shown(entry: &gtk4::Entry) -> String {
    let popovers = children(entry).into_iter().filter_map(|c| c.downcast::<gtk4::Popover>().ok());
    let lists = popovers.filter(|p| p.is_visible()).filter_map(|p| find::<gtk4::ListView>(&p));
    let paths = lists.flat_map(|l| strings(&l.model().unwrap()));
    let root = root();
    let short = |p: String| p.strip_prefix(&root).map_or(p.clone(), |rest| format!("<r>{rest}"));
    paths.map(short).collect::<Vec<_>>().join(" ")
}

fn type_text(entry: &gtk4::Entry, text: &str) {
    entry.set_text(text);
    entry.set_position(-1);
    run_loop();
}

/// text typed shows expected. The popover may be late (load) or closed once
/// (focus lost): polled, then typed again a few times; the state of the field is in
/// the message of a failure
fn assert_typed(entry: &gtk4::Entry, text: &str, expected: &str) {
    let mut states = Vec::new();
    for _ in 0..3 {
        type_text(entry, text);
        if wait_for(Duration::from_secs(3), || shown(entry) == expected) {
            return;
        }
        let focus = entry.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN);
        let active = entry.root().and_downcast::<gtk4::Window>().is_some_and(|w| w.is_active());
        states.push(format!(
            "shown \"{}\", open {}, focus {focus}, window active {active}",
            shown(entry),
            is_open(entry)
        ));
        // The X server may take the focus from the window (no window manager
        // under Xvfb): the suggestions close, and typing opens none
        if let Some(win) = entry.root().and_downcast::<gtk4::Window>() {
            win.present();
            wait_for(Duration::from_secs(3), || win.is_active());
        }
        entry.grab_focus();
        type_text(entry, "x"); // another text: the same one again is no change
    }
    panic!("\"{text}\" typed: expected \"{expected}\", got {states:?}");
}

fn recent(app: App, rel: &str) {
    let p = if rel.starts_with('/') { rel.to_string() } else { format!("{}/{}", root(), rel) };
    nav_history_folder_changed(app, Some(b"/start"), Some(p.as_bytes()), None);
}

fn is_open(entry: &gtk4::Entry) -> bool {
    folder_suggest_is_open(entry.upcast_ref())
}

fn recent_case() {
    if no_display() {
        return;
    }
    let app: App = crate::support::app::app_new();
    app.num_workspaces.set(1);
    // Most recent last
    recent(app, "other");
    recent(app, "/srv/proj");
    recent(app, "projects");
    recent(app, "gone/deep");
    recent(app, "gone/deep/er");
    recent(app, "proj/a");
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let entry = &gtk4::Entry::new();
    bx.append(entry);
    bx.append(&gtk4::Button::with_label("other"));
    folder_suggest_attach(entry.upcast_ref(), app);
    let win = window(&bx);
    entry.grab_focus();
    run_loop();
    assert!(!is_open(entry));
    // No text: every recent folder, most recent first, '~' for HOME
    type_text(entry, "x");
    assert_typed(entry, "", "~/proj/a ~/gone/deep/er ~/gone/deep ~/projects /srv/proj ~/other");
    // A path: its subfolders, then the recent ones going on from it, the
    // one listed already once
    assert_typed(entry, "~/pro", "~/proj ~/projects ~/proj/a");
    // The recent folders going on from a name begun
    assert_typed(entry, "~/gone/dee", "~/gone/deep/er ~/gone/deep");
    // The folder typed is no suggestion, what is below it is
    assert_typed(entry, "~/gone/deep", "~/gone/deep/er");
    // Without '~': the full paths
    let full = format!("{}/pro", root());
    assert_typed(entry, &full, "<r>/proj <r>/projects <r>/proj/a");
    // Other text: as in Ctrl+P, the best match first, none for no match
    assert_typed(entry, "srv", "/srv/proj");
    assert_typed(entry, "deep", "~/gone/deep ~/gone/deep/er");
    // The same score: in the collation order, not the recent one
    recent(app, "tie/b");
    recent(app, "tie/c");
    assert_typed(entry, "tie", "~/tie/b ~/tie/c");
    assert_typed(entry, "qqq", "");
    assert!(!is_open(entry));
    win.destroy();
}
